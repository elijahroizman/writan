// Search the live workspace. Like the browser palette, a leading > limits
// results to commands. Do not walk a user's disk on each keystroke.
use super::*;
use gpui_component::input::InputEvent;
use std::path::Path;

pub struct Palette {
    query: Entity<InputState>,
    rows: Vec<Entry>,
    active: usize,
    scroll: ScrollHandle,
    _subscription: Subscription,
    walk: Option<Task<()>>,
    files: Vec<PathBuf>,
}

#[derive(Clone, PartialEq)]
enum Pick {
    Command(&'static str),
    Tab(usize),
    Open(PathBuf),
}

struct Entry {
    group: &'static str,
    label: String,
    detail: String,
    icon: &'static str,
    pick: Pick,
    score: i32,
}

fn score(q: &str, label: &str) -> Option<i32> {
    if q.is_empty() {
        return Some(0);
    }
    let boundary = |c: char| c.is_whitespace() || "-_./:(".contains(c);
    let lower = label.to_lowercase();
    let len = lower.chars().count() as i32;
    if let Some(i) = lower.find(q) {
        let at_start = lower[..i].chars().next_back().is_none_or(boundary);
        return Some(
            10000 + 2000 * i32::from(at_start) - 10 * lower[..i].chars().count() as i32 - len,
        );
    }
    // Avoid building scoring rows for files that cannot possibly match.
    let mut remaining = lower.chars();
    if !q
        .chars()
        .filter(|c| *c != ' ')
        .all(|needle| remaining.any(|c| c == needle))
    {
        return None;
    }
    // Match contiguous runs or initials. Work from right to left to avoid
    // recursive backtracking on long paths or pasted queries.
    let chars: Vec<char> = lower.chars().collect();
    let query: Vec<_> = q.chars().filter(|c| *c != ' ').collect();
    if query.len() > chars.len() {
        return None;
    }
    let mut best = vec![Some(0); chars.len() + 1];
    for needle in query.into_iter().rev() {
        let mut next = vec![None; chars.len() + 1];
        let mut at_boundary = None;
        let mut in_word = None;
        for i in (0..chars.len()).rev() {
            let start = i == 0 || boundary(chars[i - 1]);
            if boundary(chars[i]) {
                in_word = None
            }
            if chars[i] == needle
                && let Some(rest) = best[i + 1]
            {
                if start {
                    at_boundary = Some((i, rest + 100));
                }
                in_word = Some((i, rest + 100 * i32::from(start)));
            }
            // Prefer the earliest placement that can finish the match.
            let candidate = if i == 0 {
                at_boundary
            } else {
                in_word.or(at_boundary)
            };
            next[i] = candidate.map(|(pos, rest)| {
                rest + 150 * i32::from(i != 0 && pos == i) - 10 * (pos - i).min(10) as i32
            });
        }
        best = next;
    }
    best[0].map(|s| s - len)
}

fn path_detail(path: &Path) -> String {
    path.parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl Workspace {
    fn results(&self, query: &str) -> Vec<Entry> {
        let commands = query.starts_with('>');
        let q = query.trim_start_matches('>').trim().to_lowercase();
        let mut rows = Vec::new();
        let mut add = |group, label: String, detail: String, icon, pick| {
            if commands && group != "Commands" {
                return;
            }
            if let Some(rank) = score(&q, &label)
                .map(|s| s + if group == "Tabs" { 300 } else { 0 })
                .or_else(|| score(&q, &detail).filter(|s| *s > 0).map(|s| s - 5000))
            {
                rows.push(Entry {
                    group,
                    label,
                    detail,
                    icon,
                    pick,
                    score: rank,
                });
            }
        };
        let current = self.tabs.get(self.active);
        if current.is_some() {
            add(
                "Tabs",
                "Home".into(),
                String::new(),
                "Home",
                Pick::Tab(self.tabs.len()),
            );
        }
        for (i, tab) in self
            .tabs
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != self.active)
        {
            add(
                "Tabs",
                tab.name().into(),
                tab.path()
                    .map(|p| path_detail(p))
                    .unwrap_or_else(|| "Not saved".into()),
                tab.icon(),
                Pick::Tab(i),
            );
        }
        let unopened = |p: &PathBuf| !self.tabs.iter().any(|t| t.path() == Some(p));
        let mut file = |group, path: &PathBuf| {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            // Each kind's own icon, as main's KindIcon.
            let kind_icon = crate::ui::settings::kind_of(&name)
                .map_or("FileText", crate::ui::settings::kind_icon);
            add(
                group,
                name,
                path_detail(path),
                kind_icon,
                Pick::Open(path.clone()),
            );
        };
        if !commands {
            for path in self
                .prefs
                .recent
                .iter()
                .filter(|p| unopened(p))
                .take(if q.is_empty() { 5 } else { usize::MAX })
            {
                file("Recent", path)
            }
            if !q.is_empty()
                && let Some(folder) = &self.folder
            {
                if let Some(palette) = &self.palette {
                    for path in &palette.files {
                        if unopened(path) && !self.prefs.recent.contains(path) {
                            file("Folder", path)
                        }
                    }
                }
                for (path, dir) in &folder.entries {
                    if !dir && unopened(path) && !self.prefs.recent.contains(path) {
                        file("Folder", path)
                    }
                }
            }
        }
        let latex = self.prefs.latex_on();
        let ask = self.can_ask();
        let mut cmd = |label: &str, command, icon, detail: &str| {
            add(
                "Commands",
                label.into(),
                shortcuts::hint(&self.prefs.shortcuts, command).unwrap_or_else(|| detail.into()),
                icon,
                Pick::Command(command),
            )
        };
        let modifier = if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl+"
        };
        cmd("Open file…", "Open", "FolderOpen", &format!("{modifier}O"));
        cmd("Open folder…", "Open folder", "FolderOpen", "");
        cmd("Join shared file…", "Join shared file…", "Link", "");
        cmd("New file…", "New", "Plus", "");
        cmd("New document", "Document", "FileText", "Word");
        cmd("New workbook", "Workbook", "FileSpreadsheet", "Excel");
        cmd(
            "New presentation",
            "Presentation",
            "Presentation",
            "PowerPoint",
        );
        cmd("New Markdown file", "Markdown", "FileCode", "");
        cmd("New plain text file", "Plain text", "NotepadText", "");
        if latex {
            cmd("New LaTeX document", "LaTeX", "Sigma", "");
        }
        if ask {
            cmd(
                "Ask an agent…",
                "Ask an Agent…",
                "Users",
                &format!("{modifier}J"),
            );
        }
        if let Some(tab) = current {
            cmd("Save", "Save", "Save", &format!("{modifier}S"));
            cmd("Save as…", "Save As", "Save", &format!("{modifier}Shift+S"));
            cmd("Close tab", "Close", "X", &format!("{modifier}W"));
            cmd("Duplicate tab", "Duplicate tab", "Copy", "");
            cmd("Convert file…", "Convert File…", "FileOutput", "");
            cmd(
                "Bundle open files to PDF…",
                "Bundle open files to PDF",
                "FileText",
                "",
            );
            cmd(
                "This document looks wrong…",
                "This document looks wrong…",
                "TriangleAlert",
                "",
            );
            if tab.path().is_some() {
                cmd("Reveal in folder", "Reveal", "FolderOpen", "");
                cmd("Reload file", "Reload", "FileText", "");
                cmd("Version history…", "Version history", "History", "");
            }
            cmd("Toggle outline", "Outline", "PanelLeft", "");
            cmd("Toggle inspector", "Inspector", "PanelRight", "");
            if tab.word().is_some() {
                cmd("Find", "Find", "Search", &format!("{modifier}F"));
                cmd("Replace", "Replace", "Search", &format!("{modifier}H"));
                cmd("Check spelling", "Check spelling", "Search", "");
                cmd("Check layout", "Check layout", "Search", "");
                // Main's Word commands.
                cmd("Link", "Link", "Link", &format!("{modifier}Shift+K"));
                let add_comment =
                    super::shortcuts::hint(&self.prefs.shortcuts, "Comment").unwrap_or_default();
                cmd("Add comment", "Comment", "MessageSquarePlus", &add_comment);
                cmd("Header", "Header", "PanelTop", "");
                cmd("Footer", "Footer", "PanelBottom", "");
                cmd("Track changes", "Track", "FileText", "");
                cmd("Show markup", "Show markup", "FileText", "");
                cmd("Print…", "Print", "FileOutput", &format!("{modifier}P"));
                // As main, only a file on disk has versions.
                if tab.path().is_some() {
                    cmd("Version history", "Version history", "History", "");
                }
                cmd("Export PDF", "Export PDF", "FileText", "");
                cmd("Export text", "Export text", "FileText", "");
                cmd("Copy as Markdown", "Copy as Markdown", "Copy", "");
            }
            if matches!(tab,File::Other(n) if matches!(n.model,Model::Slides(_))) {
                cmd("Play from start", "Play from start", "Play", "F5");
                cmd(
                    "Play from this slide",
                    "Play from this slide",
                    "Play",
                    "Shift+F5",
                );
            }
        }
        if !self.closed.is_empty() {
            cmd("Reopen closed tab", "Reopen", "FileText", "");
        }
        if self.folder.is_some() {
            cmd("Close folder", "Close folder", "FolderOpen", "");
        }
        if !self.prefs.recent.is_empty() {
            cmd("Clear recent files", "Clear recent", "X", "");
        }
        cmd("Settings", "Settings", "Settings", "");
        cmd(
            "Dark pages in dark mode",
            "Page colors",
            "Contrast",
            if self.prefs.real_pages { "Off" } else { "On" },
        );
        cmd("Keyboard shortcuts", "Keyboard shortcuts", "Settings", "");
        cmd("Computers", "Computers", "Link", "");
        cmd("Check for updates", "Check for updates", "Search", "");
        if !q.is_empty() {
            rows.sort_by_key(|r| std::cmp::Reverse(r.score));
            rows.truncate(80);
        }
        rows
    }

