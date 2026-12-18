// Typing into the grid through the platform's text input, so dead keys and input
// methods start a cell as plain keys do. Main's grid keeps a hidden text box for
// this and starts the edit when a composition ends.
use super::*;
use std::ops::Range;

/// The grid's text input while no cell is being typed into.
pub struct SheetIme {
    pub workspace: WeakEntity<Workspace>,
    /// What an input method is composing, before it is committed.
    pub marked: Option<String>,
}

impl SheetIme {
    fn len(&self) -> usize {
        self.marked
            .as_deref()
            .map_or(0, |m| m.encode_utf16().count())
    }
    fn refresh(&self, cx: &mut Context<Self>) {
        let _ = self.workspace.update(cx, |_, cx| cx.notify());
    }
}

impl EntityInputHandler for SheetIme {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let units: Vec<u16> = self
            .marked
            .as_deref()
            .unwrap_or("")
            .encode_utf16()
            .collect();
        let r = r.start.min(units.len())..r.end.min(units.len());
        *actual = Some(r.clone());
        Some(String::from_utf16_lossy(&units[r]))
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let n = self.len();
        Some(UTF16Selection {
            range: n..n,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|_| 0..self.len())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        self.refresh(cx)
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = None;
        let text = text.to_owned();
        if text.is_empty() || text.chars().any(char::is_control) {
            return self.refresh(cx);
        }
        let _ = self.workspace.update(cx, |a, cx| a.sheet_type(text, w, cx));
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = (!text.is_empty()).then(|| text.to_owned());
        self.refresh(cx)
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.workspace.upgrade()?.read(cx).sheet_focus_bounds()
    }
    fn character_index_for_point(
        &mut self,
        _: gpui::Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Workspace {
    /// Text typed on the grid: it starts the focused cell, or goes on in a cell
    /// already started whose own text box hasn't taken the keys yet.
    pub fn sheet_type(&mut self, text: String, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(e) = self.sheet_ref().and_then(|s| s.edit.as_ref()) {
            let input = e.input.clone();
            input.update(cx, |s, cx| s.insert(text, w, cx));
            return;
        }
        if self
            .sheet_ref()
            .is_some_and(|s| matches!(s.drag, Some(sheet::Drag::Fill { .. })))
        {
            return;
        }
        let _ = self.sheet_begin(Some(text), false, w, cx);
        self.redraw(w, cx)
    }

    /// The focused cell in window coordinates, where an input method shows its choices.
    pub fn sheet_focus_bounds(&self) -> Option<Bounds<Pixels>> {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return None;
        };
        let Model::Sheet(s) = &n.model else {
            return None;
        };
        let st = s.selection();
        let g = s.cached_grid(st.sheet)?;
        let pane = sheet::Pane::new(g, n.zoom, n.offset);
        let (r, c) = st.focus;
        let (x, y) = (pane.sx(g.x(c)), pane.sy(g.y(r)));
        Some(Bounds::new(
            self.bounds.origin + point(px(x as f32), px(y as f32)),
            size(
                px((g.width(c) * n.zoom) as f32),
                px((g.height(r) * n.zoom) as f32),
            ),
        ))
    }
}
