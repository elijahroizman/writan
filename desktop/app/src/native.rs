use super::*;
use anyhow::{Result, bail};
use file::SourceMode;
use office_core::model::CellRef;

impl Workspace {
    pub fn native_command(&mut self, cmd: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        if matches!(&n.model, Model::Slides(_) | Model::Sheet(_))
            && matches!(cmd, "Find" | "Replace")
        {
            return self.open_find(cmd == "Replace", w, cx);
        }
        if cmd == "Toggle notes" {
            n.notes.toggle(w);
            self.focus.focus(w, cx);
            cx.notify();
            return;
        }
        if matches!(cmd, "Add text" | "Add initials" | "Date")
            && matches!(&n.model,Model::Picture(p) if p.pdf())
        {
            let value = if cmd == "Date" {
                time::OffsetDateTime::now_local()
                    .unwrap_or_else(|_| time::OffsetDateTime::now_utc())
                    .date()
                    .to_string()
            } else {
                String::new()
            };
            let state = cx.new(|cx| InputState::new(w, cx).default_value(value));
            state.focus_handle(cx).focus(w, cx);
            state.update(cx, |s, cx| s.select_all(w, cx));
            self.dialog = Some((cmd.into(), state, None));
            cx.notify();
            return;
        }
        if let Model::Source {
            state,
            mode,
            preview,
            ..
        } = &mut n.model
        {
            use gpui_component::input;
            if let Some(offset) = cmd
                .strip_prefix("Heading ")
                .and_then(|s| s.parse::<usize>().ok())
            {
                if *mode != SourceMode::Edit
                    && let Some(preview) = preview
                {
                    let source = state.read(cx).value();
                    let title = source.get(offset..).unwrap_or_default();
                    let content = title.trim_start().trim_start_matches('#').trim_start();
                    preview.jump(offset + title.len() - content.len(), cx);
                }
                if *mode != SourceMode::Read {
                    state.update(cx, |e, cx| e.set_selected_range(offset..offset, cx));
                    state.focus_handle(cx).focus(w, cx);
                }
                cx.notify();
                return;
            }
            if *mode == SourceMode::Read
                && let Some(preview) = preview
            {
                match cmd {
                    "Undo" | "Redo" => {
                        // Route history through the editor even while the preview
                        // is the only visible pane. Wait for its dispatch node.
                        let editor = state.focus_handle(cx);
                        let restore = self.focus.clone();
                        let undo = cmd == "Undo";
                        editor.focus(w, cx);
                        cx.notify();
                        w.on_next_frame(move |w, cx| {
                            if !editor.is_focused(w) {
                                return;
                            }
                            if undo {
                                editor.dispatch_action(&input::Undo, w, cx)
                            } else {
                                editor.dispatch_action(&input::Redo, w, cx)
                            }
                            restore.focus(w, cx);
                            w.refresh();
                        });
                        return;
                    }
                    "Copy" => {
                        let text = preview.view.read(cx).selected_text();
                        if !text.is_empty() {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                        }
                        return;
                    }
                    "Select All" => {
                        preview.view.update(cx, |v, cx| v.select_all(cx));
                        return;
                    }
                    "Cut" | "Paste" => return,
                    _ => {}
                }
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
        if matches!(n.model, Model::Sheet(_))
            && matches!(
                cmd,
                "Conditional formatting" | "Data validation" | "Borders"
            )
        {
            self.menu = cmd.to_owned();
            cx.notify();
            return;
        }
        if let Model::Slides(v) = &mut n.model {
            match cmd {
                "Shape" | "Theme" | "Layout" | "Transition" => {
                    self.menu = cmd.into();
                    cx.notify();
                    return;
                }
                "Check layout" => {
                    self.slide_checks = crate::check::inspect_slides(
                        v,
                        &mut host,
                        &w.text_system().all_font_names(),
                    );
                    self.menu = "Slide checks".into();
                    cx.notify();
                    return;
                }
                _ if cmd.starts_with("Show issue ") => {
                    if let Some((slide, id, _)) = cmd[11..]
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| self.slide_checks.get(i))
                    {
                        v.set_active(*slide);
                        v.select_frames(vec![*id]);
                    }
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }
        if let Model::Picture(p) = &mut n.model
            && let Some(id) = cmd
                .strip_prefix("PDF field ")
                .and_then(|s| s.parse::<usize>().ok())
        {
            let Some(field) = p.fields.get(id) else {
                return;
            };
            if field.button {
                if let Err(e) = p.fill_field(id, "") {
                    self.status = e.to_string()
                }
            } else {
                let state = cx.new(|cx| InputState::new(w, cx).default_value(field.value.clone()));
                state.focus_handle(cx).focus(w, cx);
                state.update(cx, |s, cx| s.select_all(w, cx));
                self.dialog = Some((cmd.into(), state, None));
            }
            cx.notify();
            return;
        }
        let initial = match &mut n.model {
            Model::Slides(v) if matches!(cmd, "Advance after (s)" | "Duration (s)") => {
                let transition = office_slides::transition(&v.slides()[v.selection().active]);
                Some(
                    transition
                        .and_then(|t| {
                            if cmd == "Duration (s)" {
                                t.duration_ms
                            } else {
                                t.after_ms
                            }
                        })
                        .map(|ms| (ms as f64 / 1000.).to_string())
                        .unwrap_or_default(),
                )
            }
            Model::Slides(_) if cmd == "Video" => Some(String::new()),
            Model::Slides(v) if cmd == "Link" => Some(selected_link(v).unwrap_or_default()),

            Model::Sheet(s) if cmd == "Rows" || cmd == "Columns" => {
                let g = s.grid(s.selection().sheet);
                Some(if cmd == "Rows" { g.rows } else { g.cols }.to_string())
            }
            Model::Sheet(s) if cmd == "Rename table" => {
                s.table_at(s.selection().sheet, cell(s)).map(|t| t.name)
            }
            Model::Sheet(s) if matches!(cmd, "Baseline" | "PaintBucket") => {
                let info = s.cell_info(s.selection().sheet, cell(s));
                Some(
                    if cmd == "Baseline" {
                        info.color
                    } else {
                        info.fill
                    }
                    .unwrap_or_default(),
                )
            }
            Model::Sheet(_) if is_condition(cmd) || is_validation(cmd) => Some(String::new()),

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
            _ => cmd.strip_prefix("Type:").map(str::to_owned),
        };
        if let Some(value) = initial {
            let input = cx.new(|cx| InputState::new(w, cx).default_value(value));
            input.focus_handle(cx).focus(w, cx);
            let second = matches!(
                cmd,
                "Between" | "Whole numbers" | "Decimal numbers" | "Date range" | "Text length"
            )
            .then(|| cx.new(|cx| InputState::new(w, cx).placeholder("Maximum")));
            self.dialog = Some((
                match cmd {
                    "Baseline" => "Text color (#RRGGBB)",
                    "PaintBucket" => "Fill color (#RRGGBB)",
                    _ if cmd.starts_with("Type:") => "Edit cell",
                    _ => cmd,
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
        if let Model::Source { mode, .. } = &n.model {
            if *mode == SourceMode::Read && (k.modifiers.control || k.modifiers.platform) {
                let command = match k.key.as_str() {
                    "z" if k.modifiers.shift => "Redo",
                    "z" => "Undo",
                    "y" => "Redo",
                    "c" => "Copy",
                    "a" => "Select All",
                    _ => return,
                };
                self.native_command(command, w, cx)
            }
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
                Model::Picture(p) if p.pdf() && key == "escape" => "Pointer",
                Model::Picture(p) if p.pdf() && !n.fit && matches!(key, "up" | "down") => {
                    if let Some(pages) = &n.pages {
                        pages
                            .list
                            .scroll_by(px(if key == "up" { -48. } else { 48. }));
                        crate::pages::Pages::after_scroll(cx.entity().downgrade(), p.generation, w);
                        cx.notify();
                        cx.stop_propagation();
                    }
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
// The native engine's development lookup uses its source directory. Installed
// builds must carry the same theme files as the web editor.
fn theme_bytes(name: &str) -> Result<Vec<u8>> {
    use std::io::{self, Read};
    if name == "Default" {
        return Ok(Vec::new());
    }
    const INDEX: &[(&str, u64, usize)] = include!(concat!(env!("OUT_DIR"), "/themes.rs"));
    const DATA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/themes.br"));
    let Some(&(_, offset, len)) = INDEX.iter().find(|&&(theme, _, _)| theme == name) else {
        bail!("Unknown theme");
    };
    // Only the selected deck needs to be materialized. Do not retain it after
    // the engine has copied the requested master and layouts into the document.
    let mut decoder = brotli_decompressor::Decompressor::new(DATA, 8192);
    io::copy(&mut decoder.by_ref().take(offset), &mut io::sink())?;
    let mut bytes = vec![0; len];
    decoder.read_exact(&mut bytes)?;
    Ok(bytes)
}
fn selected_link(v: &office_slides::view::SlidesView) -> Option<String> {
    v.frame(*v.selection().frames.first()?)?
        .link
        .as_ref()?
        .url
        .clone()
}
pub fn allowed_link(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && !url.chars().any(char::is_control)
}
fn web_link(text: &str) -> Result<String> {
    let text = text.trim();
    let link = if text.contains("://") {
        text.to_owned()
    } else {
        format!("https://{text}")
    };
    anyhow::ensure!(
        allowed_link(&link) && url::Url::parse(&link)?.host_str().is_some(),
        "Enter a valid HTTP or HTTPS link"
    );
    Ok(link)
}
fn video_poster() -> Result<Vec<u8>> {
    use image::ImageEncoder;
    // Offline poster. Do not contact a third-party thumbnail host on paste.
    let im = image::RgbImage::from_fn(640, 360, |x, y| {
        let (x, y) = (x as i32 - 320, y as i32 - 180);
        image::Rgb(if (-22..=31).contains(&x) && y.abs() * 2 <= 31 - x {
            [255, 255, 255]
        } else if x * x + y * y < 58 * 58 {
            [55, 100, 210]
        } else {
            [23, 28, 42]
        })
    });
    let mut bytes = vec![];
    image::codecs::png::PngEncoder::new(&mut bytes).write_image(
        &im,
        640,
        360,
        image::ExtendedColorType::Rgb8,
    )?;
    Ok(bytes)
}
fn is_condition(name: &str) -> bool {
    matches!(
        name,
        "Greater than" | "Less than" | "Equal to" | "Between" | "Text contains" | "Formula rule"
    )
}
fn is_validation(name: &str) -> bool {
    matches!(
        name,
        "List of values"
            | "Whole numbers"
            | "Decimal numbers"
            | "Date range"
            | "Text length"
            | "Custom formula"
    )
}
fn apply_condition(
    v: &mut office_sheets::view::SheetsView,
    name: &str,
    text: &str,
    by: &str,
) -> Result<()> {
    let sel = v.selection();
    let (kind, op) = match name {
        "Greater than" => ("cellIs", "greaterThan"),
        "Less than" => ("cellIs", "lessThan"),
        "Equal to" => ("cellIs", "equal"),
        "Between" => ("cellIs", "between"),
        "Text contains" => ("containsText", ""),
        "Formula rule" => ("expression", ""),
        "Above average" | "Below average" => ("aboveAverage", ""),
        "Duplicate values" => ("duplicateValues", ""),
        "Unique values" => ("uniqueValues", ""),
        "Color scale" => ("colorScale", ""),
        "Data bars" => ("dataBar", ""),
        _ => bail!("Unknown conditional format"),
    };
    let colors = match kind {
        "colorScale" => vec!["F8696B".into(), "FFEB84".into(), "63BE7B".into()],
        "dataBar" => vec!["638EC6".into()],
        _ => vec![],
    };
    let spec = office_sheets::rules::RuleSpec {
        range: sel.range().to_string(),
        kind: kind.into(),
        operator: op.into(),
        value1: text.into(),
        value2: by.into(),
        text: text.into(),
        below: name == "Below average",
        fill: colors.is_empty().then(|| "FFC7CE".into()),
        color: colors.is_empty().then(|| "9C0006".into()),
        colors,
        ..Default::default()
    };
    v.set_conditional(sel.sheet, None, &spec)
        .map_err(anyhow::Error::msg)
}
fn apply_validation(
    v: &mut office_sheets::view::SheetsView,
    name: &str,
    text: &str,
    by: &str,
) -> Result<()> {
    let sel = v.selection();
    let kind = match name {
        "List of values" => "list",
        "Whole numbers" => "whole",
        "Decimal numbers" => "decimal",
        "Date range" => "date",
        "Text length" => "textLength",
        "Custom formula" => "custom",
        _ => bail!("Unknown validation rule"),
    };
    let mut spec = v.validation_spec(sel.sheet, cell(v)).unwrap_or_else(|| {
        office_sheets::rules::ValidationSpec {
            allow_blank: true,
            dropdown: true,
            show_error: true,
            error_style: "stop".into(),
            ..Default::default()
        }
    });
    spec.kind = kind.into();
    spec.operator = "between".into();
    spec.value1 = text.into();
    spec.value2 = by.into();
    v.set_validation(sel.sheet, sel.range(), &spec)
        .map_err(anyhow::Error::msg)
}
fn cell(s: &office_sheets::view::SheetsView) -> CellRef {
    let (r, c) = s.selection().focus;
    CellRef::new(r, c)
}
impl Native {
    fn apply(&mut self, name: &str, text: &str, by: &str) -> Result<()> {
        match &mut self.model {
            Model::Picture(p) if matches!(name, "Add text" | "Add initials" | "Date") => {
                anyhow::ensure!(
                    !text.trim().is_empty() && text.chars().count() <= 256,
                    "Enter up to 256 characters"
                );
                crate::forms::latin_hex(text)?;
                p.tool = match name {
                    "Date" => annotation::Tool::Date,
                    "Add initials" => annotation::Tool::Initials,
                    _ => annotation::Tool::Text,
                };
                p.pending = Some(annotation::Mark::Text(text.into()));
            }
            Model::Picture(p) if name.starts_with("PDF field ") => {
                p.fill_field(name[10..].parse()?, text)?
            }

            Model::Sheet(v) => {
                let sel = v.selection();
                match name {
                    "Rows" | "Columns" => {
                        let value = text.parse::<u32>()?;
                        let g = v.grid(sel.sheet);
                        let (rows, cols) = if name == "Rows" {
                            (value, g.cols)
                        } else {
                            (g.rows, value)
                        };
                        anyhow::ensure!(
                            (1..=office_sheets::MAX_ROWS).contains(&rows)
                                && (1..=office_sheets::MAX_COLS).contains(&cols),
                            "Enter a valid sheet size"
                        );
                        v.set_sheet_size(sel.sheet, rows, cols);
                    }
                    "Rename table" => {
                        let t = v
                            .table_at(sel.sheet, cell(v))
                            .ok_or_else(|| anyhow::anyhow!("Select a table"))?;
                        v.rename_table(&t.name, text).map_err(anyhow::Error::msg)?;
                    }
                    "Text color (#RRGGBB)" | "Fill color (#RRGGBB)" => {
                        let color = text.trim().trim_start_matches('#').to_uppercase();
                        anyhow::ensure!(
                            color.is_empty()
                                || color.len() == 6 && color.bytes().all(|c| c.is_ascii_hexdigit()),
                            "Enter six hex digits, or clear for automatic"
                        );
                        let mut patch = office_sheets::view::FormatPatch::default();
                        if name.starts_with("Text") {
                            patch.color = Some(color)
                        } else {
                            patch.fill = Some(color)
                        }
                        v.format(sel.sheet, sel.range(), &patch);
                    }
                    _ if is_condition(name) => apply_condition(v, name, text, by)?,
                    _ if is_validation(name) => apply_validation(v, name, text, by)?,
                    "Edit cell" => {
                        if let Some(reason) = v.refusal(sel.sheet, cell(v), text) {
                            bail!(
                                "{}",
                                reason
                                    .message
                                    .as_deref()
                                    .unwrap_or("Value rejected by cell validation")
                            )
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
                    _ => bail!("Unavailable command"),
                }
            }
            Model::Slides(v) => {
                if matches!(name, "Advance after (s)" | "Duration (s)") {
                    let i = v.selection().active;
                    let mut transition = office_slides::transition(&v.slides()[i]).unwrap_or(
                        office_slides::Transition {
                            kind: String::new(),
                            direction: None,
                            duration_ms: None,
                            on_click: true,
                            after_ms: None,
                        },
                    );
                    let ms = if text.trim().is_empty() {
                        None
                    } else {
                        let seconds = text.parse::<f64>()?;
                        anyhow::ensure!(
                            (0.0..=u32::MAX as f64 / 1000.).contains(&seconds),
                            "Enter a valid duration in seconds"
                        );
                        Some((seconds * 1000.).round() as u32)
                    };
                    if name == "Advance after (s)" {
                        transition.after_ms = ms
                    } else {
                        transition.duration_ms = ms
                    }
                    v.set_transition(&[i], Some(transition));
                } else if name == "Video" {
                    let link = web_link(text)?;
                    let poster = video_poster()?;
                    let id =
                        v.insert_image(poster, "image/png", 1280., 720., &format!("Video: {link}"));
                    anyhow::ensure!(id != 0, "Cannot insert a video poster");
                    v.set_link(id, Some(&link));
                } else if name == "Link" {
                    let link = if text.trim().is_empty() {
                        None
                    } else {
                        Some(web_link(text)?)
                    };
                    let id = *v
                        .selection()
                        .frames
                        .first()
                        .ok_or_else(|| anyhow::anyhow!("Select a slide object"))?;
                    v.set_link(id, link.as_deref());
                } else if name == "Equation" {
                    if text.trim().is_empty() {
                        bail!("Enter a LaTeX expression")
                    }
                    if !office_math::has_font() {
                        office_math::set_font(crate::paint::math_font());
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
                    bail!("Unavailable command")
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
            Model::Source {
                mode,
                preview: Some(_),
                ..
            } => match cmd {
                "Cycle view" => {
                    *mode = match *mode {
                        SourceMode::Read => SourceMode::Split,
                        SourceMode::Split => SourceMode::Edit,
                        SourceMode::Edit => SourceMode::Read,
                    }
                }
                "Read" => *mode = SourceMode::Read,
                "Edit with preview" => *mode = SourceMode::Split,
                "Edit source" => *mode = SourceMode::Edit,
                _ => bail!("Use the editor keyboard shortcut"),
            },
            Model::Source { .. } => bail!("This view is available for Markdown files"),
            Model::Picture(p) => {
                if cmd == "Copy" && p.pdf() {
                    if let Some(s) = &p.selection
                        && !s.selected().is_empty()
                    {
                        cx.write_to_clipboard(ClipboardItem::new_string(s.selected().into()));
                    }
                } else if cmd == "Select All" && p.pdf() {
                    p.command("Pointer")?;
                    if let Some(s) = p.text_layer() {
                        s.all()
                    }
                } else if let Some(i) = cmd.strip_prefix("Page ") {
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
                if matches!(cmd, "Undo" | "Redo" | "New sheet" | "Delete sheet")
                    || cmd.starts_with("Sheet ")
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
                    "Merge" | "Unmerge" => v.toggle_merge(i, r),
                    "Clear validation" => v.clear_validation(i, r).map_err(anyhow::Error::msg)?,
                    "Duplicate values" | "Unique values" | "Above average" | "Below average"
                    | "Color scale" | "Data bars" => apply_condition(v, cmd, "", "")?,
                    _ if cmd.starts_with("Delete rule ") => v
                        .delete_conditional(i, &cmd[12..])
                        .map_err(anyhow::Error::msg)?,
                    _ if cmd.starts_with("Choose value ") => {
                        let index = cmd[13..].parse::<usize>()?;
                        let choices = info
                            .validation
                            .and_then(|rule| rule.list)
                            .unwrap_or_default();
                        if let Some(value) = choices.get(index) {
                            v.set_input(i, cell(v), value)
                        }
                    }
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
                            "AlignVerticalJustifyStart" => patch.valign = Some("top".into()),
                            "AlignVerticalJustifyCenter" => patch.valign = Some("center".into()),
                            "AlignVerticalJustifyEnd" => patch.valign = Some("bottom".into()),
                            "All borders" => patch.borders = Some("all".into()),
                            "Outside borders" => patch.borders = Some("outside".into()),
                            "Bottom border" => patch.borders = Some("bottom".into()),
                            "No borders" => patch.borders = Some("none".into()),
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
                    "From right" | "From left" | "From bottom" | "From top" | "On click" => {
                        let mut t = office_slides::transition(&v.slides()[i]).unwrap_or(
                            office_slides::Transition {
                                kind: String::new(),
                                direction: None,
                                duration_ms: None,
                                on_click: true,
                                after_ms: None,
                            },
                        );
                        if cmd == "On click" {
                            t.on_click = !t.on_click
                        } else {
                            t.direction = Some(
                                match cmd {
                                    "From left" => "r",
                                    "From bottom" => "u",
                                    "From top" => "d",
                                    _ => "l",
                                }
                                .into(),
                            );
                        }
                        v.set_transition(
                            &[i],
                            (!t.kind.is_empty() || !t.on_click || t.after_ms.is_some())
                                .then_some(t),
                        );
                    }
                    "None" | "Fade" | "Push" | "Wipe" | "Split" | "Cover" | "Uncover"
                    | "Cut transition" | "Dissolve" | "Zoom" | "Blinds" | "Checker" | "Circle"
                    | "Comb" | "Diamond transition" | "Plus transition" | "Random" | "Wedge"
                    | "Wheel" => {
                        let mut transition = office_slides::transition(&v.slides()[i]).unwrap_or(
                            office_slides::Transition {
                                kind: String::new(),
                                direction: None,
                                duration_ms: Some(700),
                                on_click: true,
                                after_ms: None,
                            },
                        );
                        transition.kind = if cmd == "None" {
                            String::new()
                        } else {
                            cmd.trim_end_matches(" transition").to_lowercase()
                        };
                        if matches!(cmd, "Push" | "Cover" | "Wipe" | "Uncover") {
                            transition.direction.get_or_insert_with(|| "l".to_owned());
                        } else {
                            transition.direction = None
                        }
                        if !transition.kind.is_empty() {
                            transition.duration_ms.get_or_insert(700);
                        }

                        v.set_transition(
                            &[i],
                            (!transition.kind.is_empty()
                                || transition.after_ms.is_some()
                                || !transition.on_click)
                                .then_some(transition),
                        );
                    }
                    _ if cmd.starts_with("Theme ") => {
                        let name = &cmd[6..];
                        let bytes = theme_bytes(name)?;
                        anyhow::ensure!(
                            v.apply_theme_bytes(name, &bytes)?,
                            "Unable to apply theme"
                        );
                    }
                    _ if cmd.starts_with("Layout ") => v.apply_layout(&cmd[7..]),
                    "Bullets" | "Numbering" => v.toggle_bullets(if cmd == "Bullets" {
                        "bullet"
                    } else {
                        "numbered"
                    }),
                    "Open link" => {
                        let url = selected_link(v)
                            .ok_or_else(|| anyhow::anyhow!("Select an object with a link"))?;
                        anyhow::ensure!(allowed_link(&url), "Only web links can be opened");
                        cx.open_url(&url);
                    }
                    "Move up" if i == 0 => {}
                    "Move down" if i + 1 >= v.slides().len() => {}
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
                    "Rectangle" | "Ellipse" | "Rounded rectangle" | "Triangle" | "Diamond"
                    | "Arrow" | "Star" | "Heart" | "Hexagon" | "Line" => {
                        let preset = match cmd {
                            "Rectangle" => "rect",
                            "Rounded rectangle" => "roundRect",
                            "Triangle" => "triangle",
                            "Diamond" => "diamond",
                            "Arrow" => "rightArrow",
                            "Star" => "star5",
                            "Heart" => "heart",
                            "Hexagon" => "hexagon",
                            "Line" => "line",
                            _ => "ellipse",
                        };
                        v.insert_shape(preset);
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
                    "Bold" | "Italic" | "Underline" | "Strikethrough" | "AlignLeft"
                    | "AlignCenter" | "AlignRight" => {
                        let selected = v
                            .elements(host, i)
                            .into_iter()
                            .find(|e| e.id.parse::<u32>().ok().is_some_and(|id| ids.contains(&id)));
                        let style = selected.as_ref().and_then(|e| {
                            e.text_style
                                .as_ref()
                                .or_else(|| e.table.as_ref()?.text_style.as_ref())
                        });
                        let patch = office_slides::view::TextPatch {
                            bold: (cmd == "Bold").then_some(!style.is_some_and(|s| s.bold)),
                            italic: (cmd == "Italic").then_some(!style.is_some_and(|s| s.italic)),
                            underline: (cmd == "Underline")
                                .then_some(!style.is_some_and(|s| s.underline)),
                            strikethrough: (cmd == "Strikethrough")
                                .then_some(!style.is_some_and(|s| s.strikethrough)),
                            align: cmd.strip_prefix("Align").map(str::to_lowercase),
                            ..Default::default()
                        };
                        if selected.is_some_and(|e| e.table.is_some()) {
                            v.table_text_style(&patch)
                        } else {
                            v.text_style(&patch)
                        }
                    }
                    "Flip horizontal" => v.flip(host, true),
                    "Flip vertical" => v.flip(host, false),
                    "Front" => v.restack("front"),
                    "Forward" => v.restack("forward"),
                    "Backward" => v.restack("backward"),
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
            notes: Default::default(),
            model,
            name: String::new(),
            path: None,
            original: None,
            zoom: 1.,
            fit: true,
            pages: None,
            styles: vec![],
            origin: Default::default(),
            offset: (0., 0.),
            drag: None,
            sheet_drag: None,
            draft: Default::default(),
            sharing: None,
            remote: None,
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
    fn sheet_drag_translates_formulas_once_and_undo_restores_the_column() -> Result<()> {
        use crate::paint::{SheetDrag, fill_target};
        let mut n = native(Model::Sheet(Box::new(SheetsView::blank(
            office_core::Kind::Sheets,
        ))));
        n.apply("Edit cell", "=B1+1", "")?;
        let Model::Sheet(v) = &mut n.model else {
            unreachable!()
        };
        let source = v.selection().range();
        let target = fill_target(source, (3, 1));
        assert_eq!(target.end, CellRef::new(3, 0));
        n.sheet_drag = Some(SheetDrag::Fill { source, target });
        assert!(n.finish_sheet_drag());
        assert!(!n.finish_sheet_drag());
        let Model::Sheet(v) = &mut n.model else {
            unreachable!()
        };
        assert_eq!(v.cell_info(0, target.end).input, "=B4+1");
        assert!(v.undo());
        assert!(v.cell_info(0, target.end).input.is_empty());
        let old = v.grid(0).width(0);
        n.sheet_drag = Some(SheetDrag::Column {
            index: 0,
            edge: old + 50.,
        });
        n.finish_sheet_drag();
        let Model::Sheet(v) = &mut n.model else {
            unreachable!()
        };
        assert!(v.grid(0).width(0) > old);
        assert!(v.undo());
        assert_eq!(v.grid(0).width(0), old);
        Ok(())
    }

    #[test]
    fn worksheet_rules_survive_save_and_reject_invalid_edits() -> Result<()> {
        let mut n = native(Model::Sheet(Box::new(SheetsView::blank(
            office_core::Kind::Sheets,
        ))));
        n.apply("Whole numbers", "1", "10")?;
        assert!(n.apply("Edit cell", "11", "").is_err());
        n.apply("Edit cell", "7", "")?;
        n.apply("Greater than", "4", "")?;
        n.apply("Fill color (#RRGGBB)", "#884411", "")?;
        n.apply("Rows", "500", "")?;
        n.apply("Columns", "90", "")?;
        let Model::Sheet(v) = &mut n.model else {
            unreachable!()
        };
        let bytes = v.save()?;
        let mut book = SheetsView::open_with_now_arc(bytes.into(), "rules.xlsx", None)?;
        assert_eq!(book.grid(0).rows, 500);
        assert_eq!(book.grid(0).cols, 90);
        assert_eq!(book.conditional_rules(0)[0].spec.value1, "4");
        assert!(book.refusal(0, CellRef::new(0, 0), "0").is_some());
        assert_eq!(book.cell_info(0, CellRef::new(0, 0)).display, "7");
        Ok(())
    }
    #[test]
    fn every_bundled_theme_opens_without_the_source_directory() -> Result<()> {
        for name in SlidesView::theme_names() {
            let mut v = SlidesView::blank();
            let data = super::theme_bytes(name)?;
            if name != "Default" {
                use office_core::opc::Package;
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../crates/office-slides/assets/themes")
                    .join(format!("{name}.pptx"));
                let source = Package::read(&std::fs::read(path)?)?;
                let decoded = Package::read(&data)?;
                assert_eq!(source.part_names().count(), decoded.part_names().count());
                for part in source.part_names() {
                    assert!(source.part(part)? == decoded.part(part)?, "{name}: {part}");
                }
            }
            v.apply_theme_bytes(name, &data)?;
            let mut reopened = SlidesView::open(&v.save()?)?;
            assert!(reopened.size().0 > 0.);
            assert!(
                !reopened
                    .paint(&mut office_engine::measure::FixedMeasurer::default(), 0)
                    .width
                    .is_nan()
            );
        }
        Ok(())
    }
    #[test]
    fn video_poster_and_link_round_trip() -> Result<()> {
        let mut n = native(Model::Slides(Box::new(SlidesView::blank())));
        assert!(n.apply("Video", "file:///tmp/secret", "").is_err());
        n.apply("Video", "https://vimeo.com/1234", "")?;
        n.apply("Advance after (s)", "2.5", "")?;
        let Model::Slides(v) = &mut n.model else {
            unreachable!()
        };
        let deck = SlidesView::open(&v.save()?)?;
        let link = deck.slides()[0]
            .frames
            .iter()
            .find_map(|f| f.link.as_ref()?.url.as_deref());
        assert_eq!(link, Some("https://vimeo.com/1234"));
        assert_eq!(
            office_slides::transition(&deck.slides()[0]).and_then(|t| t.after_ms),
            Some(2500)
        );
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
