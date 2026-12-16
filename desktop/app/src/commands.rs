use super::*;
use anyhow::{Result, bail, ensure};
use office_core::units::Emu;
use office_engine::pos::{Pos, Selection};
use office_word::{
    ListKind, StoryKind,
    view::{BorderScope, TableOp, Toggle, WordView},
};

impl Workspace {
    pub fn command(&mut self, cmd: &str, w: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            "Image" => return self.choose_image(w, cx),
            "Home" => return self.activate(self.tabs.len(), w, cx),
            "Browse" => return self.choose(w, cx),
            "Minimize" => return w.minimize_window(),
            "Maximize" => return w.zoom_window(),
            "Full screen" => return w.toggle_fullscreen(),
            "Quit" => {
                if let Some(i) = self.tabs.iter().position(|t| t.dirty(cx)) {
                    self.activate(i, w, cx);
                    self.action("Close", w, cx);
                } else if self.clear_clean_snapshots(cx) {
                    w.remove_window()
                }
                return;
            }
            "Cancel" => {
                self.dialog = None;
                return;
            }
            "Apply" => return self.apply_dialog(w, cx),
            "File" | "New" | "View" | "Help" | "Style" | "Font" | "Highlight" | "Spacing"
            | "Table" | "Paper" => {
                self.menu = cmd.into();
                return;
            }
            "About" => {
                self.status = "Writan · 1.1.0".into();
                return;
            }
            "PanelLeft" | "PanelRight" | "Outline" | "Inspector" => {
                let i = usize::from(matches!(cmd, "PanelRight" | "Inspector"));
                let width = w.viewport_size().width;
                self.prefs.panels[i] = !self.visible(width)[i];
                self.requested = Some((i, width));
                self.save_preferences();
                return;
            }
            "Page" => {
                self.page_open = !self.page_open;
                return;
            }
            "Path" => {
                self.file_open = !self.file_open;
                return;
            }
            "Links" => {
                self.excel_open = !self.excel_open;
                return;
            }
            _ => {}
        }
        if let Some((menu, name)) = cmd.split_once(':')
            && matches!(
                menu,
                "File" | "New" | "View" | "Help" | "Share" | "Hosting" | "Guest" | "Connecting"
            )
        {
            return self.action(name, w, cx);
        }
        if let Some(i) = cmd
            .strip_prefix("Recent ")
            .and_then(|s| s.parse::<usize>().ok())
        {
            return self.open(vec![self.prefs.recent[i].clone()], w, cx);
        }
        if matches!(self.tabs.get(self.active), Some(File::Other(_))) {
            self.native_command(cmd, w, cx);
            return;
        }
        let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        let v = &mut t.doc;
        match cmd {
            "Select All" | "Copy" | "Cut" | "Paste" => {
                t.clipboard(cmd, cx);
                t.reveal(w);
            }
            "Size" | "Custom color" | "Find" | "Replace" | "Equation" | "Comment" | "Link"
            | "T" | "B" | "L" | "R" | "Font:Custom font" | "Table:Custom table" | "Image width"
            | "Image height" => {
                if matches!(cmd, "Comment" | "Link")
                    && !v.state().has_selection
                    && v.link().is_none()
                {
                    return;
                }
                let s = v.state();
                let margins = v.page_setup_state().margins_twips;
                let value = match cmd {
                    "Link" => v.link().unwrap_or_default(),
                    "Size" => format!("{}", s.size.unwrap_or(22) as f64 / 2.),
                    "Custom color" => s.color.unwrap_or_else(|| "000000".into()),
                    "T" | "B" | "L" | "R" => format!(
                        "{}",
                        match cmd {
                            "T" => margins.top,
                            "B" => margins.bottom,
                            "L" => margins.left,
                            _ => margins.right,
                        } as f64
                            / 1440.
                    ),
                    "Image width" | "Image height" => s
                        .image
                        .map(|m| {
                            format!(
                                "{:.2}",
                                if cmd == "Image width" {
                                    m.width_emu
                                } else {
                                    m.height_emu
                                } as f64
                                    / 914400.
                            )
                        })
                        .unwrap_or_default(),
                    "Table:Custom table" => "3".into(),
                    _ => String::new(),
                };
                let input = cx.new(|cx| InputState::new(w, cx).default_value(value));
                let second = matches!(cmd, "Replace" | "Table:Custom table").then(|| {
                    cx.new(|cx| {
                        InputState::new(w, cx).default_value(if cmd == "Replace" {
                            ""
                        } else {
                            "3"
                        })
                    })
                });
                input.focus_handle(cx).focus(w, cx);
                self.dialog = Some((cmd.into(), input, second));
            }
            "Minus" | "Plus" => {
                t.fit = false;
                let steps = [
                    0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1., 1.1, 1.25, 1.5, 1.75, 2., 2.5, 3., 4.,
                ];
                t.zoom = if cmd == "Plus" {
                    steps
                        .into_iter()
                        .find(|z| *z > t.zoom + 0.001)
                        .unwrap_or(4.)
                } else {
                    steps
                        .into_iter()
                        .rev()
                        .find(|z| *z < t.zoom - 0.001)
                        .unwrap_or(0.25)
                }
            }
            "Fit" => t.fit = true,
            "Header" | "Footer" => {
                v.edit_header_footer(
                    t.page,
                    if cmd == "Header" {
                        StoryKind::Header
                    } else {
                        StoryKind::Footer
                    },
                );
            }
            "Check layout" => t.check_layout(w),
            _ if cmd.starts_with("Problem ") || cmd.starts_with("Fix ") => {
                let index = cmd
                    .split_whitespace()
                    .nth(1)
                    .and_then(|s| s.parse::<usize>().ok());
                if let Some((rev, list)) = &t.check
                    && *rev == v.revision()
                    && let Some(issue) = index.and_then(|i| list.get(i))
                {
                    if let Err(e) = issue.select(v, cmd.starts_with("Fix ")) {
                        self.status = e.into();
                    }
                    t.goto(&mut Host(w.text_system().clone()));
                }
                t.check_layout(w);
            }
            _ => {
                if let Err(e) = edit(v, cmd) {
                    self.status = e.to_string()
                } else if cmd.starts_with("Revision ") {
                    t.goto(&mut Host(w.text_system().clone()));
                }
            }
        }
    }
    pub fn apply_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.apply_computer_dialog(w, cx) {
            return;
        }
        if self.is_sharing_dialog() {
            return self.sharing_dialog(w, cx);
        }
        if matches!(self.tabs.get(self.active), Some(File::Other(_))) {
            self.native_apply(w, cx);
            return;
        }
        let Some((name, first, second)) = &self.dialog else {
            return;
        };
        let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        let value = first.read(cx).value();
        let other = second
            .as_ref()
            .map(|i| i.read(cx).value())
            .unwrap_or_default();
        match apply(&mut t.doc, name, &value, &other) {
            Ok(()) => {
                if name == "Find" {
                    t.goto(&mut Host(w.text_system().clone()))
                }
                self.dialog = None;
                self.focus.focus(w, cx);
            }
            Err(e) => self.status = e.to_string(),
        }
        cx.notify()
    }
    fn choose_image(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        self.busy = true;
        cx.spawn_in(w, async move |this, cx| {
            let result = pick.await;
            let _ = this.update(cx, |a, cx| {
                a.busy = false;
                if let Ok(Ok(Some(paths))) = result
                    && let Some(path) = paths.first()
                    && let Some(tab) = a.tabs.get_mut(a.active)
                    && let Err(e) = picture(tab, path)
                {
                    a.status = e.to_string()
                }
                cx.notify()
            });
        })
        .detach()
    }
}
fn picture(tab: &mut File, path: &std::path::Path) -> Result<()> {
    let bytes = std::fs::read(path)?;
    let (w, h) = office_word::view::image_size(&bytes)
        .ok_or_else(|| anyhow::anyhow!("Cannot read image dimensions"))?;
    let mime = if bytes.starts_with(b"\x89PNG") {
        "image/png"
    } else if bytes.starts_with(b"\xff\xd8") {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF") {
        "image/gif"
    } else {
        bail!("Choose a PNG, GIF or JPEG")
    };
    match tab {
        File::Word(t) => {
            t.doc.insert_image(bytes, mime, w.into(), h.into());
        }
        File::Other(n) => {
            if let Model::Slides(v) = &mut n.model {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                v.insert_image(bytes, mime, w.into(), h.into(), &name);
            } else {
                bail!("Select a document or slide")
            }
        }
    }
    Ok(())
}
fn edit(v: &mut WordView, cmd: &str) -> Result<()> {
    match cmd {
        "Undo" | "Redo" => history(v, cmd == "Undo"),
        "Bold" => v.toggle(Toggle::Bold),
        "Italic" => v.toggle(Toggle::Italic),
        "Underline" => v.toggle(Toggle::Underline),
        "Strikethrough" => v.toggle(Toggle::Strike),
        "Superscript" => v.toggle(Toggle::Superscript),
        "Subscript" => v.toggle(Toggle::Subscript),
        "RemoveFormatting" => v.clear_formatting(),
        "AlignLeft" => v.align("left"),
        "AlignCenter" => v.align("center"),
        "AlignRight" => v.align("right"),
        "AlignJustify" => v.align("justify"),
        "PilcrowLeft" | "PilcrowRight" => v.set_direction(cmd == "PilcrowLeft"),
        "List" => v.list(Some(ListKind::Bullets)),
        "ListOrdered" => v.list(Some(ListKind::Numbers)),
        "IndentDecrease" => v.indent(-1),
        "IndentIncrease" => v.indent(1),
        "Page break" => v.page_break(),
        "Show markup" => v.show_markup(!v.markup_shown()),
        "Accept all" | "Reject all" => {
            v.resolve_revisions(cmd == "Accept all");
        }
        "Track" => v.set_tracking(!v.tracking()),
        "Page number" => v.insert_page_field("PAGE"),
        "Done" => v.exit_header_footer(),
        "Remove" => v.remove_header_footer(),
        "Row above" | "Row below" => v.table_op(TableOp::InsertRow {
            below: cmd == "Row below",
        }),
        "Column left" | "Column right" => v.table_op(TableOp::InsertColumn {
            right: cmd == "Column right",
        }),
        "Delete row" => v.table_op(TableOp::DeleteRow),
        "Delete column" => v.table_op(TableOp::DeleteColumn),
        "Delete table" => v.table_op(TableOp::Delete),
        "All" | "Outside" | "None" => v.table_op(TableOp::Borders(match cmd {
            "All" => BorderScope::All,
            "Outside" => BorderScope::Outside,
            _ => BorderScope::None,
        })),
        "Reset size" => v.reset_image_size(),
        "Portrait" | "Landscape" => v.set_page_setup(&|s| {
            let landscape = cmd == "Landscape";
            if s.landscape != landscape {
                std::mem::swap(&mut s.page_width, &mut s.page_height);
                s.landscape = landscape
            }
        }),
        _ => {
            if let Some(id) = cmd.strip_prefix("Delete comment ") {
                comment_step(v, id, false)?;
                office_word::remove_comment(&mut v.doc, id);
                return Ok(());
            }
            if let Some((tag, value)) = cmd.split_once([' ', ':']) {
                match tag {
                    "Color" => v.set_color(value),
                    "Style" => v.set_style(value),
                    "Font" => v.set_font(value),
                    "Spacing" => v.line_spacing(value.parse()?),
                    "Highlight" => v.set_highlight(value),
                    "Table" => {
                        let n = value.split_whitespace().next().unwrap().parse()?;
                        v.insert_table(n, n)
                    }
                    "Paper" => v.set_page_setup(&|s| {
                        let (mut a, mut b) = match value {
                            "A4" => (11906, 16838),
                            "A3" => (16838, 23811),
                            "Legal" => (12240, 20160),
                            _ => (12240, 15840),
                        };
                        if s.landscape {
                            std::mem::swap(&mut a, &mut b)
                        }
                        s.page_width = Emu::from_twips(a);
                        s.page_height = Emu::from_twips(b)
                    }),
                    "Revision" => {
                        v.select_revision(value.parse()?);
                    }
                    "Accept" | "Reject" => {
                        ensure!(
                            v.resolve_revision(value.parse()?, tag == "Accept") > 0,
                            "Couldn’t match both ends of this change. It remains unchanged."
                        );
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(())
}
// Host-owned undo data contains only the comment and its paragraph markers.
// Preserve the exact IDs and insertion points even after another comment is deleted.
type Markers = Vec<(usize, usize, office_core::model::Inline)>;
fn comment_step(v: &mut WordView, id: &str, added: bool) -> Result<()> {
    use office_core::{
        model::{Block, Inline},
        xml::ns,
    };
    let word = office_word::word(&v.doc).ok_or_else(|| anyhow::anyhow!("No Word layer"))?;
    let c = word
        .comments
        .iter()
        .find(|c| c.id == id)
        .ok_or_else(|| anyhow::anyhow!("No such comment"))?;
    let mut markers = Markers::new();
    for (i, b) in v.body().iter().enumerate() {
        let Block::Paragraph(p) = b else { continue };
        for (j, item) in p.content.iter().enumerate() {
            let Inline::Raw { xml } = item else { continue };
            if ((xml.is(ns::W, "commentRangeStart") || xml.is(ns::W, "commentRangeEnd"))
                && xml.attr_ns(ns::W, "id") == Some(id))
                || (xml.is(ns::W, "r")
                    && xml
                        .child(ns::W, "commentReference")
                        .is_some_and(|m| m.attr_ns(ns::W, "id") == Some(id)))
            {
                markers.push((i, j, item.clone()))
            }
        }
    }
    ensure!(
        markers.len() == 3,
        "Only comments anchored in the document body can be removed here"
    );
    v.record_external(serde_json::to_string(&(added, c, markers))?);
    Ok(())
}
pub fn history(v: &mut WordView, undo: bool) {
    use office_core::model::{Block, Body};
    if !(if undo { v.undo() } else { v.redo() }) {
        return;
    }
    for step in v.take_external_steps() {
        if let Ok((added, comment, markers)) =
            serde_json::from_str::<(bool, office_word::Comment, Markers)>(&step)
        {
            if added == undo {
                office_word::remove_comment(&mut v.doc, &comment.id)
            } else if let Body::Flow { blocks } = &mut v.doc.body {
                for (i, j, item) in markers {
                    if let Some(Block::Paragraph(p)) = blocks.get_mut(i) {
                        p.content.insert(j.min(p.content.len()), item)
                    }
                }
                office_word::word_mut(&mut v.doc).comments.push(comment);
            }
        }
    }
}
fn apply(v: &mut WordView, name: &str, value: &str, other: &str) -> Result<()> {
    let number = |lo: f64, hi: f64| -> Result<f64> {
        let n = value.parse()?;
        ensure!((lo..=hi).contains(&n), "Enter a number from {lo} to {hi}");
        Ok(n)
    };
    match name {
        "Find" | "Replace" => {
            let hits = v.find(value, false, false);
            ensure!(!hits.is_empty(), "No matches");
            if name == "Replace" {
                v.replace(&hits, other)
            } else {
                let focus = &v.selection().focus;
                let (path, a, b) = hits
                    .iter()
                    .find(|(p, a, _)| (&focus.path, focus.offset) <= (p, *a))
                    .unwrap_or(&hits[0]);
                v.set_selection(Selection {
                    anchor: Pos::new(path.clone(), *a),
                    focus: Pos::new(path.clone(), *b),
                })
            }
        }
        "Comment" => {
            ensure!(!value.trim().is_empty(), "Enter a comment");
            use office_core::model::{Block, Body};
            use office_engine::text;
            let (a, b) = v.selection().ordered();
            let state = v.state();
            ensure!(
                state.header_footer.is_none()
                    && state.note.is_none()
                    && a.path.depth() == 0
                    && b.path.depth() == 0
                    && a != b,
                "Select text in the document body"
            );
            let start = a.path.block() as usize;
            let end = b.path.block() as usize;
            ensure!(
                matches!(v.body().get(end), Some(Block::Paragraph(_))),
                "Select a body paragraph"
            );
            let id = office_word::add_comment(&mut v.doc, start, "Writan GPUI", None, None, value)
                .ok_or_else(|| anyhow::anyhow!("Select a body paragraph"))?;
            // add_comment wraps an entire paragraph. Move its three newly created
            // markers onto the selected run boundaries, including across paragraphs.
            if let Body::Flow { blocks } = &mut v.doc.body {
                let Block::Paragraph(p) = &mut blocks[start] else {
                    unreachable!()
                };
                let reference = p.content.pop().unwrap();
                let close = p.content.pop().unwrap();
                let open = p.content.remove(0);
                let left = text::boundary(p, a.offset);
                let Block::Paragraph(p) = &mut blocks[end] else {
                    unreachable!()
                };
                let right = text::boundary(p, b.offset);
                p.content.splice(right..right, [close, reference]);
                let Block::Paragraph(p) = &mut blocks[start] else {
                    unreachable!()
                };
                p.content.insert(left, open);
            }
            comment_step(v, &id, true)?;
            let marker = text::OBJECT.len_utf8() as u32;
            v.set_selection(Selection {
                anchor: Pos::new(a.path, a.offset + marker),
                focus: Pos::new(b.path, b.offset + if start == end { marker } else { 0 }),
            });
        }
        "Link" => {
            if value.is_empty() {
                v.remove_link()
            } else if value.contains(':') {
                v.set_link(value)
            } else if value.contains('@') {
                v.set_link(&format!("mailto:{value}"))
            } else {
                v.set_link(&format!("https://{value}"))
            }
        }
        "Equation" => {
            let pt = v.state().size.unwrap_or(22) as f64 / 2.;
            let eq = office_math::tex_to_omml(value, false, pt, 0, office_math::OmmlTarget::Word)
                .map_err(anyhow::Error::msg)?;
            let spec =
                serde_json::json!({"latex":value,"display":false,"fontSizePt":pt,"color":"000000"});
            ensure!(
                v.insert_math(
                    &format!("{}{spec}", office_word::view::LATEX_MATH_PREFIX),
                    &eq.xml
                ),
                "Cannot insert equation"
            );
        }
        "Custom color" => {
            let hex = value.trim_start_matches('#');
            ensure!(
                hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()),
                "Use a six digit hex color"
            );
            v.set_color(hex)
        }
        "Size" => v.set_size((number(1., 1638.)? * 2.).round() as u32),
        "Font:Custom font" => v.set_font(value),
        "Table:Custom table" => {
            let (rows, cols) = (value.parse()?, other.parse()?);
            ensure!(
                (1..=100).contains(&rows) && (1..=100).contains(&cols),
                "Enter 1–100 rows and columns"
            );
            v.insert_table(rows, cols)
        }
        "Image width" | "Image height" => {
            if let Some(image) = v.state().image {
                let ratio = image.width_emu as f64 / image.height_emu.max(1) as f64;
                let emu = number(0.01, 100.)? * 914400.;
                let (w, h) = if name == "Image width" {
                    (emu, emu / ratio)
                } else {
                    (emu * ratio, emu)
                };
                v.set_image_size(w as i64, h as i64);
            }
        }
        "T" | "B" | "L" | "R" => {
            let n = Emu::from_inches(number(0., 20.)?);
            let mut s = v.page_setup();
            match name {
                "T" => s.margin_top = n,
                "B" => s.margin_bottom = n,
                "L" => s.margin_left = n,
                _ => s.margin_right = n,
            }
            ensure!(
                s.margin_top.0 + s.margin_bottom.0 < s.page_height.0
                    && s.margin_left.0 + s.margin_right.0 < s.page_width.0,
                "Margins exceed page dimensions"
            );
            v.set_page_setup(&|page| match name {
                "T" => page.margin_top = n,
                "B" => page.margin_bottom = n,
                "L" => page.margin_left = n,
                _ => page.margin_right = n,
            })
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Result, WordView, apply, edit, history};
    use office_core::model::blocks_text;

    #[test]
    fn formatting_search_and_history() -> Result<()> {
        let mut v = WordView::blank();
        v.insert_text("first second first");
        apply(&mut v, "Find", "second", "")?;
        assert_eq!(v.copy().0, "second");
        edit(&mut v, "Bold")?;
        apply(&mut v, "Size", "17", "")?;
        assert!(v.state().bold);
        assert_eq!(v.state().size, Some(34));
        apply(&mut v, "Replace", "first", "changed")?;
        assert_eq!(blocks_text(v.body()), "changed second changed");
        edit(&mut v, "Undo")?;
        assert_eq!(blocks_text(v.body()), "first second first");
        Ok(())
    }
    #[test]
    fn page_format_and_table_survive_save() -> Result<()> {
        let mut v = WordView::blank();
        edit(&mut v, "Paper:Letter")?;
        edit(&mut v, "Landscape")?;
        apply(&mut v, "L", "0.5", "")?;
        apply(&mut v, "Table:Custom table", "3", "4")?;
        let v = WordView::open(&v.save()?)?;
        let mut v = v;
        v.layout_full(&mut office_engine::measure::FixedMeasurer::default());
        let setup = v.page_setup_state();
        assert_eq!(setup.page_width_twips, 15840);
        assert_eq!(setup.margins_twips.left, 720);
        assert!(v.body().iter().any(|b|matches!(b,office_core::model::Block::Table(t) if t.rows.len()==3 && t.rows[0].cells.len()==4)));
        Ok(())
    }
    #[test]
    fn comment_selection_and_revision_actions() -> Result<()> {
        let mut v = WordView::blank();
        v.insert_text("before 日本 after");
        apply(&mut v, "Find", "日本", "")?;
        apply(&mut v, "Comment", "review this", "")?;
        assert_eq!(v.copy().0, "日本");
        let mut v = WordView::open(&v.save()?)?;
        edit(&mut v, "Delete comment 0")?;
        assert_eq!(blocks_text(v.body()), "before 日本 after");
        edit(&mut v, "Undo")?;
        assert_eq!(office_word::word(&v.doc).unwrap().comments.len(), 1);
        edit(&mut v, "Redo")?;
        edit(&mut v, "Track")?;
        v.insert_text("added");
        assert!(!v.revisions().is_empty());
        edit(&mut v, "Reject all")?;
        assert_eq!(blocks_text(v.body()), "before 日本 after");
        Ok(())
    }
    #[test]
    fn comment_history_and_equation_round_trip() -> Result<()> {
        let mut v = WordView::blank();
        v.insert_text("review this");
        v.select_all();
        apply(&mut v, "Comment", "Please check", "")?;
        history(&mut v, true);
        assert!(office_word::word(&v.doc).unwrap().comments.is_empty());
        history(&mut v, false);
        let mut v = WordView::open(&v.save()?)?;
        assert_eq!(
            office_word::word(&v.doc).unwrap().comments[0].text(),
            "Please check"
        );
        apply(&mut v, "Equation", "x^2", "")?;
        let v = WordView::open(&v.save()?)?;
        assert!(v.has_math());
        Ok(())
    }
}
