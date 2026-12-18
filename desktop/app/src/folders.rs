//! The explorer owns just the current directory listing. Navigation replaces
//! it in full and closing the folder releases the listing.
use super::*;
use crate::icons::icon;
use std::rc::Rc;

fn row() -> Div {
    div().flex().flex_row().items_center().flex_none()
}
fn col() -> Div {
    div().flex().flex_col().flex_none()
}

pub const EXTENSIONS: &[&str] = &[
    "docx", "pptx", "xlsx", "xlsm", "csv", "tsv", "md", "markdown", "txt", "tex", "pdf", "png",
    "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "ico", "svg", "emf", "wmf", "heic", "heif",
];

pub struct Folder {
    pub path: PathBuf,
    /// The folder's own entries, folders first.
    pub entries: Vec<(PathBuf, bool)>,
    pub visible: bool,
    /// Folders open in the tree, and the entries read for each.
    pub expanded: std::collections::BTreeSet<PathBuf>,
    children: std::collections::HashMap<PathBuf, Vec<(PathBuf, bool)>>,
    /// Every file, not only those Writan opens.
    pub show_all: bool,
    /// The filter box, and the files it found.
    pub filter: Option<(Entity<gpui_component::input::InputState>, Subscription)>,
    matches: Vec<PathBuf>,
    /// The filter's walk through the folder, off the UI thread. A new one drops the last.
    finding: Option<Task<()>>,
    /// The header's ⋯ menu, or one entry's menu.
    menu: Option<Option<PathBuf>>,
    /// The tree's rows, built again only when the listing, the folders open
    /// or the filter's results change, not on each frame.
    rows: Option<Rc<[Row]>>,
}

/// One line of the tree.
struct Row {
    path: PathBuf,
    label: SharedString,
    dir: bool,
    /// An open folder's entries show below it.
    open: bool,
    depth: usize,
    kind: Option<&'static str>,
}

/// The tree shows at most this many rows, as main's.
const MAX_ROWS: usize = 3000;

/// One folder's entries: folders first, then files, by name. Only files
/// Writan opens, unless `show_all`. Hidden files stay out.
fn list(dir: &std::path::Path, show_all: bool) -> std::io::Result<Vec<(PathBuf, bool)>> {
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        {
            continue;
        }
        let dir = path.is_dir();
        if dir
            || show_all
            || path.extension().is_some_and(|ext| {
                EXTENSIONS.contains(&ext.to_string_lossy().to_ascii_lowercase().as_str())
            })
        {
            entries.push((path, dir));
        }
    }
    entries.sort_by_cached_key(|(p, dir)| {
        (
            !dir,
            p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase(),
        )
    });
    Ok(entries)
}

/// Whether `q`'s letters appear in `text` in order, as main's filter matches.
fn subsequence(q: &str, text: &str) -> bool {
    let mut it = text.chars().flat_map(char::to_lowercase);
    q.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !c.is_whitespace())
        .all(|c| it.any(|t| t == c))
}

