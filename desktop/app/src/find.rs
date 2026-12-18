use super::*;
use gpui_component::input::InputEvent;
use office_engine::pos::{Pos, Selection};
use office_word::view::WordView;

pub struct FindBar {
    pub query: Entity<InputState>,
    pub replacement: Entity<InputState>,
    pub expanded: bool,
    pub matches: Matches,
    _listeners: [Subscription; 2],
}

#[derive(Default)]
pub struct Matches {
    pub index: usize,
    pub count: usize,
    pub revision: u64,
    native_version: Option<[u64; 5]>,
}

#[derive(Clone, Copy)]
pub enum Step {
    Search,
    Refresh,
    Previous,
    Next,
    Replace,
    All,
}

impl Matches {
    // Resolve ranges against the current document on each action. The editor
    // stays interactive while the bar is visible, including remote changes.
    pub fn run(&mut self, doc: &mut WordView, query: &str, replacement: &str, step: Step) {
        let mut hits = doc.find(query, false, false);
        let selection = doc.selection();
        let start = selection.start();
        let first = hits
            .iter()
            .position(|(path, a, _)| (&start.path, start.offset) <= (path, *a))
            .unwrap_or(0);
        if matches!(step, Step::Search) || self.revision != doc.revision() {
            self.index = first;
        }
        self.index = self.index.min(hits.len().saturating_sub(1));
        if !hits.is_empty() {
            match step {
                Step::Search | Step::Refresh => {}
                Step::Previous => self.index = (self.index + hits.len() - 1) % hits.len(),
                Step::Next => self.index = (self.index + 1) % hits.len(),
                Step::Replace | Step::All => {
                    if matches!(step, Step::All) {
                        doc.replace(&hits, replacement);
                        self.index = 0;
                    } else {
                        doc.replace(&hits[self.index..=self.index], replacement);
                    }
                    hits = doc.find(query, false, false);
                    self.index = self.index.min(hits.len().saturating_sub(1));
                }
            }
        }
        if !matches!(step, Step::Previous | Step::Next) || self.revision != doc.revision() {
            doc.set_marks(
                "search",
                hits.iter()
                    .map(|(path, a, b)| {
                        (
                            String::new(),
                            Pos::new(path.clone(), *a),
                            Pos::new(path.clone(), *b),
                        )
                    })
                    .collect(),
            );
        }
        self.revision = doc.revision();
        self.count = hits.len();
        if !matches!(step, Step::Refresh)
            && let Some((path, a, b)) = hits.get(self.index)
        {
            doc.set_selection(Selection {
                anchor: Pos::new(path.clone(), *a),
                focus: Pos::new(path.clone(), *b),
            });
        }
    }
}

