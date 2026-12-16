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

impl Workspace {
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
}