impl Folder {
    fn read(path: PathBuf) -> std::io::Result<Self> {
        let entries = list(&path, false)?;
        Ok(Self {
            path,
            entries,
            visible: true,
            expanded: Default::default(),
            children: Default::default(),
            show_all: false,
            filter: None,
            matches: vec![],
            finding: None,
            menu: None,
            rows: None,
        })
    }
    fn children(&mut self, dir: &std::path::Path) -> &[(PathBuf, bool)] {
        if !self.children.contains_key(dir) {
            let read = list(dir, self.show_all).unwrap_or_default();
            self.children.insert(dir.to_owned(), read);
        }
        &self.children[dir]
    }
    /// Reads the disk again.
    fn refresh(&mut self) {
        self.entries = list(&self.path, self.show_all).unwrap_or_default();
        self.children.clear();
        self.expanded.retain(|d| d.is_dir());
        self.rows = None;
    }
    /// Opens or closes a folder in the tree.
    fn toggle(&mut self, dir: &std::path::Path) {
        if !self.expanded.remove(dir) {
            self.expanded.insert(dir.to_owned());
        }
        self.rows = None;
    }
    /// The filter's results while it has text, otherwise the tree as far as it's open.
    fn rows(&mut self, filtering: bool) -> Rc<[Row]> {
        if let Some(rows) = &self.rows {
            return rows.clone();
        }
        let row = |path: PathBuf, dir: bool, open: bool, depth: usize| {
            let label: SharedString = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
                .into();
            let kind = crate::ui::settings::kind_of(&label);
            Row {
                path,
                label,
                dir,
                open,
                depth,
                kind,
            }
        };
        let mut rows = vec![];
        if filtering {
            rows.extend(self.matches.iter().map(|p| row(p.clone(), false, false, 0)));
        } else {
            let mut stack: Vec<(PathBuf, bool, usize)> = self
                .entries
                .iter()
                .rev()
                .map(|(p, d)| (p.clone(), *d, 0))
                .collect();
            while let Some((path, dir, depth)) = stack.pop() {
                let open = dir && self.expanded.contains(&path);
                if open {
                    for (p, d) in self.children(&path).iter().rev() {
                        stack.push((p.clone(), *d, depth + 1))
                    }
                }
                rows.push(row(path, dir, open, depth));
                if rows.len() > MAX_ROWS {
                    break;
                }
            }
        }
        let rows: Rc<[Row]> = rows.into();
        self.rows = Some(rows.clone());
        rows
    }
}

/// Files under `root` whose names match `q`, at most 200, looking through at
/// most 5,000 entries, as the palette's walk does.
fn find(root: &std::path::Path, show_all: bool, q: &str) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut stack = vec![(root.to_owned(), 0)];
    let mut seen = 0;
    while let Some((dir, depth)) = stack.pop() {
        for (path, is_dir) in list(&dir, show_all).unwrap_or_default() {
            seen += 1;
            if seen > 5000 || out.len() >= 200 {
                return out;
            }
            if is_dir {
                if depth < 8 {
                    stack.push((path, depth + 1))
                }
            } else if subsequence(q, &path.file_name().unwrap_or_default().to_string_lossy()) {
                out.push(path)
            }
        }
    }
    out
}
impl Workspace {
    /// Opens `path` in the folder sidebar, as main's folder.open.
    pub fn folder(&mut self, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        match Folder::read(path.clone()) {
            Ok(mut folder) => {
                folder.show_all = self.prefs.folder_show_all;
                if self.prefs.folder.as_ref() == Some(&path) {
                    folder.expanded = self.prefs.folder_expanded.iter().cloned().collect();
                    if folder.show_all {
                        folder.refresh()
                    }
                }
                let input = cx.new(|cx| {
                    gpui_component::input::InputState::new(w, cx).placeholder("Filter files")
                });
                let sub = cx.subscribe_in(
                    &input,
                    w,
                    |this, input, e: &gpui_component::input::InputEvent, _, cx| {
                        if matches!(e, gpui_component::input::InputEvent::Change)
                            && let Some(f) = &mut this.folder
                        {
                            let q = input.read(cx).value().trim().to_owned();
                            f.rows = None;
                            if q.is_empty() {
                                f.matches.clear();
                                f.finding = None;
                                return cx.notify();
                            }
                            let (root, show_all) = (f.path.clone(), f.show_all);
                            let walk = cx
                                .background_executor()
                                .spawn(async move { find(&root, show_all, &q) });
                            f.finding = Some(cx.spawn(async move |this, cx| {
                                let found = walk.await;
                                let _ = this.update(cx, |this, cx| {
                                    if let Some(f) = &mut this.folder {
                                        f.matches = found;
                                        f.rows = None;
                                        f.finding = None;
                                        cx.notify()
                                    }
                                });
                            }));
                            cx.notify()
                        }
                    },
                );
                folder.filter = Some((input, sub));
                self.folder = Some(folder);
                self.prefs.folder = Some(path.clone());
                self.prefs.folder_visible = true;
                self.prefs.remember(path);
                self.save_preferences();
            }
            Err(e) => self.status = format!("Couldn't open folder · {e}"),
        }
    }

