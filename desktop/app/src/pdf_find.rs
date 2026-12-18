// Find in a PDF, off the UI thread, as main's runFind: pages are searched
// from the current one onwards in batches of about 50 ms, matches show as
// they arrive, and the first one at or after the current page becomes
// current as soon as it exists. Each page's text is kept for the next search
// until the document changes, up to TEXT_BYTES, and a tab that goes to sleep
// lets it go.
use crate::Workspace;
use crate::file::{File, Model};
use crate::pdf_ocr::SnapshotText;
use crate::pdf_selection::Folded;
use crate::picture::{Picture, Surface};
use gpui::{Context, Task};
use hayro::hayro_syntax::Pdf;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// At most this many matches, as before.
pub const LIMIT: usize = 10_000;
/// Page text kept between searches.
const TEXT_BYTES: usize = 32 << 20;
/// How long one background batch may run before matches are shown.
const BATCH: Duration = Duration::from_millis(50);

/// State a PDF tab keeps for Find and text recognition. It is one field on
/// `Picture`, so the model stays B's.
pub struct Extra {
    /// Tells tabs apart across edits, which replace the document.
    pub id: u64,
    pub find: Finder,
    pub ocr: crate::pdf_ocr::Ocr,
}
impl Default for Extra {
    fn default() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            find: Finder::default(),
            ocr: Default::default(),
        }
    }
}

#[derive(Default)]
pub struct Finder {
    query: String,
    /// A search waiting for the next frame to start it.
    pending: bool,
    /// The document generation the page texts belong to.
    generation: u64,
    texts: Vec<Option<Arc<str>>>,
    bytes: usize,
    job: Option<Task<()>>,
    /// The current match by its place, so it stays put as matches arrive.
    current: Option<(usize, usize)>,
    pub searching: bool,
}

impl Finder {
    #[cfg(test)]
    pub fn texts_kept(&self) -> usize {
        self.texts.iter().flatten().count()
    }
}

/// Lets go of the kept page text and any search in progress.
pub fn forget<S: Surface>(p: &mut Picture<S>) {
    let f = &mut p.extra.find;
    f.texts = vec![];
    f.bytes = 0;
    f.job = None;
    f.pending = !f.query.is_empty();
    f.searching = false;
}

/// Starts a search for `query`, from the current page. An empty query
/// clears the matches.
pub fn request<S: Surface>(p: &mut Picture<S>, query: &str) {
    p.clear_hits();
    let f = &mut p.extra.find;
    f.query = query.to_string();
    f.job = None;
    f.current = None;
    f.pending = !Folded::query(query).is_empty();
    f.searching = f.pending;
}

#[cfg(test)]
// The page's text as Find searches it: the text selection uses, recognized
// words included, read now if no search has kept it.
pub fn page_search_text<S: Surface>(p: &mut Picture<S>, pdf: &Arc<Pdf>, page: usize) -> Arc<str> {
    keep_generation(p);
    if let Some(Some(text)) = p.extra.find.texts.get(page) {
        return text.clone();
    }
    let text: Arc<str> = crate::pdf_ocr::page_text(pdf, page, &p.extra.ocr)
        .text
        .into();
    store(p, page, text.clone());
    text
}
fn keep_generation<S: Surface>(p: &mut Picture<S>) {
    let generation = p.generation;
    let count = p.count;
    let f = &mut p.extra.find;
    if f.generation != generation || f.texts.len() != count {
        f.generation = generation;
        f.texts = vec![None; count];
        f.bytes = 0;
    }
}
fn store<S: Surface>(p: &mut Picture<S>, page: usize, text: Arc<str>) {
    let f = &mut p.extra.find;
    if f.bytes + text.len() <= TEXT_BYTES
        && let Some(slot) = f.texts.get_mut(page)
        && slot.is_none()
    {
        f.bytes += text.len();
        *slot = Some(text);
    }
}
/// Recognized words changed a page's text.
pub fn page_changed<S: Surface>(p: &mut Picture<S>, page: usize) {
    let f = &mut p.extra.find;
    if let Some(slot) = f.texts.get_mut(page)
        && let Some(old) = slot.take()
    {
        f.bytes -= old.len();
    }
    // A search in progress or done takes the new words in.
    if !f.query.is_empty() {
        let query = f.query.clone();
        let current = p.extra.find.current;
        request(p, &query);
        p.extra.find.current = current;
    }
}

type Found = Vec<(usize, Option<Arc<str>>, Vec<Range<usize>>)>;

// Reads and searches pages in order until the batch time is up.
fn batch(
    pdf: &Pdf,
    ocr: &crate::pdf_ocr::Snapshot,
    pages: &[(usize, Option<Arc<str>>)],
    needle: &[char],
    limit: usize,
) -> Found {
    let start = Instant::now();
    let mut out = vec![];
    let mut found = 0;
    for (page, known) in pages {
        if !out.is_empty() && start.elapsed() > BATCH {
            break;
        }
        let (text, new) = match known {
            Some(t) => (t.clone(), None),
            None => {
                let t: Arc<str> = ocr.page_text(pdf, *page).text.into();
                (t.clone(), Some(t))
            }
        };
        let hits = Folded::new(&text).find(needle, limit.saturating_sub(found));
        found += hits.len();
        out.push((*page, new, hits));
    }
    out
}

