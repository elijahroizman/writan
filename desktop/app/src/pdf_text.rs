// Text on PDF pages: selection, Copy and Find, including across pages.
use crate::pdf_selection::{Selection, Spot};
use crate::picture::{Picture, Surface};
use anyhow::Result;
use std::sync::Arc;

impl<S: Surface> Picture<S> {
    // Text selection
    /// A click or drag at a point on a page, as main's TextSelection: one
    /// click picks a place, two a word, three a line and four a paragraph.
    /// Shift moves the far end. A drag grows by what the click picked and
    /// keeps that whole.
    pub fn select_at(&mut self, page: usize, at: [f32; 2], clicks: usize, extend: bool) {
        let current = self.selection.filter(|_| extend).map(|s| s.unit);
        let Some(text) = self.page_text(page) else {
            return;
        };
        let Some(glyph) = text.glyph_at(at) else {
            return;
        };
        let Some(offset) = text.offset(at) else {
            return;
        };
        let spot = |offset| Spot { page, offset };
        // What the click picks, and for a drag the same unit around the pointer.
        let unit = current.unwrap_or(clicks.clamp(1, 4));
        let (a, b) = match text.around_glyph(glyph, unit) {
            Some(r) if unit > 1 => (spot(r.start), spot(r.end)),
            _ => (spot(offset), spot(offset)),
        };
        match &mut self.selection {
            Some(s) if extend => {
                if s.unit > 1 {
                    // Growing backwards keeps the far end of what was first picked.
                    let (p0, p1) = s.picked;
                    if a < p0 {
                        (s.anchor, s.focus) = (p1, a);
                    } else {
                        (s.anchor, s.focus) = (p0, b.max(p1));
                    }
                } else {
                    s.focus = a;
                }
            }
            _ => {
                let mut s = Selection::new(a, b);
                s.unit = unit;
                self.selection = Some(s);
            }
        }
    }
    pub fn select_all(&mut self) {
        let last = self.count - 1;
        let len = self.page_text(last).map_or(0, |t| t.text.len());
        self.selection = Some(Selection::new(
            Spot { page: 0, offset: 0 },
            Spot {
                page: last,
                offset: len,
            },
        ));
    }
    /// The selected text, pages apart by a blank line.
    pub fn copied(&mut self) -> Option<String> {
        let s = self.selection.filter(|s| !s.is_empty())?;
        let (a, b) = s.ordered();
        // Select All on a long document copies the plain text in one pass,
        // unless recognized text joins some pages.
        if a.page == 0 && a.offset == 0 && b.page + 1 == self.count && self.extra.ocr.is_empty() {
            let last = self.page_text(b.page).map_or(0, |t| t.text.len());
            if b.offset >= last {
                return self.text().ok();
            }
        }
        let mut out = String::new();
        for page in a.page..=b.page {
            let Some(text) = self.page_text(page) else {
                continue;
            };
            if let Some(range) = s.on(page, text.text.len()) {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_str(&text.copy(range));
            }
        }
        (!out.is_empty()).then_some(out)
    }
    /// The selection's boxes on a page, from text already read.
    pub fn selection_boxes(&self, page: usize) -> Vec<[f32; 4]> {
        let (Some(s), Some(text)) = (self.selection, self.texts.peek(page)) else {
            return vec![];
        };
        s.on(page, text.text.len())
            .map(|r| text.boxes(r))
            .unwrap_or_default()
    }
    /// The selection as boxes per page, for a highlight.
    pub fn selected_boxes(&mut self) -> Vec<(usize, Vec<[f32; 4]>)> {
        let Some(s) = self.selection.filter(|s| !s.is_empty()) else {
            return vec![];
        };
        let (a, b) = s.ordered();
        let mut out = vec![];
        for page in a.page..=b.page.min(a.page + 200) {
            let Some(text) = self.page_text(page) else {
                continue;
            };
            if let Some(range) = s.on(page, text.text.len()) {
                let boxes = text.boxes(range);
                if !boxes.is_empty() {
                    out.push((page, boxes));
                }
            }
        }
        out
    }
    // Find
    /// Every match of a query, as a page and a byte range in its text. The
    /// app searches in the background (pdf_find.rs); this reads every page
    /// now.
    #[cfg(test)]
    pub fn find(&mut self, query: &str) -> usize {
        let Some(pdf) = self.document.clone() else {
            return 0;
        };
        let needle = crate::pdf_selection::Folded::query(query);
        let mut hits = vec![];
        for page in 0..self.count {
            let text = crate::pdf_find::page_search_text(self, &pdf, page);
            let left = crate::pdf_find::LIMIT - hits.len();
            hits.extend(
                crate::pdf_selection::Folded::new(&text)
                    .find(&needle, left)
                    .into_iter()
                    .map(|r| (page, r)),
            );
        }
        self.hits = hits.into();
        self.hit = None;
        self.hits.len()
    }
    /// Make a match current: go to its page and select it, so Copy and
    /// Highlight use it.
    pub fn show_hit(&mut self, index: usize) -> Result<()> {
        let Some((page, range)) = self.hits.get(index).cloned() else {
            return Ok(());
        };
        self.hit = Some(index);
        if page != self.page {
            self.go(page)?;
        }
        self.page_text(page);
        self.selection = Some(Selection::new(
            Spot {
                page,
                offset: range.start,
            },
            Spot {
                page,
                offset: range.end,
            },
        ));
        Ok(())
    }
    /// The first match at or after the current page.
    pub fn first_hit(&self) -> usize {
        self.hits
            .iter()
            .position(|(p, _)| *p >= self.page)
            .unwrap_or(0)
    }
    /// Match boxes on a page and whether each is the current match.
    pub fn hit_boxes(&mut self, page: usize) -> Vec<([f32; 4], bool)> {
        let start = self.hits.partition_point(|(p, _)| *p < page);
        let end = self.hits.partition_point(|(p, _)| *p <= page);
        if start == end {
            return vec![];
        }
        let hits = self.hits.clone();
        let current = self.hit;
        let Some(text) = self.page_text(page) else {
            return vec![];
        };
        let mut out = vec![];
        for (i, (_, range)) in hits[start..end].iter().enumerate() {
            for b in text.boxes(range.clone()) {
                out.push((b, current == Some(start + i)));
            }
        }
        out
    }
    pub fn clear_hits(&mut self) {
        self.hits = Arc::new([]);
        self.hit = None;
    }
}