    /// Reopens the folder from the last session, as main does at launch.
    pub fn restore_folder(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.prefs.folder.clone().filter(|p| p.is_dir()) else {
            return;
        };
        let visible = self.prefs.folder_visible;
        self.folder(path, w, cx);
        if let Some(f) = &mut self.folder {
            f.visible = visible
        }
        self.prefs.folder_visible = visible;
    }

    pub fn close_folder(&mut self) {
        self.folder = None;
        self.prefs.folder = None;
        self.prefs.folder_expanded.clear();
        self.save_preferences();
    }

    fn folder_changed(&mut self) {
        if let Some(f) = &self.folder {
            self.prefs.folder_expanded = f.expanded.iter().cloned().collect();
            self.prefs.folder_show_all = f.show_all;
            self.prefs.folder_visible = f.visible;
            self.save_preferences();
        }
    }

    /// The folder sidebar: the folder's name and ⋯ menu, a filter, and its tree.
    pub fn explorer(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = tc();
        let folder = self.folder.as_mut()?;
        let name = folder
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| folder.path.display().to_string());
        let filtering = folder
            .filter
            .as_ref()
            .is_some_and(|(i, _)| !i.read(cx).value().trim().is_empty());
        let rows = folder.rows(filtering);
        let menu = folder.menu.clone();
        let active = self.tabs.get(self.active).and_then(File::path).cloned();
        let folder = self.folder.as_ref()?;
        let view = cx.entity();
        let count = rows.len();
        let list = uniform_list("explorer-rows", count, move |range, _, _| {
            range
                .map(|i| {
                    let r = &rows[i];
                    let current = active.as_ref() == Some(&r.path);
                    let (dir, kind) = (r.dir, r.kind);
                    let (click, right) = (r.path.clone(), r.path.clone());
                    let (on_click, on_right) = (view.clone(), view.clone());
                    row()
                        .id(("folder-entry", i))
                        .role(Role::TreeItem)
                        .aria_label(r.label.clone())
                        .aria_selected(current)
                        .h(px(26.))
                        .gap(px(6.))
                        .pl(px(6. + r.depth as f32 * 14.))
                        .pr(px(6.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .text_color(if current { c.fg } else { c.fg_muted })
                        .when(current, |d| d.bg(c.selected))
                        .hover(|s| s.bg(c.hover).text_color(c.fg))
                        .child(if dir {
                            icon(if r.open {
                                "ChevronDown"
                            } else {
                                "ChevronRight"
                            })
                            .size(px(13.))
                            .text_color(c.fg_faint)
                        } else {
                            icon(crate::ui::settings::kind_icon(kind.unwrap_or("")))
                                .size(px(13.))
                                .text_color(c.fg_faint)
                        })
                        .child(div().flex_1().min_w_0().truncate().child(r.label.clone()))
                        .on_click(move |_, w, cx| {
                            on_click.update(cx, |this, cx| {
                                if dir {
                                    if let Some(f) = &mut this.folder {
                                        f.toggle(&click)
                                    }
                                    this.folder_changed();
                                    cx.notify()
                                } else if kind.is_some() {
                                    this.open(vec![click.clone()], w, cx)
                                }
                            })
                        })
                        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                            on_right.update(cx, |this, cx| {
                                if let Some(f) = &mut this.folder {
                                    f.menu = Some(Some(right.clone()))
                                }
                                cx.notify()
                            })
                        })
                })
                .collect()
        })
        .flex_1()
        .px(px(6.))
        .pb(px(8.));
        let mut tree = col()
            .id("explorer-tree")
            .role(Role::Tree)
            .aria_label("Folder")
            .flex_1()
            .min_h_0()
            .child(list);
        if filtering && folder.matches.is_empty() && folder.finding.is_none() {
            tree = tree.child(
                div()
                    .p(px(8.))
                    .text_size(px(12.))
                    .text_color(c.fg_faint)
                    .child("No files match."),
            );
        }
        let header = row()
            .h(px(34.))
            .px(px(8.))
            .gap(px(4.))
            .child(icon("FolderOpen").size(px(14.)).text_color(c.fg_faint))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(c.fg)
                    .child(name),
            )
            .child(
                row()
                    .id("folder-more")
                    .role(Role::Button)
                    .aria_label("Folder options")
                    .size(px(24.))
                    .justify_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_color(c.fg_muted)
                    .hover(|s| s.bg(c.hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(f) = &mut this.folder {
                            f.menu = if f.menu == Some(None) {
                                None
                            } else {
                                Some(None)
                            }
                        }
                        cx.notify()
                    }))
                    .child(icon("Ellipsis").size(px(14.))),
            );
        let filter = folder.filter.as_ref().map(|(input, _)| {
            row()
                .mx(px(8.))
                .mb(px(6.))
                .h(px(28.))
                .px(px(8.))
                .gap(px(6.))
                .rounded(px(7.))
                .bg(c.hover)
                .text_color(c.fg_faint)
                .child(icon("Search").size(px(13.)))
                .child(
                    div().flex_1().child(
                        gpui_component::input::Input::new(input)
                            .appearance(false)
                            .h(px(26.)),
                    ),
                )
        });
        Some(
            col()
                .id("explorer")
                .role(Role::Navigation)
                .aria_label("Folder")
                .relative()
                .w(px(236.))
                .flex_none()
                .h_full()
                .pt(px(6.))
                .child(header)
                .children(filter)
                .child(tree)
                .children(menu.map(|m| self.folder_menu(m, cx)))
                .into_any_element(),
        )
    }

    /// The header's menu, or an entry's, as main's Explorer.
    fn folder_menu(&self, at: Option<PathBuf>, cx: &Context<Self>) -> AnyElement {
        let c = tc();
        type Act = Box<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;
        let item = |id: usize, label: String, f: Act| {
            row()
                .id(("folder-menu", id))
                .role(Role::MenuItem)
                .aria_label(SharedString::from(label.clone()))
                .h(px(28.))
                .px(px(10.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(c.hover))
                .on_click(cx.listener(move |this, _, w, cx| {
                    if let Some(f) = &mut this.folder {
                        f.menu = None
                    }
                    f(this, w, cx);
                    cx.notify()
                }))
                .child(label)
        };
        let reveal = if cfg!(target_os = "macos") {
            "Show in Finder"
        } else if cfg!(windows) {
            "Show in File Explorer"
        } else {
            "Show in folder"
        };
        let mut items: Vec<(String, Act)> = vec![];
        match at {
            Some(path) => {
                let name = path.to_string_lossy().into_owned();
                if !path.is_dir() && crate::ui::settings::kind_of(&name).is_some() {
                    let p = path.clone();
                    items.push((
                        "Open".into(),
                        Box::new(move |this, w, cx| this.open(vec![p.clone()], w, cx)),
                    ));
                }
                let p = path.clone();
                items.push((reveal.into(), Box::new(move |_, _, cx| cx.reveal_path(&p))));
                items.push((
                    "Copy path".into(),
                    Box::new(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(name.clone()))
                    }),
                ));
            }
            None => {
                let show_all = self.folder.as_ref().is_some_and(|f| f.show_all);
                items.push((
                    "Refresh".into(),
                    Box::new(|this, _, _| {
                        if let Some(f) = &mut this.folder {
                            f.refresh()
                        }
                    }),
                ));
                items.push((
                    "Collapse all folders".into(),
                    Box::new(|this, _, _| {
                        if let Some(f) = &mut this.folder {
                            f.expanded.clear();
                            f.rows = None;
                        }
                        this.folder_changed()
                    }),
                ));
                items.push((
                    if show_all {
                        "Show only documents"
                    } else {
                        "Show all files"
                    }
                    .into(),
                    Box::new(|this, _, _| {
                        if let Some(f) = &mut this.folder {
                            f.show_all = !f.show_all;
                            f.refresh()
                        }
                        this.folder_changed()
                    }),
                ));
                let root = self
                    .folder
                    .as_ref()
                    .map(|f| f.path.clone())
                    .unwrap_or_default();
                items.push((
                    reveal.into(),
                    Box::new(move |_, _, cx| cx.reveal_path(&root)),
                ));
                items.push((
                    "Hide folder sidebar".into(),
                    Box::new(|this, w, cx| this.action("Toggle Folder", w, cx)),
                ));
                items.push((
                    "Close folder".into(),
                    Box::new(|this, _, _| this.close_folder()),
                ));
            }
        }
        let mut menu = col()
            .id("folder-menu")
            .role(Role::Menu)
            .absolute()
            .top(px(34.))
            .left(px(8.))
            .w(px(220.))
            .p(px(4.))
            .rounded(px(9.))
            .bg(c.raised)
            .border_1()
            .border_color(c.line)
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if let Some(f) = &mut this.folder {
                    f.menu = None
                }
                cx.notify()
            }));
        for (i, (label, f)) in items.into_iter().enumerate() {
            menu = menu.child(item(i, label, f));
        }
        menu.into_any_element()
    }
    pub fn choose_folder(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open folder".into()),
        });
        self.busy = true;
        cx.spawn_in(w, async move |this, cx| {
            let answer = prompt.await;
            let _ = this.update_in(cx, |app, w, cx| {
                app.busy = false;
                match answer {
                    Ok(Ok(Some(paths))) => app.open(paths, w, cx),
                    Ok(Err(e)) => app.status = e.to_string(),
                    _ => {}
                }
                cx.notify()
            });
        })
        .detach()
    }
    pub fn duplicate_tab(&mut self, w: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let Some(file) = self.tabs.get_mut(self.active) else {
            return Ok(());
        };
        let name = format!("Copy of {}", file.name());
        let bytes = file.bytes(cx)?;
        let mut copy = File::from_bytes(None, &name, Some(bytes.into()), w, cx)?;
        copy.require_save_as();
        self.show(copy, w, cx);
        Ok(())
    }
    pub fn reload(&mut self, w: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let Some(file) = self.tabs.get_mut(self.active) else {
            return Ok(());
        };
        let Some(path) = file.path() else {
            anyhow::bail!("Save this document first")
        };
        anyhow::ensure!(!file.dirty(cx), "Save your changes before reloading");
        let reopened = File::open(Some(path), file.name(), w, cx)?;
        file.clear_snapshot()?;
        *file = reopened;
        self.activate(self.active, w, cx);
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::{Folder, find, subsequence};
    #[test]
    fn folder_order_and_filter() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("z/inner")).unwrap();
        std::fs::write(root.join("z/inner/Budget.xlsx"), []).unwrap();
        for name in ["A.DOCX", "c.md", "b.txt", "ignored.bin", ".hidden.md"] {
            std::fs::write(root.join(name), []).unwrap();
        }
        let mut folder = Folder::read(root.to_owned()).unwrap();
        let names = |f: &Folder| {
            f.entries
                .iter()
                .map(|(p, _)| p.file_name().unwrap().to_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&folder), ["z", "A.DOCX", "b.txt", "c.md"]);
        folder.show_all = true;
        folder.refresh();
        assert!(names(&folder).contains(&"ignored.bin".to_owned()));
        assert_eq!(find(root, true, "bdgt"), [root.join("z/inner/Budget.xlsx")]);
        assert!(subsequence("bud x", "Budget.xlsx") && !subsequence("xb", "Budget"));
    }
}
