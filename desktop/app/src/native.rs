use super::*;
use anyhow::{Result, bail};
use file::SourceMode;
use office_core::model::CellRef;

impl Workspace {
    pub fn native_command(&mut self, cmd: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        if let Model::Source { state, mode, .. } = &mut n.model {
            use gpui_component::input;
            if let Some(offset) = cmd
                .strip_prefix("Heading ")
                .and_then(|s| s.parse::<usize>().ok())
            {
                *mode = SourceMode::Edit;
                state.update(cx, |e, cx| e.set_selected_range(offset..offset, cx));
                state.focus_handle(cx).focus(w, cx);
                cx.notify();
                return;
            }
            match cmd {
                "Find" | "Replace" => {
                    *mode = SourceMode::Edit;
                    state.update(cx, |input, cx| input.open_search(cmd == "Replace", cx));
                    state.focus_handle(cx).focus(w, cx);
                    cx.notify();
                    return;
                }
                "Cut" | "Copy" | "Paste" | "Undo" | "Redo" | "Select All" => {
                    let action: &dyn Action = match cmd {
                        "Undo" => &input::Undo,
                        "Redo" => &input::Redo,
                        "Copy" => &input::Copy,
                        "Paste" => &input::Paste,
                        "Cut" => &input::Cut,
                        _ => &input::SelectAll,
                    };
                    let focus = state.focus_handle(cx);
                    focus.focus(w, cx);
                    focus.dispatch_action(action, w, cx);
                    return;
                }
                _ => {}
            }
        }
        let mut host = Host(w.text_system().clone());
        let initial = match &mut n.model {
            Model::Sheet(s) if matches!(cmd, "Number format" | "Cell font" | "Cell size") => {
                let info = s.cell_info(s.selection().sheet, cell(s));
                Some(match cmd {
                    "Number format" => info.number_format,
                    "Cell font" => info.font.unwrap_or_else(|| "Calibri".into()),
                    _ => info.size.to_string(),
                })
            }
            Model::Sheet(s) if cmd == "Chart title" => s.sheets()[s.selection().sheet]
                .charts
                .get(n.chart.unwrap_or(usize::MAX))
                .map(|chart| chart.title.clone().unwrap_or_default()),
            Model::Sheet(s) if cmd == "Edit cell" || cmd == "Rename sheet" => {
                let sel = s.selection();
                Some(if cmd == "Rename sheet" {
                    s.sheets()[sel.sheet].name.clone()
                } else {
                    s.cell_info(sel.sheet, CellRef::new(sel.focus.0, sel.focus.1))
                        .input
                })
            }
            Model::Slides(_) if cmd == "Equation" => Some(String::new()),
            Model::Slides(v) if cmd == "Notes" => {
                Some(office_slides::notes_text(&v.doc, v.selection().active))
            }
            _ if matches!(cmd, "Find" | "Replace") => Some(String::new()),
            _ => cmd.strip_prefix("Type:").map(str::to_owned),
        };
        if let Some(value) = initial {
            let input = cx.new(|cx| InputState::new(w, cx).default_value(value));
            input.focus_handle(cx).focus(w, cx);
            let second = (cmd == "Replace").then(|| cx.new(|cx| InputState::new(w, cx)));
            self.dialog = Some((
                if cmd.starts_with("Type:") {
                    "Edit cell"
                } else {
                    cmd
                }
                .into(),
                input,
                second,
            ));
        } else if let Err(e) = n.command(cmd, &mut host, cx) {
            self.status = e.to_string();
        } else {
            self.focus_editor(w, cx)
        }
        cx.notify()
    }