fn version(n: &Native) -> Option<[u64; 5]> {
    match &n.model {
        Model::Sheet(v) => Some([v.revision(), 0, 0, 0, 0]),
        Model::Slides(v) => Some(v.versions()),
        Model::Picture(p) if p.pdf() => Some([p.revision, 1, 0, 0, 0]),
        Model::Picture(p) => Some([p.revision, 2, p.view.reading.rev, 0, 0]),
        Model::Source {
            preview: Some(p), ..
        } => Some([p.revision(), 3, 0, 0, 0]),
        _ => None,
    }
}
impl Matches {
    fn advance(&mut self, step: Step, count: usize) -> std::ops::Range<usize> {
        self.count = count;
        if count == 0 {
            self.index = 0;
            return 0..0;
        }
        self.index = match step {
            Step::Search => 0,
            Step::Next => (self.index + 1) % count,
            Step::Previous => (self.index + count - 1) % count,
            _ => self.index.min(count - 1),
        };
        match step {
            Step::Replace => self.index..self.index + 1,
            Step::All => 0..count,
            _ => 0..0,
        }
    }
    fn native(
        &mut self,
        n: &mut Native,
        q: &str,
        by: &str,
        step: Step,
        viewport: Size<Pixels>,
        cx: &mut App,
    ) {
        let mut pdf_step = None;
        match &mut n.model {
            // The Markdown preview finds in what it shows; Replace is the source editor's.
            Model::Source {
                preview: Some(p), ..
            } => {
                let step = match step {
                    Step::Next | Step::Replace | Step::All => Some(true),
                    Step::Previous => Some(false),
                    Step::Search | Step::Refresh => None,
                };
                (self.index, self.count) = p.find(q, step, cx);
            }
            Model::Slides(v) => {
                let mut hits = v.find(q);
                let range = self.advance(step, hits.len());
                if !range.is_empty() {
                    v.replace(&hits[range], q, by);
                    hits = v.find(q);
                    self.advance(Step::Refresh, hits.len());
                }
                if !matches!(step, Step::Refresh)
                    && let Some(&(i, id)) = hits.get(self.index)
                {
                    v.set_active(i);
                    v.select_frames(vec![id]);
                }
            }
            Model::Sheet(v) => {
                let mut hits = v.find(q);
                let range = self.advance(step, hits.len());
                if !range.is_empty() {
                    v.replace(&hits[range], q, by);
                    hits = v.find(q);
                    self.advance(Step::Refresh, hits.len());
                }
                if !matches!(step, Step::Refresh)
                    && let Some(&(i, pos)) = hits.get(self.index)
                {
                    let cell = (pos.row, pos.col);
                    v.select(i, cell, cell);
                    n.reveal_cell(viewport);
                }
            }
            // PDF text can't be replaced. The search runs in the background
            // (pdf_find.rs); the current match becomes the selection.
            Model::Picture(p) if p.pdf() => match step {
                Step::Search | Step::Refresh => {
                    crate::pdf_find::request(p, q);
                    self.count = 0;
                    self.index = 0;
                }
                Step::Next | Step::Previous => {
                    let count = p.hits.len();
                    if count > 0 {
                        // Before any match is current, the step starts at the current page.
                        self.index = match (p.hit, step) {
                            (Some(i), _) => i,
                            (None, Step::Next) => (p.first_hit() + count - 1) % count,
                            (None, _) => p.first_hit(),
                        };
                        self.advance(step, count);
                        pdf_step = Some(self.index);
                    }
                }
                Step::Replace | Step::All => {}
            },
            // A picture's words come from reading it, which starts the
            // first time Find needs them.
            Model::Picture(p) => {
                let geometry = p.geometry();
                p.view.reading.query = q.to_string();
                p.view.reading.matches = match p.view.reading.current(&geometry) {
                    Some(read) => read.find(q),
                    None => {
                        p.view.reading.wanted = !q.trim().is_empty();
                        vec![]
                    }
                };
                self.advance(step, p.view.reading.matches.len());
                p.view.reading.current = self.index;
            }
            _ => return,
        }
        if let Some(index) = pdf_step {
            crate::pdf_find::step(n, index);
        }
        self.native_version = version(n);
    }
}
impl Workspace {
    pub fn refresh_native_find(&mut self, cx: &mut App) {
        if let Some(bar) = &mut self.find
            && let Some(n) = self.tabs.get_mut(self.active).and_then(File::native)
            && bar.matches.native_version != version(n)
        {
            bar.matches.native(
                n,
                &bar.query.read(cx).value(),
                "",
                Step::Refresh,
                self.bounds.size,
                cx,
            );
        }
    }

    pub fn open_find(&mut self, expanded: bool, w: &mut Window, cx: &mut Context<Self>) {
        let bar = self.find.get_or_insert_with(|| {
            let query = cx.new(|cx| InputState::new(w, cx).placeholder("Find"));
            let replacement = cx.new(|cx| InputState::new(w, cx).placeholder("Replace with"));
            let search = cx.subscribe_in(&query, w, |this, input, event: &InputEvent, w, cx| {
                if input.read(cx).is_composing() {
                    return;
                }
                let step = match event {
                    InputEvent::Change => Step::Search,
                    InputEvent::PressEnter { shift: true, .. } => Step::Previous,
                    InputEvent::PressEnter { .. } => Step::Next,
                    _ => return,
                };
                this.find_step(step, w, cx);
            });
            let replace =
                cx.subscribe_in(&replacement, w, |this, input, event: &InputEvent, w, cx| {
                    if let InputEvent::PressEnter { secondary, .. } = event
                        && !input.read(cx).is_composing()
                    {
                        this.find_step(if *secondary { Step::All } else { Step::Replace }, w, cx);
                    }
                });
            FindBar {
                query,
                replacement,
                expanded,
                matches: Matches::default(),
                _listeners: [search, replace],
            }
        });
        bar.expanded |= expanded;
        bar.query.focus_handle(cx).focus(w, cx);
        bar.query.update(cx, |state, cx| state.select_all(w, cx));
        cx.notify();
    }

