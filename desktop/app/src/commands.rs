use super::*;
use anyhow::{Result, bail, ensure};
use office_core::units::Emu;
use office_word::{StoryKind, view::WordView};

impl Workspace {
    pub fn command(&mut self, cmd: &str, w: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            "Image" | "Insert PDF" => return self.choose_attachment(cmd == "Insert PDF", w, cx),
            "Home" => return self.activate(self.tabs.len(), w, cx),
            "Browse" => return self.choose(w, cx),
            "Minimize" => return w.minimize_window(),
            "Maximize" => return w.zoom_window(),
            "Full screen" => return w.toggle_fullscreen(),
            "Quit" => {
                if let Some(i) = self.tabs.iter().position(|t| t.dirty(cx)) {
                    // Each tab with changes asks in turn; Cancel stops quitting.
                    self.quitting = true;
                    self.activate(i, w, cx);
                    self.action("Close", w, cx);
                } else if self.clear_clean_snapshots(cx) {
                    // A downloaded update installs on the way out, as on main.
                    self.flush_analytics(true, cx);
                    let restart = std::mem::take(&mut self.install_after_quit);
                    self.install_update(restart, w, cx);
                    w.remove_window()
                }
                return;
            }
            // Ctrl+N and File › New…, as main's: the New file picker.
            "New" => return self.open_new_file(w, cx),
            "Cancel" => {
                self.dialog = None;
                return;
            }
            "Apply" => return self.apply_dialog(w, cx),
            "File" | "New menu" | "View" | "Help" | "Style" | "Font" | "Highlight" | "Spacing"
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
            // Main's "Dark pages in dark mode": from Settings, which stays
            // open, or from the footer and the palette.
            "Toggle dark pages" | "Page colors" => {
                self.prefs.real_pages = !self.prefs.real_pages;
                self.save_preferences();
                self.sync_pdf_pages();
                return;
            }
            _ => {}
        }
        if let Some((menu, name)) = cmd.split_once(':')
            && matches!(
                menu,
                "File"
                    | "New menu"
                    | "View"
                    | "Help"
                    | "Share"
                    | "Hosting"
                    | "Guest"
                    | "Connecting"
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
        // A new comment shows in the inspector, so open it as main does.
        if cmd == "Comment"
            && self
                .tabs
                .get(self.active)
                .and_then(File::word)
                .is_some_and(|t| t.doc.state().has_selection)
            && !self.visible(w.viewport_size().width)[1]
        {
            self.prefs.panels[1] = true;
            self.save_preferences();
        }
        let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        t.stamp();
        let v = &mut t.doc;
        match cmd {
            "Close paragraph history" => self.close_paragraph_history(w, cx),
            "Select All" | "Copy" | "Cut" | "Paste" => {
                t.clipboard(cmd, cx);
                t.reveal(w);
            }
            "Find" | "Replace" => self.open_find(cmd == "Replace", w, cx),
            "Link" => self.open_link(w, cx),
            "Equation" => self.open_equation(false, w, cx),
            "Comment" => self.begin_comment(w, cx),
            "Size" | "Custom color" | "T" | "B" | "L" | "R" | "Font:Custom font"
            | "Table:Custom table" | "Image width" | "Image height" | "Your name" => {
                let s = v.state();
                let margins = v.page_setup_state().margins_twips;
                let value = match cmd {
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
                    "Your name" => crate::word_author::author(),
                    _ => String::new(),
                };
                let input = cx.new(|cx| InputState::new(w, cx).default_value(value));
                let second = (cmd == "Table:Custom table")
                    .then(|| cx.new(|cx| InputState::new(w, cx).default_value("3")));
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
        if self.apply_pdf_password(w, cx) {
            return;
        }
        if self.apply_computer_dialog(w, cx) {
            return;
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
        t.stamp();
        match apply(&mut t.doc, name, &value, &other) {
            Ok(()) => {
                self.dialog = None;
                self.focus.focus(w, cx);
            }
            Err(e) => self.status = e.to_string(),
        }
        cx.notify()
    }
    fn choose_attachment(&mut self, pdf: bool, w: &mut Window, cx: &mut Context<Self>) {
        // Word takes several pictures at once, as on main.
        let word = matches!(self.tabs.get(self.active), Some(File::Word(_)));
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: word,
            prompt: None,
        });
        self.busy = true;
        cx.spawn_in(w, async move |this, cx| {
            let result = pick.await;
            let _ = this.update(cx, |a, cx| {
                a.busy = false;
                if let Ok(Ok(Some(paths))) = result
                    && let Some(tab) = a.tabs.get_mut(a.active)
                {
                    let take = if word { paths.len() } else { 1 };
                    for path in paths.iter().take(take) {
                        if let Err(e) = attach(tab, path, pdf) {
                            a.status = e.to_string();
                            break;
                        }
                    }
                }
                cx.notify()
            });
        })
        .detach()
    }
}
fn attach(tab: &mut File, path: &std::path::Path, pdf: bool) -> Result<()> {
    if pdf {
        if let Some(Native {
            model: Model::Picture(p),
            ..
        }) = tab.native()
        {
            return p.insert_pdf(std::fs::read(path)?.into());
        }
        anyhow::bail!("Open a PDF to insert pages")
    }
    let bytes = std::fs::read(path)?;
    if let Some(Native {
        model: Model::Picture(p),
        ..
    }) = tab.native()
        && p.pdf()
    {
        return crate::pdf_view::place_image(p, &bytes);
    }
    if let File::Word(t) = tab {
        return t.insert_picture(bytes);
    }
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
    if let File::Other(n) = tab
        && let Model::Slides(v) = &mut n.model
    {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        v.insert_image(bytes, mime, w.into(), h.into(), &name);
        return Ok(());
    }
    bail!("Select a document or slide")
}
fn edit(v: &mut WordView, cmd: &str) -> Result<()> {
    if let Some(id) = cmd.strip_prefix("Delete comment ") {
        return crate::word_comments::remove(v, id);
    }
    if let Some(n) = cmd
        .strip_prefix("Table:")
        .and_then(|s| s.split_whitespace().next()?.parse::<u32>().ok())
    {
        return crate::word_commands::WordCommand::InsertTable { rows: n, cols: n }
            .run(v)
            .map(drop);
    }
    if let Some(c) = crate::word_commands::WordCommand::parse(cmd, v) {
        c.run(v)?;
    }
    Ok(())
}
pub fn history(v: &mut WordView, undo: bool) {
    crate::word_comments::history(v, undo)
}
fn apply(v: &mut WordView, name: &str, value: &str, other: &str) -> Result<()> {
    let number = |lo: f64, hi: f64| -> Result<f64> {
        let n = value.parse()?;
        ensure!((lo..=hi).contains(&n), "Enter a number from {lo} to {hi}");
        Ok(n)
    };
    match name {
        "Comment" => {
            let name = crate::word_author::author();
            let name = if name.is_empty() { "Author" } else { &name };
            crate::word_comments::add(v, name, &crate::word_author::now(), value)?;
        }
        _ if name.starts_with("Reply ") => {
            let author = crate::word_author::author();
            let author = if author.is_empty() { "Author" } else { &author };
            crate::word_comments::reply(v, &name[6..], author, &crate::word_author::now(), value)?;
        }
        "Link" => {
            // As on main, Apply needs an address; Remove is on the preview.
            ensure!(!value.trim().is_empty(), "Paste or type a link");
            v.set_link(&crate::word_link::normalize(value))
        }
        "Your name" => {
            crate::word_author::set_author(value)?;
            v.set_author(value)
        }
        "Custom color" => {
            let hex = value.trim_start_matches('#');
            ensure!(
                hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()),
                "Use a six digit hex color"
            );
            v.set_color(hex)
        }
        // Main's font size field takes 1 to 400 points.
        "Size" => v.set_size((number(1., 400.)? * 2.).round() as u32),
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
                // Main's picture fields take 0.1 to 50 inches.
                let emu = number(0.1, 50.)? * 914400.;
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
        crate::find::Matches::default().run(&mut v, "second", "", crate::find::Step::Search);
        assert_eq!(v.copy().0, "second");
        edit(&mut v, "Bold")?;
        apply(&mut v, "Size", "17", "")?;
        assert!(v.state().bold);
        assert_eq!(v.state().size, Some(34));
        crate::find::Matches::default().run(&mut v, "first", "changed", crate::find::Step::All);
        assert_eq!(blocks_text(v.body()), "changed second changed");
        edit(&mut v, "Undo")?;
        assert_eq!(blocks_text(v.body()), "first second first");
        Ok(())
    }
    #[test]
    fn sizes_and_links_take_what_main_takes() -> Result<()> {
        let mut v = WordView::blank();
        v.insert_text("word");
        v.select_all();
        assert!(apply(&mut v, "Size", "401", "").is_err());
        apply(&mut v, "Size", "400", "")?;
        assert_eq!(v.state().size, Some(800));
        assert!(apply(&mut v, "Link", "  ", "").is_err());
        apply(&mut v, "Link", "#intro", "")?;
        v.select_all();
        assert_eq!(v.link().as_deref(), Some("#intro"));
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
        crate::find::Matches::default().run(&mut v, "日本", "", crate::find::Step::Search);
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
        crate::word_commands::equation(
            &mut v,
            &crate::word_commands::Spec {
                latex: "x^2".into(),
                display: false,
                font_size_pt: 12.,
                color: "#000000".into(),
            },
            false,
        )?;
        let v = WordView::open(&v.save()?)?;
        assert!(v.has_math());
        Ok(())
    }
}