impl Workspace {
    /// Starts a requested search on the shown PDF tab.
    pub(crate) fn pump_find(&mut self, cx: &mut Context<Self>) {
        let Some(File::Other(n)) = self.tabs.get_mut(self.active) else {
            return;
        };
        let Model::Picture(p) = &mut n.model else {
            return;
        };
        if !p.extra.find.pending {
            return;
        }
        let Some(pdf) = p.document() else { return };
        keep_generation(p);
        let (count, page) = (p.count, p.page);
        let f = &mut p.extra.find;
        f.pending = false;
        f.searching = true;
        let needle = Folded::query(&f.query);
        let order = (0..count)
            .map(|i| (i + page) % count)
            .map(|i| (i, f.texts[i].clone()))
            .collect::<Vec<_>>();
        let ocr = p.extra.ocr.snapshot();
        let (id, generation) = (p.extra.id, p.generation);
        let executor = cx.background_executor().clone();
        p.extra.find.job = Some(cx.spawn(async move |this, cx| {
            let mut at = 0;
            let mut found = 0;
            while at < order.len() && found < LIMIT {
                let rest = order[at..(at + 256).min(order.len())].to_vec();
                let (pdf, ocr, needle) = (pdf.clone(), ocr.clone(), needle.clone());
                let results = executor
                    .spawn(async move { batch(&pdf, &ocr, &rest, &needle, LIMIT - found) })
                    .await;
                at += results.len().max(1);
                found += results.iter().map(|r| r.2.len()).sum::<usize>();
                let done = at >= order.len() || found >= LIMIT;
                let Ok(live) = this.update(cx, |a, cx| a.found(id, generation, results, done, cx))
                else {
                    return;
                };
                if !live {
                    return;
                }
            }
        }));
    }

    // Adds a batch's matches. Returns whether the search should go on.
    fn found(
        &mut self,
        id: u64,
        generation: u64,
        results: Found,
        done: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let active = self.active;
        let Some((index, n)) = self
            .tabs
            .iter_mut()
            .enumerate()
            .filter_map(|(i, t)| Some((i, t.native()?)))
            .find(|(_, n)| matches!(&n.model, Model::Picture(p) if p.extra.id == id))
        else {
            return false;
        };
        let Model::Picture(p) = &mut n.model else {
            return false;
        };
        if p.generation != generation {
            return false;
        }
        let mut hits = p.hits.to_vec();
        for (page, text, found) in results {
            if let Some(text) = text {
                store(p, page, text);
            }
            hits.extend(found.into_iter().map(|r| (page, r)));
        }
        hits.sort_by_key(|(page, r)| (*page, r.start));
        hits.truncate(LIMIT);
        p.hits = hits.into();
        if done {
            p.extra.find.searching = false;
            p.extra.find.job = None;
        }
        if index != active {
            return !done;
        }
        // The first match from the current page on becomes current as soon
        // as there is one; after that the current one stays put.
        let first = p.extra.find.current.is_none() && !p.hits.is_empty();
        if first {
            let i = p.first_hit();
            let (page, ref range) = p.hits[i];
            p.extra.find.current = Some((page, range.start));
        }
        let current = p.extra.find.current.and_then(|(page, start)| {
            p.hits
                .iter()
                .position(|(pg, r)| *pg == page && r.start == start)
        });
        if let Some(bar) = &mut self.find {
            bar.matches.count = p.hits.len();
            bar.matches.index = current.unwrap_or(0);
        }
        if first && let Some(i) = current {
            let _ = p.show_hit(i);
            reveal(n, i);
        } else {
            p.hit = current;
        }
        cx.notify();
        !done
    }
}

/// Moves to another match: shows it selected and scrolls it into view.
pub fn step(n: &mut crate::file::Native, index: usize) {
    let Model::Picture(p) = &mut n.model else {
        return;
    };
    let Some((page, range)) = p.hits.get(index).cloned() else {
        return;
    };
    p.extra.find.current = Some((page, range.start));
    let _ = p.show_hit(index);
    reveal(n, index);
}
fn reveal(n: &mut crate::file::Native, index: usize) {
    let (Some(pages), Model::Picture(p)) = (&mut n.pages, &mut n.model) else {
        return;
    };
    let Some((page, range)) = p.hits.get(index).cloned() else {
        return;
    };
    let boxes = p
        .page_text(page)
        .map(|t| t.boxes(range))
        .unwrap_or_default();
    let union = boxes.iter().fold(None, |u: Option<[f32; 4]>, b| {
        Some(u.map_or(*b, |u| {
            [
                u[0].min(b[0]),
                u[1].min(b[1]),
                u[2].max(b[2]),
                u[3].max(b[3]),
            ]
        }))
    });
    pages.reveal_rect(page, union.unwrap_or([f32::NAN, 0., f32::NAN, 1.]));
}