    pub fn native_apply(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((name, a, b)) = &self.dialog else {
            return;
        };
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let text = a.read(cx).value();
        let by = b.as_ref().map(|v| v.read(cx).value()).unwrap_or_default();
        if let Err(err) = n.apply(name, &text, &by) {
            self.status = err.to_string()
        } else {
            self.dialog = None;
            self.focus_editor(w, cx)
        }
        cx.notify()
    }
    pub fn native_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        if matches!(n.model, Model::Source { .. }) {
            return;
        }
        let key = k.key.as_str();
        let primary = k.modifiers.platform || k.modifiers.control;
        let cmd = if primary {
            match key {
                "c" => "Copy",
                "x" => "Cut",
                "v" => "Paste",
                "z" if k.modifiers.shift => "Redo",
                "z" => "Undo",
                "y" => "Redo",
                "b" => "Bold",
                "i" => "Italic",
                "u" => "Underline",
                "d" => "Duplicate",
                "a" => "Select All",
                _ => return,
            }
        } else {
            match &mut n.model {
                Model::Sheet(s) => {
                    let sel = s.selection();
                    if n.chart.is_some() && matches!(key, "backspace" | "delete") {
                        return self.action("Delete chart", w, cx);
                    }
                    n.chart = None;
                    let (r, c) = sel.focus;
                    let next = match key {
                        "left" | "tab" if key == "left" || k.modifiers.shift => {
                            (r, c.saturating_sub(1))
                        }
                        "right" | "tab" => (r, c + 1),
                        "up" => (r.saturating_sub(1), c),
                        "down" => (r + 1, c),
                        "home" => (r, 0),
                        "pageup" => (r.saturating_sub(20), c),
                        "pagedown" => (r + 20, c),
                        "delete" | "backspace" => return self.action("Clear", w, cx),
                        "enter" | "f2" => return self.action("Edit cell", w, cx),
                        _ => {
                            if let Some(t) = &k.key_char {
                                self.action(&format!("Type:{t}"), w, cx)
                            }
                            return;
                        }
                    };
                    let g = s.grid(sel.sheet);
                    let next = (
                        next.0.min(g.rows.saturating_sub(1)),
                        next.1.min(g.cols.saturating_sub(1)),
                    );
                    s.select(
                        sel.sheet,
                        if k.modifiers.shift { sel.anchor } else { next },
                        next,
                    );
                    n.reveal_cell(self.bounds.size);
                    cx.stop_propagation();
                    self.text_input_changed(w, cx);
                    return;
                }
                Model::Slides(v) if v.selection().editing.is_some() => {
                    match key {
                        "escape" => v.end_edit(),
                        "enter" if k.modifiers.shift => v.line_break(),
                        "enter" => v.enter(),
                        "backspace" => v.backspace(false),
                        "delete" => v.delete_forward(false),
                        "left" | "right" | "up" | "down" | "home" | "end" => {
                            v.move_caret(&mut Host(w.text_system().clone()), key, k.modifiers.shift)
                        }
                        _ => {
                            if let Some(s) = &k.key_char {
                                v.insert_text(s)
                            } else {
                                return;
                            }
                        }
                    }
                    cx.stop_propagation();
                    self.text_input_changed(w, cx);
                    return;
                }
                Model::Slides(v) if !v.selection().frames.is_empty() => {
                    match key {
                        "delete" | "backspace" => v.delete_frames(),
                        "escape" => v.select_frames(vec![]),
                        "left" | "right" | "up" | "down" => {
                            let ids = v.selection().frames.clone();
                            let d = if k.modifiers.shift { 10. } else { 1. };
                            let (x, y) = match key {
                                "left" => (-d, 0.),
                                "right" => (d, 0.),
                                "up" => (0., -d),
                                _ => (0., d),
                            };
                            v.move_frames(&mut Host(w.text_system().clone()), &ids, x, y)
                        }
                        _ => {
                            let id = v.selection().frames[0];
                            if v.begin_edit(&mut Host(w.text_system().clone()), id, None)
                                && let Some(s) = &k.key_char
                            {
                                v.insert_text(s)
                            }
                        }
                    }
                    cx.stop_propagation();
                    self.text_input_changed(w, cx);
                    return;
                }
                _ => match key {
                    "left" | "pageup" | "up" => "Previous",
                    "right" | "pagedown" | "down" => "Next",
                    _ => return,
                },
            }
        };
        self.action(cmd, w, cx);
        cx.stop_propagation();
    }
}
fn cell(s: &office_sheets::view::SheetsView) -> CellRef {
    let (r, c) = s.selection().focus;
    CellRef::new(r, c)
}
impl Native {
    fn apply(&mut self, name: &str, text: &str, by: &str) -> Result<()> {
        if matches!(name, "Find" | "Replace") && text.is_empty() {
            bail!("Enter a search term")
        }
        match &mut self.model {
            Model::Sheet(v) => {
                let sel = v.selection();
                match name {
                    "Edit cell" => {
                        if v.refusal(sel.sheet, cell(v), text).is_some() {
                            bail!("Value rejected by cell validation")
                        }
                        v.set_input(sel.sheet, cell(v), text)
                    }
                    "Number format" | "Cell font" | "Cell size" => {
                        let mut patch = office_sheets::view::FormatPatch::default();
                        match name {
                            "Number format" => patch.number_format = Some(text.into()),
                            "Cell font" => patch.font = Some(text.into()),
                            _ => {
                                let size: f64 = text.parse()?;
                                if !(1.0..=409.).contains(&size) {
                                    bail!("Choose a size from 1 to 409")
                                };
                                patch.size = Some(size)
                            }
                        }
                        v.format(sel.sheet, sel.range(), &patch)
                    }
                    "Chart title" => {
                        if let Some(index) = self.chart {
                            v.set_chart(
                                sel.sheet,
                                index,
                                &office_sheets::view::ChartPatch {
                                    title: Some(text.into()),
                                    ..Default::default()
                                },
                            )
                        }
                    }
                    "Rename sheet" => v.rename_sheet(sel.sheet, text),
                    "Find" | "Replace" => {
                        let hits = v.find(text);
                        let Some(&(i, p)) = hits.first() else {
                            bail!("No results")
                        };
                        if name == "Replace" {
                            v.replace(&hits, text, by);
                        } else {
                            v.select(i, (p.row, p.col), (p.row, p.col));
                            self.offset = (v.grid(i).x(p.col), v.grid(i).y(p.row))
                        }
                    }
                    _ => bail!("Unavailable command"),
                }
            }
            Model::Slides(v) => {
                if name == "Equation" {
                    if text.trim().is_empty() {
                        bail!("Enter a LaTeX expression")
                    }
                    if !office_math::has_font() {
                        office_math::set_font(
                            include_bytes!("../../../src/engine/fonts/math/latinmodern-math.otf")
                                .to_vec(),
                        );
                    }
                    let math = office_math::tex::parse(text, true).map_err(anyhow::Error::msg)?;
                    let eq =
                        office_math::omml::write(&math, office_math::OmmlTarget::Slides, 28., 0);
                    let layout = office_math::layout(&math, 28. * 96. / 72.)
                        .ok_or_else(|| anyhow::anyhow!("Unable to lay out equation"))?;
                    let (w, h) = (layout.width + 12., layout.ascent + layout.descent + 12.);
                    let spec = serde_json::json!({"v":1,"latex":text,"display":true,"fontSizePt":28,"color":"#000000","w":w,"h":h,"fingerprint":eq.fingerprint});
                    let tag = format!("{}{spec}", office_slides::view::LATEX_MATH_PREFIX);
                    if v.insert_math(&tag, &eq.xml, &eq.linear, w, h) == 0 {
                        bail!("Cannot insert equation")
                    }
                } else if name == "Notes" {
                    v.set_notes(v.selection().active, text)
                } else {
                    let hits = v.find(text);
                    let Some(&(i, id)) = hits.first() else {
                        bail!("No results")
                    };
                    if name == "Replace" {
                        v.replace(&hits, text, by);
                    } else {
                        v.set_active(i);
                        v.select_frames(vec![id]);
                    }
                }
            }
            _ => bail!("Unavailable command"),
        }
        Ok(())
    }
    fn command(&mut self, cmd: &str, host: &mut Host, cx: &mut App) -> Result<()> {
        match cmd {
            "Plus" | "Minus" => {
                self.fit = false;
                self.zoom = (self.zoom + if cmd == "Plus" { 0.1 } else { -0.1 }).clamp(0.1, 4.);
                return Ok(());
            }
            "Fit" => {
                self.fit = true;
                self.zoom = 1.;
                self.offset = (0., 0.);
                return Ok(());
            }
            _ => {}
        }
        match &mut self.model {
            Model::Source { mode, .. } => match cmd {
                "Read" => *mode = SourceMode::Read,
                "Edit with preview" => *mode = SourceMode::Split,
                "Edit source" => *mode = SourceMode::Edit,
                _ => bail!("Use the editor keyboard shortcut"),
            },
            Model::Picture(p) => {
                if let Some(i) = cmd.strip_prefix("Page ") {
                    p.go(i.parse()?)?
                } else {
                    p.command(cmd)?
                }
            }
            Model::Sheet(v) => {
                let sel = v.selection();
                let i = sel.sheet;
                let r = sel.range();
                let info = v.cell_info(i, cell(v));
                if matches!(
                    cmd,
                    "Undo" | "Redo" | "New sheet" | "Delete sheet" | "Find" | "Replace"
                ) || cmd.starts_with("Sheet ")
                {
                    self.chart = None
                }
                let mut patch = office_sheets::view::FormatPatch::default();
                match cmd {
                    "Copy" | "Cut" => {
                        let (text, data) = v.copy(i, r, None);
                        cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(
                            text,
                            serde_json::to_string(&data)?,
                        ));
                        if cmd == "Cut" {
                            v.clear(i, r)
                        }
                    }
                    "Paste" => {
                        if let Some(it) = cx.read_from_clipboard()
                            && let Some(text) = it.text()
                        {
                            v.paste(
                                i,
                                r,
                                &text,
                                it.metadata().and_then(|m| serde_json::from_str(m).ok()),
                            )
                        }
                    }
                    "Undo" => {
                        v.undo();
                    }
                    "Redo" => {
                        v.redo();
                    }
                    "Insert chart" => {
                        let Some(index) = v.add_chart(i, r, office_core::model::ChartKind::Column)
                        else {
                            bail!("Select cells with numbers to plot")
                        };
                        let anchor = v.sheets()[i].charts[index].anchor;
                        let (x, y, _, _) = v.grid(i).chart_rect(&anchor);
                        self.offset = ((x - 48.).max(0.), (y - 24.).max(0.));
                        self.chart = Some(index);
                    }
                    "Delete chart" => {
                        if let Some(index) = self.chart.take() {
                            v.delete_chart(i, index)
                        }
                    }
                    "Column chart" | "Bar chart" | "Line chart" | "Pie chart" | "Area chart"
                    | "Doughnut" | "Scatter" => {
                        if let Some(index) = self.chart {
                            use office_core::model::ChartKind::*;
                            let kind = match cmd {
                                "Bar chart" => Bar,
                                "Line chart" => Line,
                                "Pie chart" => Pie,
                                "Area chart" => Area,
                                "Doughnut" => Doughnut,
                                "Scatter" => Scatter,
                                _ => Column,
                            };
                            v.set_chart(
                                i,
                                index,
                                &office_sheets::view::ChartPatch {
                                    kind: Some(kind),
                                    ..Default::default()
                                },
                            )
                        }
                    }
                    "Clear" => v.clear(i, r),
                    "New sheet" => v.add_sheet(),
                    "Delete sheet" if v.sheets().len() > 1 => v.delete_sheet(i),
                    "Merge" => v.toggle_merge(i, r),
                    "Fit columns" => v.fit_columns(host, i),
                    "Row below" => v.shift_rows(i, r.end.row + 1, 1),
                    "Column right" => v.shift_cols(i, r.end.col + 1, 1),
                    "Make table" => {
                        v.create_table(i, r).map_err(anyhow::Error::msg)?;
                    }
                    "Row above" => v.shift_rows(i, r.start.row, 1),
                    "Delete row" => v.shift_rows(i, r.start.row, -1),
                    "Column left" => v.shift_cols(i, r.start.col, 1),
                    "Delete column" => v.shift_cols(i, r.start.col, -1),
                    "Select All" => {
                        let (rows, cols) = v.grid(i).content;
                        v.select(i, (0, 0), (rows.saturating_sub(1), cols.saturating_sub(1)))
                    }
                    _ if cmd.starts_with("Sheet ") => {
                        let idx = cmd[6..].parse()?;
                        if idx < v.sheets().len() {
                            v.select(idx, (0, 0), (0, 0));
                            self.offset = (0., 0.)
                        }
                    }
                    _ => {
                        match cmd {
                            "Bold" => patch.bold = Some(!info.bold),
                            "Italic" => patch.italic = Some(!info.italic),
                            "Underline" => patch.underline = Some(!info.underline),
                            "Wrap" => patch.wrap = Some(!info.wrap),
                            "Borders" => patch.borders = Some("all".into()),
                            "AlignLeft" | "AlignRight" | "AlignCenter" => {
                                patch.align = Some(cmd[5..].to_lowercase())
                            }
                            "Strikethrough" => patch.strike = Some(!info.strike),
                            "Percent" => patch.number_format = Some("0.00%".into()),
                            "General" => patch.number_format = Some("General".into()),
                            "Fill" => patch.fill = Some("FFF2CC".into()),
                            _ => bail!("Unavailable command"),
                        }
                        v.format(i, r, &patch)
                    }
                }
            }
            Model::Slides(v) => {
                let i = v.selection().active;
                let ids = v.selection().frames.clone();
                let editing = v.selection().editing.is_some();
                match cmd {
                    "Previous" => v.set_active(i.saturating_sub(1)),
                    "Next" => v.set_active((i + 1).min(v.slides().len().saturating_sub(1))),
                    "New slide" => v.add_slide(i, None),
                    "Move up" if i > 0 => v.move_slide(i, i - 1),
                    "Move down" if i + 1 < v.slides().len() => v.move_slide(i, i + 1),
                    "None" | "Fade" | "Push" | "Wipe" => v.set_transition(
                        &[i],
                        (cmd != "None").then(|| office_slides::Transition {
                            kind: cmd.to_lowercase(),
                            direction: None,
                            duration_ms: Some(500),
                            on_click: true,
                            after_ms: None,
                        }),
                    ),
                    "Use on every slide" => {
                        let transition = office_slides::transition(&v.slides()[i]);
                        v.set_transition(&(0..v.slides().len()).collect::<Vec<_>>(), transition)
                    }
                    "Duplicate slide" => v.duplicate_slides(&[i]),
                    "Delete slide" => v.delete_slides(&[i]),
                    "Hide slide" => v.toggle_hidden(&[i]),
                    "Undo" => {
                        v.undo();
                    }
                    "Redo" => {
                        v.redo();
                    }
                    "Delete" => v.delete_frames(),
                    "Duplicate" => v.duplicate_frames(),
                    "Group" => v.group(host),
                    "Ungroup" => v.ungroup(),
                    "Select All" if editing => v.select_all_text(),
                    "Copy" | "Cut" => {
                        let text = if editing {
                            v.copy_text()
                        } else {
                            v.copy_frames()
                        };
                        if !text.is_empty() {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            if cmd == "Cut" {
                                if editing {
                                    v.backspace(false)
                                } else {
                                    v.delete_frames()
                                }
                            }
                        }
                    }
                    "Paste" => {
                        if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
                            if editing {
                                v.insert_text(&text)
                            } else if !v.paste_frames(&text) {
                                let id = v.insert_text_box();
                                v.begin_edit(host, id, None);
                                v.insert_text(&text)
                            }
                        }
                    }
                    "Rectangle" | "Ellipse" => {
                        v.insert_shape(if cmd == "Rectangle" {
                            "rect"
                        } else {
                            "ellipse"
                        });
                    }
                    "Insert table" => {
                        v.insert_table(3, 3);
                    }
                    "Text box" => {
                        let id = v.insert_text_box();
                        v.begin_edit(host, id, None);
                    }
                    "Fill" => v.set_fill(Some("A9C6FF")),
                    "No fill" => v.set_fill(None),
                    "Bold" | "Italic" | "Underline" => {
                        v.text_style(&office_slides::view::TextPatch {
                            bold: (cmd == "Bold").then_some(true),
                            italic: (cmd == "Italic").then_some(true),
                            underline: (cmd == "Underline").then_some(true),
                            ..Default::default()
                        })
                    }
                    "Flip horizontal" => v.flip(host, true),
                    "Flip vertical" => v.flip(host, false),
                    "Front" => v.restack("front"),
                    "Back" => v.restack("back"),
                    "Edit text" if !ids.is_empty() => {
                        v.begin_edit(host, ids[0], None);
                    }
                    _ if cmd.starts_with("Slide ") => {
                        let idx = cmd[6..].parse()?;
                        if idx < v.slides().len() {
                            v.set_active(idx)
                        }
                    }
                    _ => bail!("Select an object to edit"),
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{CellRef, Model, Native, Result};
    use office_sheets::view::SheetsView;
    use office_slides::view::SlidesView;

    fn native(model: Model) -> Native {
        Native {
            model,
            name: String::new(),
            path: None,
            original: None,
            zoom: 1.,
            fit: true,
            styles: vec![],
            origin: Default::default(),
            offset: (0., 0.),
            drag: None,
            draft: Default::default(),
            sharing: None,
            links: Default::default(),
            chart: None,
        }
    }

    #[test]
    fn cell_and_formula_round_trip() -> Result<()> {
        let mut n = native(Model::Sheet(Box::new(SheetsView::blank(
            office_core::Kind::Sheets,
        ))));
        n.apply("Edit cell", "21", "")?;
        let Model::Sheet(v) = &mut n.model else {
            unreachable!()
        };
        v.select(0, (0, 1), (0, 1));
        n.apply("Edit cell", "=A1*2", "")?;
        let Model::Sheet(v) = &mut n.model else {
            unreachable!()
        };
        assert!(v.undo());
        assert!(v.redo());
        let bytes = v.save()?;
        let book = SheetsView::open_with_now_arc(bytes.into(), "book.xlsx", None)?;
        assert_eq!(book.cell_info(0, CellRef::new(0, 1)).display, "42");
        Ok(())
    }

    #[test]
    fn slide_text_notes_and_history() -> Result<()> {
        let mut n = native(Model::Slides(Box::new(SlidesView::blank())));
        n.apply("Notes", "Presenter notes", "")?;
        n.apply("Equation", "x^2", "")?;
        let Model::Slides(v) = &mut n.model else {
            unreachable!()
        };
        let id = v.insert_text_box();
        let mut host = office_engine::measure::FixedMeasurer::default();
        assert!(v.begin_edit(&mut host, id, None));
        v.insert_text("Title");
        v.end_edit();
        assert!(v.undo());
        assert!(v.redo());
        let bytes = v.save()?;
        let deck = SlidesView::open(&bytes)?;
        assert_eq!(office_slides::notes_text(&deck.doc, 0), "Presenter notes");
        assert!(!deck.find("Title").is_empty());
        assert!(deck.has_math());
        Ok(())
    }
}