#[cfg(test)]
mod tests {
    use crate::pdf_selection::Spot;
    use crate::picture::Picture;
    use std::sync::Arc;

    fn pdf(pages: &[&str]) -> Arc<[u8]> {
        let mut word = crate::Tab::blank();
        for (i, text) in pages.iter().enumerate() {
            if i > 0 {
                word.doc.page_break();
            }
            word.doc.insert_text(text);
        }
        word.pdf(&mut office_engine::measure::FixedMeasurer::default())
            .unwrap()
            .into()
    }

    #[test]
    fn clicks_pick_words_and_lines_and_drags_keep_them_whole() {
        let mut p = Picture::<Vec<u8>>::tab("pdf", pdf(&["Alpha beta gamma", "Delta"])).unwrap();
        let glyphs = |p: &mut Picture<Vec<u8>>, page| {
            let t = p.page_text(page).unwrap();
            t.glyphs.iter().map(|g| g.rect).collect::<Vec<_>>()
        };
        let g = glyphs(&mut p, 0);
        let centre = |r: [f32; 4]| [(r[0] + r[2]) / 2., (r[1] + r[3]) / 2.];
        // A double click in "beta" picks the word.
        p.select_at(0, centre(g[7]), 2, false);
        assert_eq!(p.copied().as_deref(), Some("beta"));
        // Dragging into "gamma" grows by whole words.
        p.select_at(0, centre(g[12]), 1, true);
        assert_eq!(p.copied().as_deref(), Some("beta gamma"));
        // Dragging back before the word keeps "beta" whole.
        p.select_at(0, centre(g[1]), 1, true);
        assert_eq!(p.copied().as_deref(), Some("Alpha beta"));
        // A triple click picks the line; a drag to the next page crosses it.
        p.select_at(0, centre(g[3]), 3, false);
        assert_eq!(p.copied().as_deref(), Some("Alpha beta gamma"));
        let d = glyphs(&mut p, 1);
        p.select_at(1, centre(d[2]), 1, true);
        assert_eq!(p.copied().as_deref(), Some("Alpha beta gamma\n\nDelta"));
        // A single click then Shift-click extends by characters.
        p.select_at(0, [g[0][0] - 1., centre(g[0])[1]], 1, false);
        p.select_at(0, [g[4][2] + 0.5, centre(g[4])[1]], 1, true);
        assert_eq!(p.copied().as_deref(), Some("Alpha"));
        assert_eq!(p.selection.unwrap().anchor, Spot { page: 0, offset: 0 });
    }

    #[test]
    fn find_matches_across_pages_and_keeps_text_for_the_next_search() {
        let mut p =
            Picture::<Vec<u8>>::tab("pdf", pdf(&["It’s due – soon", "its due - soon"])).unwrap();
        assert_eq!(p.find("IT'S DUE - SOON"), 1);
        assert_eq!(p.find("due - soon"), 2);
        assert!(p.extra.find.texts_kept() == 2);
        p.show_hit(1).unwrap();
        assert_eq!((p.page, p.copied().as_deref()), (1, Some("due - soon")));
    }
}