    pub fn find_step(&mut self, step: Step, w: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = &mut self.find else { return };
        if let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) {
            bar.matches.native(
                n,
                &bar.query.read(cx).value(),
                &bar.replacement.read(cx).value(),
                step,
                self.bounds.size,
                cx,
            );
            self.redraw(w, cx);
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        bar.matches.run(
            &mut tab.doc,
            &bar.query.read(cx).value(),
            &bar.replacement.read(cx).value(),
            step,
        );
        if bar.matches.count > 0 {
            tab.goto(&mut Host(w.text_system().clone()));
        }
        self.redraw(w, cx);
    }

    pub fn clear_find(&mut self) {
        if self.find.take().is_some()
            && let Some(tab) = self.tabs.get_mut(self.active).and_then(File::word_mut)
        {
            tab.doc.set_marks("search", Vec::new());
        }
        if let Some(n) = self.tabs.get_mut(self.active).and_then(File::native)
            && let Model::Picture(p) = &mut n.model
        {
            crate::pdf_find::request(p, "");
        }
    }

    pub fn close_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.clear_find();
        self.focus_editor(w, cx);
        self.redraw(w, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Matches, Step, WordView};
    use office_core::model::blocks_text;

    #[test]
    fn navigate_and_replace_unicode_then_undo() {
        let mut doc = WordView::blank();
        doc.insert_text("日本 Ω 日本 Ω 日本");
        let mut search = Matches::default();
        search.run(&mut doc, "日本", "", Step::Search);
        assert_eq!((search.index, search.count), (0, 3));
        search.run(&mut doc, "日本", "", Step::Previous);
        assert_eq!((search.index, search.count), (2, 3));
        search.run(&mut doc, "日本", "", Step::Next);
        assert_eq!(search.index, 0);
        search.run(&mut doc, "日本", "", Step::Next);
        search.run(&mut doc, "日本", "語", Step::Replace);
        assert_eq!(blocks_text(doc.body()), "日本 Ω 語 Ω 日本");
        assert_eq!((search.index, search.count), (1, 2));
        assert_eq!(doc.copy().0, "日本");
        search.run(&mut doc, "日本", "", Step::All);
        assert_eq!(blocks_text(doc.body()), " Ω 語 Ω ");
        assert_eq!(search.count, 0);
        doc.undo();
        assert_eq!(blocks_text(doc.body()), "日本 Ω 語 Ω 日本");
        doc.undo();
        assert_eq!(blocks_text(doc.body()), "日本 Ω 日本 Ω 日本");
    }

    #[test]
    fn edits_in_the_document_cannot_leave_stale_replacement_ranges() {
        let mut doc = WordView::blank();
        doc.insert_text("one one");
        let mut state = Matches::default();
        state.run(&mut doc, "one", "", Step::Search);
        doc.select_all();
        doc.insert_text("other content");
        state.run(&mut doc, "one", "wrong", Step::Replace);
        assert_eq!(state.count, 0);
        assert_eq!(blocks_text(doc.body()), "other content");
        state.run(&mut doc, "", "wrong", Step::All);
        assert_eq!(blocks_text(doc.body()), "other content");
    }

    #[test]
    fn native_matches_wrap_and_limit_replacements_to_the_current_result() {
        let mut hits = Matches::default();
        hits.advance(Step::Search, 12);
        hits.advance(Step::Previous, 12);
        assert_eq!(hits.advance(Step::Replace, 12), 11..12);
        hits.advance(Step::Next, 12);
        assert_eq!(hits.index, 0);
        hits.advance(Step::Next, 12);
        assert_eq!(hits.advance(Step::Replace, 12), 1..2);
        assert_eq!(hits.advance(Step::All, 11), 0..11);
        assert_eq!(hits.advance(Step::Replace, 0), 0..0);
        assert_eq!((hits.index, hits.count), (0, 0));
    }
}