    fn search_folder(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(folder), Some(palette)) = (&self.folder, &mut self.palette) else {
            return;
        };
        if palette.walk.is_some() {
            return;
        }
        let root = folder.path.clone();
        // The same 5,000-file and depth limits as the browser palette.
        // The task and the resulting path list belong to this opening only.
        palette.walk = Some(cx.spawn_in(w, async move |weak, cx| {
            let extensions = crate::folders::EXTENSIONS
                .iter()
                .map(|s| s.to_string())
                .collect();
            let result = writan_services::remote::client::run(writan_services::files::walk_dir(
                root.to_string_lossy().into_owned(),
                extensions,
                5000,
            ))
            .await;
            let Ok(paths) = result else { return };
            let _ = weak.update_in(cx, |this, w, cx| {
                if !this
                    .folder
                    .as_ref()
                    .is_some_and(|folder| folder.path == root)
                {
                    return;
                }
                let Some(palette) = &mut this.palette else {
                    return;
                };
                palette.files = paths
                    .into_iter()
                    .map(PathBuf::from)
                    .filter(|p| p.parent() != Some(root.as_path()))
                    .collect();
                let query = palette.query.read(cx).value();
                if query.trim().is_empty() || query.starts_with('>') {
                    return;
                }
                let rows = this.results(&query);
                if let Some(palette) = &mut this.palette {
                    let selected = palette
                        .rows
                        .get(palette.active)
                        .filter(|_| palette.active > 0);
                    palette.active = selected
                        .and_then(|old| rows.iter().position(|r| r.pick == old.pick))
                        .unwrap_or(0);
                    palette.rows = rows;
                    palette.scroll.scroll_to_item(palette.active);
                    this.redraw(w, cx);
                }
            });
        }));
    }
    pub fn open_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.menu.clear();
        let query =
            cx.new(|cx| InputState::new(w, cx).placeholder("Search commands, files and settings"));
        let subscription = cx.subscribe_in(&query, w, |this, input, event: &InputEvent, w, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let text = input.read(cx).value();
            if !text.trim().is_empty() && !text.starts_with('>') {
                this.search_folder(w, cx);
            }
            let rows = this.results(&text);
            if let Some(palette) = &mut this.palette {
                palette.rows = rows;
                palette.active = 0;
                palette.scroll.scroll_to_item(0);
                this.redraw(w, cx);
            }
        });
        query.focus_handle(cx).focus(w, cx);
        self.palette = Some(Palette {
            query,
            rows: self.results(""),
            active: 0,
            scroll: ScrollHandle::new(),
            _subscription: subscription,
            walk: None,
            files: vec![],
        });
        self.redraw(w, cx)
    }

    fn pick(&mut self, index: Option<usize>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(palette) = self.palette.take() else {
            return;
        };
        self.focus_editor(w, cx);
        match index
            .and_then(|i| palette.rows.get(i))
            .map(|r| r.pick.clone())
        {
            Some(Pick::Command(cmd)) => self.action(cmd, w, cx),
            Some(Pick::Tab(i)) => self.activate(i.min(self.tabs.len()), w, cx),
            Some(Pick::Open(path)) => self.open(vec![path], w, cx),
            None => self.redraw(w, cx),
        }
    }

    pub fn palette_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = &e.keystroke;
        let primary = key.modifiers.platform || key.modifiers.control;
        if self.dialog.is_some()
            || self.presentation.is_some()
            || self.busy
            || crate::prompt::open(cx)
            || self.setup.is_some()
        {
            return;
        }
        // The New file picker keeps its keys, and nothing behind it runs.
        if self.new_file.is_some() {
            if self.new_file_key(key, w, cx) {
                cx.stop_propagation();
                w.prevent_default();
            }
            return;
        }
        // The equation editor and a Word comment keep their keys.
        if self.word_field_key(key, w, cx) {
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if self.word_field_open(w, cx) {
            return;
        }
        if self.palette.is_none() {
            if self.shortcut_key(key, w, cx) {
                cx.stop_propagation();
                w.prevent_default();
            }
            return;
        }
        let Some(p) = &mut self.palette else { return };
        if p.query.read(cx).is_composing() {
            return;
        }
        let delta: isize = match key.key.as_str() {
            "escape" => 0,
            "k" if primary => 0,
            "enter" if p.rows.is_empty() => return,
            "enter" => 0,
            "up" => -1,
            "down" => 1,
            "pageup" => -8,
            "pagedown" => 8,
            "n" if key.modifiers.control => 1,
            "p" if key.modifiers.control => -1,
            _ => return,
        };
        cx.stop_propagation();
        w.prevent_default();
        if delta == 0 {
            let index = (key.key == "enter").then_some(p.active);
            self.pick(index, w, cx);
            return;
        }
        p.active = p
            .active
            .saturating_add_signed(delta)
            .min(p.rows.len().saturating_sub(1));
        p.scroll.scroll_to_item(p.active);
        self.redraw(w, cx)
    }
}
impl Workspace {
    pub fn palette_layer(&self, p: &Palette, w: &Window, cx: &Context<Self>) -> Div {
        let query = p.query.read(cx).value();
        let grouped = query.trim_start_matches('>').trim().is_empty();
        let mut list = col()
            .id("palette-list")
            .flex_shrink(1.)
            .min_h_0()
            .p(px(6.))
            .overflow_y_scroll()
            .track_scroll(&p.scroll);
        let mut last = "";
        for (i, entry) in p.rows.iter().enumerate() {
            let mut line = col();
            if grouped && last != entry.group {
                line = line.child(
                    row()
                        .h(px(28.))
                        .px(px(10.))
                        .text_size(px(12.))
                        .text_color(tc().fg_faint)
                        .child(entry.group),
                );
                last = entry.group;
            }
            let result = row()
                .id(("palette", i))
                .min_h(px(32.))
                .px(px(10.))
                .gap(px(10.))
                .rounded(px(6.))
                .cursor_pointer()
                .when(i == p.active, |e| e.bg(tc().accent_soft))
                .hover(|s| s.bg(tc().hover))
                .child(icon(entry.icon).size(px(14.)))
                .child(div().truncate().child(entry.label.clone()))
                .child(spacer())
                .child(
                    div()
                        .max_w(relative(0.52))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(tc().fg_faint)
                        .child(entry.detail.clone()),
                )
                .on_click(cx.listener(move |this, _, w, cx| this.pick(Some(i), w, cx)));
            list = list.child(line.child(result));
        }
        if p.rows.is_empty() {
            list = list.child(
                row()
                    .justify_center()
                    .h(px(72.))
                    .text_color(tc().fg_faint)
                    .child(format!(
                        "Nothing matches “{}”.",
                        query.trim_start_matches('>').trim()
                    )),
            )
        }
        let height = f32::from(w.viewport_size().height);
        let panel = col()
            .w_full()
            .max_w(px(620.))
            .max_h(px((height * 0.72).min(520.)))
            .rounded(px(12.))
            .bg(tc().raised)
            .shadow_lg()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                row()
                    .h(px(50.))
                    .pl(px(16.))
                    .pr(px(14.))
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(tc().line)
                    .child(icon("Search").size(px(16.)).text_color(tc().fg_faint))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(14.))
                            .child(Input::new(&p.query).appearance(false)),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(tc().fg_faint)
                            .child("Esc"),
                    ),
            )
            .child(list);
        col()
            .absolute()
            .inset_0()
            .occlude()
            .bg(tc().scrim)
            .pt(px(height * 0.14))
            .px(px(16.))
            .items_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, w, cx| this.pick(None, w, cx)),
            )
            .child(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::score;
    #[test]
    fn word_starts_and_runs_rank_above_scattered_letters() {
        assert!(score("open", "Open file") > score("open", "Reopen"));
        assert!(score("nf", "New file").is_some());
        assert!(score("op", "Open") > score("op", "Outline panel"));
        assert!(score("doc", "Document") > score("doc", "Another Document"));
        assert!(score("xr", "Export text").is_none());
        assert!(score("日本", "日本語.docx").is_some());
        assert!(score("ns", "New sheet").is_some());
        assert!(score("ns", "New spreadsheet").is_some());
        assert!(score("ne", "Nøde example").is_some());
    }
}
