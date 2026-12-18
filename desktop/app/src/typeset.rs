// A LaTeX tab, as main's plugins/latex/editor.ts: the source, the PDF the
// system's TeX makes from it, the problems in TeX's log and the outline.
// It compiles once on open and again after typing pauses for the preview
// delay. An edit cancels a running compile, and at most one waits. Source view
// doesn't compile unless the PDF is open in a tab of its own; the PDF view
// compiles what it missed when it comes back.
//
// The preview is the PDF viewer of pages.rs: the tab's `pages` and the
// picture in `Output`. SyncTeX goes both ways through the services.
use super::*;
use crate::{
    file::{PictureImage, SourceMode},
    pages::Pages,
    picture::Picture,
    tex_complete::{Completion, Provider},
    tex_log::{Problem, Severity},
    tex_outline::Heading,
};
use gpui_component::input::{EditorState, InputEditsEvent};
use std::{
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use writan_services::{
    Services,
    remote::client,
    tex::{self, sync::Location},
};

/// A new document starts from this, as main's BLANK.
pub const BLANK: &str = "\\documentclass{article}\n\n\\begin{document}\n\n\\end{document}\n";
pub const PLACEHOLDER: &str = "\\documentclass{article} …";
/// Main's choices for how long typing pauses before the PDF updates, in seconds.
pub const PREVIEW_DELAYS: [u64; 5] = [1, 2, 3, 5, 10];
const OUTLINE_DELAY: Duration = Duration::from_millis(400);
/// A single click waits this long, so a double-click or drag stays a text selection.
const CLICK_DELAY: Duration = Duration::from_millis(300);
const MARK_TIME: Duration = Duration::from_secs(2);
pub const MAX_PROBLEMS: usize = 200;
const CANCELLED: &str = "TEX_CANCELLED";

static REQUESTS: AtomicU64 = AtomicU64::new(0);

/// What TeX returned: the PDF if it made one, the file it compiled, and its log.
type Compiled = Result<(Option<Vec<u8>>, PathBuf, String), String>;
/// A tab whose PDF Show in PDF can look in: its rank, key, job and folder, and
/// the \input file to find there.
type Build = (u8, String, String, Option<PathBuf>, Option<PathBuf>);

/// The system's TeX, which every LaTeX tab shares.
#[derive(Default)]
pub struct TexHost {
    /// None until Writan has looked.
    pub status: Option<tex::TexStatus>,
    pub installing: Option<Progress>,
    pub error: Option<String>,
    /// The install offer is showing.
    pub offer: bool,
    /// How Writan would remove TeX: asked when Settings opens.
    pub removal: Option<&'static str>,
    pub removing: bool,
    looking: bool,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Progress {
    pub stage: Stage,
    pub received: u64,
    pub total: u64,
}
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Stage {
    #[default]
    Download,
    Verify,
    Install,
}

/// What the install offer suggests on this system, as main's INSTALL_CHOICES.
pub fn install_choices() -> &'static [(&'static str, &'static str, &'static str, &'static str)] {
    if cfg!(target_os = "macos") {
        &[
            (
                "mactex",
                "MacTeX",
                "6.9 GB",
                "All of TeX Live. Any document compiles.",
            ),
            (
                "basictex",
                "BasicTeX",
                "140 MB",
                "The common packages. Others need adding with tlmgr.",
            ),
        ]
    } else if cfg!(windows) {
        &[(
            "miktex",
            "MiKTeX",
            "140 MB",
            "Installs packages as documents need them. Just for you, no administrator needed.",
        )]
    } else if cfg!(target_os = "linux") {
        &[
            (
                "texlive",
                "TeX Live",
                "about 1 GB",
                "Installed with apt. What documents commonly need, with XeTeX and LuaTeX. Asks for your password.",
            ),
            (
                "texlive-basic",
                "TeX Live, basics",
                "about 400 MB",
                "Installed with apt. Just the basic packages; add others with apt.",
            ),
        ]
    } else {
        &[]
    }
}

pub struct Typeset {
    key: String,
    executor: BackgroundExecutor,
    built: bool,
    /// The request id of the running compile.
    pub compiling: Option<u64>,
    /// Text waiting to compile once the running compile finishes, with its version.
    queued: Option<(String, u64)>,
    /// Counts edits, so a compile can tell it's out of date.
    version: u64,
    /// Typing happened in source view, where nothing compiles.
    stale: bool,
    /// The text the last pause in typing handled.
    rendered: Option<blake3::Hash>,
    last_compiled: Option<blake3::Hash>,
    pub compiled_at: Option<time::OffsetDateTime>,
    idle: Option<Task<()>>,
    outline_task: Option<Task<()>>,
    pub problems: Vec<Problem>,
    /// Failures that aren't in TeX's log, listed with the problems.
    pub failures: Vec<Problem>,
    pub outline: Vec<Heading>,
    /// The engine Automatic picks, and the one the magic comment picks ("" for Automatic).
    pub engine_auto: &'static str,
    pub engine_picked: &'static str,
    /// A line over the preview when there's no PDF to show.
    pub empty: Option<&'static str>,
    pub preview: Option<Output>,
    /// The PDF on show, which Save PDF as… and Open PDF write out.
    pub pdf: Option<Arc<[u8]>>,
    /// The hash of the PDF in the tab that follows each compile.
    pub pdf_tab: Option<blake3::Hash>,
    /// The SyncTeX file matches the PDF on show.
    synced: bool,
    /// The point Show in PDF found, marked for two seconds.
    pub mark: Option<(usize, f32, f32)>,
    mark_task: Option<Task<()>>,
    click: Option<Task<()>>,
    /// A message in place of the status line until the next compile.
    pub notice: Option<&'static str>,
    pub completion: Rc<Completion>,
    /// The preview pane's size when it last painted, which Fit fits.
    pub pane: Rc<std::cell::Cell<Size<Pixels>>>,
    spelling: Rc<crate::tex_prose::TexSpelling>,
    misspelled: gpui_base::input::TextDecorationCollection,
    _edits: Subscription,
}

pub struct Output {
    pub picture: Picture<PictureImage>,
    /// The job and folder of the compile that made it, for SyncTeX.
    title: String,
    dir: Option<PathBuf>,
    /// Hidden after the document emptied; the next PDF replaces it.
    pub hidden: bool,
}

// The text widget can outlive its tab while GPUI settles focus. The tab
// owns the compiler directory and SyncTeX index.
impl Drop for Typeset {
    fn drop(&mut self) {
        if !self.built {
            return;
        }
        let key = std::mem::take(&mut self.key);
        self.executor
            .spawn(async move {
                let _ = client::run(async move {
                    tex::tex_forget(Services::new(|_, _| {}), key).await;
                    Ok(())
                })
                .await;
            })
            .detach();
    }
}

impl Typeset {
    pub fn new(state: &Entity<EditorState>, w: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let key = format!("{}-{}", std::process::id(), state.entity_id().as_u64());
        let completion = Rc::new(Completion::new(state.read(cx).text().clone()));
        let spelling = Rc::new(crate::tex_prose::TexSpelling::default());
        state.update(cx, |e, cx| {
            e.set_highlighter_factory(
                Rc::new(|_| Some(Box::new(crate::tex_highlight::TexHighlighter::default()))),
                cx,
            );
            e.lsp_mut().completion_provider = Some(Rc::new(Provider(completion.clone())));
            e.set_placeholder(PLACEHOLDER, w, cx);
            // Main's LaTeX source closes no brackets itself and draws no indent guides.
            e.set_auto_close(false, w, cx);
            e.set_indent_guides(false, w, cx);
            e.set_spell_checker(Some(spelling.clone()), cx);
        });
        let misspelled = state.update(cx, |e, cx| e.create_decorations_collection(vec![], cx));
        let edits = cx.subscribe_in(state, w, |app, editor, event: &InputEditsEvent, w, cx| {
            app.tex_edited(editor, event, w, cx)
        });
        let text = state.read(cx).text().to_string();
        // Compile once the tab is in place, as main does on open.
        let first = key.clone();
        cx.spawn_in(w, async move |this, cx| {
            let _ = this.update_in(cx, |app, w, cx| {
                if let Some(i) = app.tex_index(&first)
                    && let Some(t) = tex_tab(&mut app.tabs[i])
                {
                    t.tex.spell(t.state, cx);
                }
                app.tex_idle(&first, w, cx)
            });
        })
        .detach();
        Self {
            executor: cx.background_executor().clone(),
            built: false,
            key,
            compiling: None,
            queued: None,
            version: 0,
            stale: false,
            rendered: None,
            last_compiled: None,
            compiled_at: None,
            idle: None,
            outline_task: None,
            problems: vec![],
            failures: vec![],
            outline: crate::tex_outline::outline(&text),
            engine_auto: crate::tex_outline::guess_engine(&text),
            engine_picked: crate::tex_outline::picked_engine(&text),
            empty: Some("Compiling…"),
            preview: None,
            pdf: None,
            pdf_tab: None,
            synced: false,
            mark: None,
            mark_task: None,
            click: None,
            notice: None,
            completion,
            pane: Default::default(),
            spelling,
            misspelled,
            _edits: edits,
        }
    }
    /// Underlines the misspelled words of the prose, but not one still being typed.
    /// The editor's spell checker answers right-clicks; code editors don't draw its marks.
    pub fn spell(&self, state: &Entity<EditorState>, cx: &mut App) {
        use gpui_component::input::SpellChecker;
        let (text, cursor, typing) = {
            let e = state.read(cx);
            (
                e.text().to_string(),
                e.cursor(),
                e.selected_range().is_empty(),
            )
        };
        let style = HighlightStyle {
            underline: Some(UnderlineStyle {
                color: Some(rgb(0xe5484d).into()),
                thickness: px(1.),
                wavy: true,
            }),
            ..Default::default()
        };
        let marks = self
            .spelling
            .misspelled_words(&text, cx)
            .into_iter()
            .filter(|r| !(typing && r.end == cursor))
            .map(|r| gpui_base::input::TextDecoration::new(r, style))
            .collect();
        self.misspelled.set(marks, cx);
    }
    /// The number of errors, counting failures outside the log.
    pub fn errors(&self) -> usize {
        self.failures
            .iter()
            .chain(&self.problems)
            .filter(|p| p.severity == Severity::Error)
            .count()
    }
    pub fn all_problems(&self) -> impl Iterator<Item = &Problem> {
        self.failures
            .iter()
            .chain(&self.problems)
            .take(MAX_PROBLEMS)
    }
    /// The sidebar's status line.
    pub fn status(&self, host: &TexHost) -> String {
        if let Some(notice) = self.notice {
            return notice.into();
        }
        if self.compiling.is_some() {
            return "Compiling…".into();
        }
        if host.status.as_ref().is_some_and(|s| !s.installed) {
            return "TeX isn’t installed.".into();
        }
        let Some(at) = self.compiled_at else {
            return "Not compiled yet.".into();
        };
        let errors = self.errors();
        let (hour, minute) = (at.hour(), at.minute());
        let twelve = if hour % 12 == 0 { 12 } else { hour % 12 };
        let half = if hour < 12 { "AM" } else { "PM" };
        format!(
            "Compiled at {twelve}:{minute:02} {half}{}",
            match errors {
                0 => String::new(),
                1 => " · 1 error".into(),
                n => format!(" · {n} errors"),
            }
        )
    }
}

/// A 1-based line's byte offset in the source.
fn line_offset(source: &str, line: u32) -> Option<usize> {
    match line {
        0 => None,
        1 => Some(0),
        _ => source
            .match_indices('\n')
            .nth(line as usize - 2)
            .map(|(i, _)| i + 1),
    }
}

/// The parts of a LaTeX tab that compiling and the preview use.
pub struct TexTab<'a> {
    pub state: &'a Entity<EditorState>,
    pub tex: &'a mut Typeset,
    pub mode: &'a mut SourceMode,
    pub pages: &'a mut Option<Box<Pages>>,
    pub zoom: f64,
    pub fit: bool,
    pub path: Option<&'a PathBuf>,
    pub name: &'a str,
}

pub fn tex_tab(file: &mut File) -> Option<TexTab<'_>> {
    let File::Other(n) = file else { return None };
    let Model::Source {
        state,
        typeset: Some(tex),
        mode,
        ..
    } = &mut n.model
    else {
        return None;
    };
    Some(TexTab {
        state,
        tex,
        mode,
        pages: &mut n.pages,
        zoom: n.zoom,
        fit: n.fit,
        path: n.path.as_ref(),
        name: &n.name,
    })
}

/// The zoom that fits the preview's pane, as main's automatic zoom: the width
/// of the widest page, but no more than 125% for a portrait page. 0 lets the
/// pages fit themselves until the pane has painted.
pub fn fit_zoom(pane: Size<Pixels>, p: &Picture<PictureImage>) -> f64 {
    const GAP: f32 = 12.;
    let (vw, vh) = (f32::from(pane.width), f32::from(pane.height));
    if vw <= 0. || vh <= 0. {
        return 0.;
    }
    let page = p.page_size(p.page).unwrap_or((612., 792.));
    let widest = (0..p.count)
        .filter_map(|i| p.page_size(i))
        .map(|s| s.0)
        .fold(page.0, f32::max);
    let width = ((vw - 2. * GAP) / (widest * 96. / 72.)) as f64;
    let height = ((vh - 2. * GAP) / (page.1 * 96. / 72.)) as f64;
    let scale = if page.0 > page.1 {
        width.min(height)
    } else {
        width.min(1.25)
    };
    scale.clamp(0.1, 8.)
}

/// The PDF a tab shows in its pages: a PDF tab's own, or a LaTeX tab's preview.
pub fn viewed(model: &mut Model) -> Option<&mut Picture<PictureImage>> {
    match model {
        Model::Picture(p) => Some(p.as_mut()),
        Model::Source {
            typeset: Some(tex), ..
        } => tex
            .preview
            .as_mut()
            .filter(|o| !o.hidden)
            .map(|o| &mut o.picture),
        _ => None,
    }
}

fn job(name: &str) -> String {
    std::path::Path::new(name)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

impl Workspace {
    pub fn tex_active(&self) -> bool {
        matches!(self.tabs.get(self.active), Some(File::Other(n))
            if matches!(n.model, Model::Source { typeset: Some(_), .. }))
    }
    fn tex_index(&self, key: &str) -> Option<usize> {
        self.tabs.iter().position(|f| {
            matches!(f, File::Other(n) if matches!(&n.model, Model::Source { typeset: Some(t), .. } if t.key == key))
        })
    }
    fn tex_editor_index(&self, editor: &Entity<EditorState>) -> Option<usize> {
        self.tabs.iter().position(|f| {
            matches!(f, File::Other(n) if matches!(&n.model, Model::Source { typeset: Some(_), state, .. } if state == editor))
        })
    }

    /// Each edit: a pick lands, the running compile stops, and the pauses start again.
    fn tex_edited(
        &mut self,
        editor: &Entity<EditorState>,
        event: &InputEditsEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.tex_editor_index(editor) else {
            return;
        };
        let delay = self.prefs.preview_delay;
        let Some(t) = tex_tab(&mut self.tabs[i]) else {
            return;
        };
        let completion = t.tex.completion.clone();
        editor.update(cx, |state, cx| {
            completion.edited(event.edits(), state, w, cx)
        });
        t.tex.version += 1;
        // Drop any waiting source and stop a compile that's now out of date.
        t.tex.queued = None;
        if let Some(id) = t.tex.compiling {
            cancel(&t.tex.executor, t.tex.key.clone(), id);
        }
        let key = t.tex.key.clone();
        let k = key.clone();
        t.tex.idle = Some(cx.spawn_in(w, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(delay))
                .await;
            let _ = this.update_in(cx, |app, w, cx| app.tex_idle(&k, w, cx));
        }));
        t.tex.outline_task = Some(cx.spawn_in(w, async move |this, cx| {
            cx.background_executor().timer(OUTLINE_DELAY).await;
            let _ = this.update(cx, |app, cx| {
                if let Some(i) = app.tex_index(&key)
                    && let Some(t) = tex_tab(&mut app.tabs[i])
                {
                    let text = t.state.read(cx).text().to_string();
                    refresh_outline(t.tex, &text);
                    t.tex.spell(t.state, cx);
                    cx.notify()
                }
            });
        }));
        cx.notify()
    }

    /// Typing paused, or the tab opened: compile, unless only the source shows.
    pub fn tex_idle(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.tex_index(key) else { return };
        let following = self.tex_following(i);
        let Some(t) = tex_tab(&mut self.tabs[i]) else {
            return;
        };
        let text = t.state.read(cx).text().to_string();
        let hash = blake3::hash(text.as_bytes());
        if t.tex.rendered == Some(hash) {
            return;
        }
        t.tex.rendered = Some(hash);
        refresh_outline(t.tex, &text);
        if *t.mode == SourceMode::Edit && !following {
            t.tex.stale = true;
            cx.notify();
            return;
        }
        self.tex_compile(i, false, w, cx)
    }

    /// Whether the PDF open in a tab of its own still follows tab `i`'s compiles.
    fn tex_following(&self, i: usize) -> bool {
        let File::Other(n) = &self.tabs[i] else {
            return false;
        };
        let Model::Source {
            typeset: Some(tex), ..
        } = &n.model
        else {
            return false;
        };
        let Some(hash) = tex.pdf_tab else {
            return false;
        };
        let name = format!("{}.pdf", job(&n.name));
        self.tabs.iter().any(|f| {
            matches!(f, File::Other(o) if o.path.is_none() && o.name == name && o.disk.hash() == Some(hash)
                && matches!(&o.model, Model::Picture(p) if !p.dirty()))
        })
    }

    /// Compile tab `i` now. `force` compiles text that already compiled and asks TeX's state again.
    pub fn tex_compile(&mut self, i: usize, force: bool, w: &mut Window, cx: &mut Context<Self>) {
        let installed = self.tex.status.as_ref().filter(|s| s.installed).cloned();
        let Some(file) = self.tabs.get_mut(i) else {
            return;
        };
        let dir = file.path().and_then(|p| p.parent()).map(|p| p.to_owned());
        let Some(t) = tex_tab(file) else { return };
        let title = job(t.name);
        let text = t.state.read(cx).text().to_string();
        let hash = blake3::hash(text.as_bytes());
        if !force && t.tex.last_compiled == Some(hash) {
            return;
        }
        if let Some(id) = t.tex.compiling {
            t.tex.queued = Some((text, t.tex.version));
            cancel(&t.tex.executor, t.tex.key.clone(), id);
            return;
        }
        let id = REQUESTS.fetch_add(1, Ordering::Relaxed) + 1;
        t.tex.compiling = Some(id);
        t.tex.built = true;
        t.tex.stale = false;
        t.tex.notice = None;
        t.tex.failures.clear();
        // The next compile replaces the SyncTeX file, even when it fails.
        t.tex.synced = false;
        let version = t.tex.version;
        let key = t.tex.key.clone();
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            // TeX may have been installed since, from Settings or outside Writan.
            let status = match installed.filter(|_| !force) {
                Some(s) => s,
                None => client::run(async { Ok(tex::tex_status().await) })
                    .await
                    .unwrap_or_default(),
            };
            let engine = crate::tex_outline::engine_for(&text);
            let ready = status.installed && status.engines.contains(&engine);
            let installed = status.installed;
            let _ = this.update(cx, |app, cx| {
                app.tex.status = Some(status);
                cx.notify()
            });
            let result = if ready {
                let job = title.clone();
                let dir = dir.clone();
                let k = key.clone();
                Some(
                    client::run(async move {
                        tex::tex_compile(
                            Services::new(|_, _| {}),
                            k,
                            text,
                            dir.map(|p| p.to_string_lossy().into_owned()),
                            engine,
                            job,
                            Some(id),
                        )
                        .await
                    })
                    .await,
                )
            } else {
                None
            };
            let _ = this.update_in(cx, |app, w, cx| {
                app.tex_compiled(&key, version, installed, hash, result, title, dir, w, cx)
            });
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn tex_compiled(
        &mut self,
        key: &str,
        version: u64,
        installed: bool,
        hash: blake3::Hash,
        result: Option<Compiled>,
        title: String,
        dir: Option<PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.tex_index(key) else { return };
        let following = self.tex_following(i);
        let Some(mut t) = tex_tab(&mut self.tabs[i]) else {
            return;
        };
        t.tex.compiling = None;
        let mut new_pdf = None;
        // An edit since the compile started makes its result out of date.
        if t.tex.version == version {
            match result {
                None if !installed => {
                    if t.tex.pdf.is_none() {
                        t.tex.empty =
                            Some("LaTeX needs TeX to make the PDF. Install it from the sidebar.");
                    }
                }
                None => {
                    let text = t.state.read(cx).text().to_string();
                    let engine = crate::tex_outline::engine_for(&text);
                    t.tex.failures = vec![Problem::error(format!(
                        "This document asks for {}, which your TeX doesn’t have.",
                        crate::tex_outline::engine_label(&engine)
                    ))];
                }
                Some(Err(e)) if e.contains(CANCELLED) => {}
                Some(Err(e)) => t.tex.failures = vec![Problem::error(e)],
                Some(Ok((pdf, file, log))) => {
                    new_pdf = compiled(&mut t, hash, pdf, &file, &log, title, dir);
                }
            }
        }
        let queued = t.tex.queued.take();
        let version = t.tex.version;
        let name = job(t.name);
        // A copy of the PDF in its own tab follows along until it's closed or edited.
        if let Some(data) = new_pdf {
            if following {
                let old = t.tex.pdf_tab;
                t.tex.pdf_tab = Some(blake3::hash(&data));
                self.tex_update_pdf_tab(old, &name, data);
            } else {
                t.tex.pdf_tab = None;
            }
        }
        if queued.is_some_and(|(_, v)| v == version) {
            self.tex_compile(i, false, w, cx);
        }
        cx.notify()
    }

    /// Puts a new PDF in the tab that follows compiles, keeping its page and zoom.
    fn tex_update_pdf_tab(&mut self, old: Option<blake3::Hash>, name: &str, data: Arc<[u8]>) {
        let pdf_name = format!("{name}.pdf");
        for f in &mut self.tabs {
            let File::Other(n) = f else { continue };
            if n.path.is_some() || n.name != pdf_name || n.disk.hash() != old {
                continue;
            }
            let Model::Picture(p) = &mut n.model else {
                continue;
            };
            if p.dirty() {
                continue;
            }
            let Ok(mut next) = Picture::tab("pdf", data.clone()) else {
                return;
            };
            next.generation = p.generation + 1;
            let _ = next.go(p.page.min(next.count.saturating_sub(1)));
            **p = next;
            n.disk.set_hash(Some(blake3::hash(&data)));
            return;
        }
    }

    pub fn tex_set_view(&mut self, mode: SourceMode, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(self.active).and_then(tex_tab) else {
            return;
        };
        *t.mode = mode;
        let stale = t.tex.stale;
        let key = t.tex.key.clone();
        let state = t.state.clone();
        if mode != SourceMode::Read {
            state.focus_handle(cx).focus(w, cx);
        }
        if mode != SourceMode::Edit && stale {
            let i = self.active;
            self.tex_compile(i, false, w, cx);
        } else if mode != SourceMode::Edit {
            // Something typed in source view shows when the PDF comes back.
            self.tex_idle(&key, w, cx);
        }
        cx.notify()
    }

    /// Puts the cursor on a 1-based line and shows it, leaving PDF view for both.
    pub fn tex_go_to_line(&mut self, line: u32, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(self.active).and_then(tex_tab) else {
            return;
        };
        if *t.mode == SourceMode::Read {
            *t.mode = SourceMode::Split;
        }
        let state = t.state.clone();
        let text = state.read(cx).text().to_string();
        let lines = text.split('\n').count() as u32;
        let at = line_offset(&text, line.clamp(1, lines.max(1))).unwrap_or(0);
        state.update(cx, |e, cx| e.set_selected_range(at..at, cx));
        state.focus_handle(cx).focus(w, cx);
        cx.notify()
    }

    pub fn tex_command(&mut self, cmd: &str, w: &mut Window, cx: &mut Context<Self>) {
        let i = self.active;
        match cmd {
            "TeX compile" => self.tex_compile(i, true, w, cx),
            "TeX locate" => self.tex_show_in_pdf(w, cx),
            "TeX open" => self.tex_open_pdf(w, cx),
            "TeX save" => self.tex_save_pdf(w, cx),
            "TeX install" => self.tex_offer(cx),
            "TeX hide" => self.tex_close_offer(),
            "TeX confirm remove" => {
                self.tex.error = None;
                self.menu = TEX_REMOVE.into()
            }
            "TeX remove" => {
                self.menu = TEX_REMOVE.into();
                self.tex_remove(w, cx)
            }
            "TeX delay" => {
                let delay = self.prefs.preview_delay;
                self.prefs.preview_delay = PREVIEW_DELAYS
                    .into_iter()
                    .find(|d| *d > delay)
                    .unwrap_or(PREVIEW_DELAYS[0]);
                self.save_preferences();
                self.menu = "Settings".into()
            }
            _ if cmd.starts_with("TeX variant ") => {
                self.menu = TEX_INSTALL.into();
                self.tex_install(&cmd["TeX variant ".len()..], w, cx)
            }
            "TeX engine" => self.menu = "TeX engine".into(),
            _ if cmd.starts_with("TeX engine ") => {
                let id = cmd["TeX engine ".len()..].trim();
                self.menu.clear();
                self.tex_set_engine(if id == "auto" { "" } else { id }, w, cx);
            }
            _ if cmd.starts_with("TeX line ") => {
                if let Ok(line) = cmd["TeX line ".len()..].parse() {
                    self.tex_go_to_line(line, w, cx)
                }
            }
            _ => {}
        }
        cx.notify()
    }

    /// Commands a LaTeX tab handles itself: its views, zoom, Find and the PDF's text.
    pub fn tex_named(&mut self, cmd: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(t) = self.tabs.get_mut(self.active).and_then(tex_tab) else {
            return false;
        };
        let mode = *t.mode;
        let editor = t.state.focus_handle(cx).is_focused(w);
        match cmd {
            "Cycle view" => {
                let next = match mode {
                    SourceMode::Read => SourceMode::Split,
                    SourceMode::Split => SourceMode::Edit,
                    SourceMode::Edit => SourceMode::Read,
                };
                self.tex_set_view(next, w, cx)
            }
            "Read" => self.tex_set_view(SourceMode::Read, w, cx),
            "Edit with preview" => self.tex_set_view(SourceMode::Split, w, cx),
            "Edit source" => self.tex_set_view(SourceMode::Edit, w, cx),
            // Find searches the source, so PDF view becomes both.
            "Find" | "Replace" => {
                if mode == SourceMode::Read {
                    *t.mode = SourceMode::Split;
                }
                let state = t.state.clone();
                state.update(cx, |input, cx| input.open_search(cmd == "Replace", cx));
                state.focus_handle(cx).focus(w, cx);
            }
            "Plus" | "Minus" | "Fit" | "Actual size" => {
                let Some(File::Other(n)) = self.tabs.get_mut(self.active) else {
                    return true;
                };
                match cmd {
                    "Plus" | "Minus" => {
                        let current = n.pages.as_ref().map_or(n.zoom, |p| p.scale());
                        n.zoom = crate::pages::step_zoom(current, cmd == "Plus");
                        n.fit = false;
                    }
                    _ => {
                        n.fit = true;
                        n.zoom = 1.;
                    }
                }
            }
            "Copy" | "Select All" if !editor && mode != SourceMode::Edit => {
                let Some(p) = t.tex.preview.as_mut().map(|o| &mut o.picture) else {
                    return false;
                };
                if cmd == "Copy" {
                    match p.copied() {
                        Some(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                        None => return false,
                    }
                } else {
                    p.select_all();
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// The engine menu: Automatic, or one written into the document as `% !TEX program`.
    fn tex_set_engine(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(self.active).and_then(tex_tab) else {
            return;
        };
        let state = t.state.clone();
        let text = state.read(cx).text().to_string();
        if let Some((range, insert)) = crate::tex_outline::engine_edit(&text, id) {
            state.update(cx, |e, cx| {
                let cursor = e.cursor();
                let shift = |at: usize| {
                    if at <= range.start {
                        at
                    } else if at >= range.end {
                        at - range.len() + insert.len()
                    } else {
                        range.start + insert.len()
                    }
                };
                e.set_selected_range(range.clone(), cx);
                e.replace(insert.clone(), w, cx);
                let at = shift(cursor);
                e.set_selected_range(at..at, cx);
            });
        }
        let text = state.read(cx).text().to_string();
        if let Some(t) = self.tabs.get_mut(self.active).and_then(tex_tab) {
            refresh_outline(t.tex, &text);
        }
        let i = self.active;
        self.tex_compile(i, false, w, cx);
    }

    fn tex_open_pdf(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(self.active).and_then(tex_tab) else {
            return;
        };
        let Some(data) = t.tex.pdf.clone() else {
            return;
        };
        let name = format!("{}.pdf", job(t.name));
        t.tex.pdf_tab = Some(blake3::hash(&data));
        match File::from_bytes(None, &name, Some(data), w, cx) {
            Ok(tab) => self.show(tab, w, cx),
            Err(e) => self.status = e.to_string(),
        }
    }

    fn tex_save_pdf(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(self.active).and_then(tex_tab) else {
            return;
        };
        let Some(data) = t.tex.pdf.clone() else {
            return;
        };
        let name = format!("{}.pdf", job(t.name));
        let folder = t
            .path
            .and_then(|p| p.parent())
            .map(|p| p.to_owned())
            .or_else(std::env::home_dir)
            .unwrap_or_default();
        let prompt = cx.prompt_for_new_path(&folder, Some(&name));
        self.busy = true;
        cx.spawn_in(w, async move |this, cx| {
            let answer = prompt.await;
            let _ = this.update(cx, |app, cx| {
                app.busy = false;
                match answer {
                    Ok(Ok(Some(path))) => {
                        if let Err(e) = crate::document::write_chosen(&path, &data) {
                            app.status = e.to_string()
                        }
                    }
                    Ok(Err(e)) => app.status = e.to_string(),
                    _ => {}
                }
                cx.notify()
            });
        })
        .detach();
    }

    /// A click on the preview: after a moment, unless it was the start of a
    /// double-click or a drag, the source line it came from.
    pub fn tex_click(&mut self, pos: Point<Pixels>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(self.active).and_then(tex_tab) else {
            return;
        };
        let Some(out) = t.tex.preview.as_ref().filter(|o| !o.hidden) else {
            return;
        };
        let p = &out.picture;
        if p.selection.is_some_and(|s| !s.is_empty()) {
            return;
        }
        let Some(page) = crate::pdf_view::page_at(p, pos) else {
            return;
        };
        let Some([x, y]) = crate::pdf_view::on_page(p, page, pos) else {
            return;
        };
        let (width, height) = p.page_size(page).unwrap_or_default();
        if x < 0. || y < 0. || x > width || y > height {
            return;
        }
        t.tex.click = Some(cx.spawn_in(w, async move |this, cx| {
            cx.background_executor().timer(CLICK_DELAY).await;
            let _ = this.update_in(cx, |app, w, cx| {
                app.tex_from_pdf(
                    Location::Pdf {
                        page: page as u32 + 1,
                        x: x as f64,
                        y: y as f64,
                    },
                    w,
                    cx,
                )
            });
        }));
    }
    pub fn tex_cancel_click(&mut self) {
        if let Some(t) = self.tabs.get_mut(self.active).and_then(tex_tab) {
            t.tex.click = None;
        }
    }

    /// PDF to source: the line a point came from, opening an \input file when it's in one.
    fn tex_from_pdf(&mut self, query: Location, w: &mut Window, cx: &mut Context<Self>) {
        let active = self.active;
        let Some(t) = self.tabs.get_mut(active).and_then(tex_tab) else {
            return;
        };
        let Some(out) = t.tex.preview.as_ref().filter(|_| t.tex.synced) else {
            return;
        };
        let (key, job, dir) = (t.tex.key.clone(), out.title.clone(), out.dir.clone());
        cx.spawn_in(w, async move |this, cx| {
            let k = key.clone();
            let found = client::run(async move {
                Ok(tex::sync::tex_sync(Services::new(|_, _| {}), k, job, dir, query).await)
            })
            .await
            .ok()
            .flatten();
            let _ = this.update_in(cx, |app, w, cx| {
                if app.tex_index(&key) != Some(app.active) {
                    return;
                }
                let Some(Location::Source { path, line }) = found else {
                    return;
                };
                if let Some(path) = path {
                    app.open(vec![path.clone()], w, cx);
                    if app.tabs.get(app.active).and_then(File::path) != Some(&path) {
                        return;
                    }
                    let from = key.clone();
                    if let Some(t) = app.tabs.get_mut(app.active).and_then(tex_tab) {
                        if *t.mode == SourceMode::Read {
                            *t.mode = SourceMode::Edit;
                        }
                        app.last_input = Some((from, path));
                    }
                }
                app.tex_go_to_line(line, w, cx);
            });
        })
        .detach();
    }

    /// Source to PDF: Show in PDF finds the cursor's line in this tab's PDF,
    /// or, from an \input file, in the PDF of a document whose folder holds it.
    pub fn tex_show_in_pdf(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let active = self.active;
        let Some(t) = self.tabs.get_mut(active).and_then(tex_tab) else {
            return;
        };
        let state = t.state.read(cx);
        let cursor = state.cursor();
        let line = state.text().to_string()[..cursor]
            .bytes()
            .filter(|b| *b == b'\n')
            .count() as u32
            + 1;
        let me = t.tex.key.clone();
        let path = t.path.cloned();
        let last = self.last_input.clone();
        // Prefer the document this file was opened from, then this tab, then the others.
        let mut builds: Vec<Build> = vec![];
        for f in &mut self.tabs {
            let Some(t) = tex_tab(f) else { continue };
            let Some(out) = t.tex.preview.as_ref().filter(|o| t.tex.synced && !o.hidden) else {
                continue;
            };
            let key = t.tex.key.clone();
            let input = if key == me {
                None
            } else {
                match (&path, &out.dir) {
                    (Some(p), Some(d)) if p.starts_with(d) => Some(p.clone()),
                    _ => continue,
                }
            };
            let rank = if last
                .as_ref()
                .is_some_and(|(k, p)| *k == key && Some(p) == path.as_ref())
            {
                0
            } else if key == me {
                1
            } else {
                2
            };
            builds.push((rank, key, out.title.clone(), out.dir.clone(), input));
        }
        builds.sort_by_key(|b| b.0);
        cx.spawn_in(w, async move |this, cx| {
            for (_, key, job, dir, input) in builds {
                let k = key.clone();
                let found = client::run(async move {
                    Ok(tex::sync::tex_sync(
                        Services::new(|_, _| {}),
                        k,
                        job,
                        dir,
                        Location::Source { path: input, line },
                    )
                    .await)
                })
                .await
                .ok()
                .flatten();
                let done = this
                    .update_in(cx, |app, w, cx| {
                        if app.tex_index(&me) != Some(app.active) {
                            return true;
                        }
                        let Some(Location::Pdf { page, x, y }) = found else {
                            return false;
                        };
                        let Some(i) = app.tex_index(&key) else {
                            return false;
                        };
                        if i != app.active {
                            app.activate(i, w, cx);
                        }
                        app.tex_reveal(page as usize, x as f32, y as f32, w, cx);
                        true
                    })
                    .unwrap_or(true);
                if done {
                    return;
                }
            }
            let _ = this.update(cx, |app, cx| {
                if let Some(t) = app.tabs.get_mut(app.active).and_then(tex_tab) {
                    t.tex.notice = Some("No SyncTeX match. Compile the main document first.");
                    cx.notify()
                }
            });
        })
        .detach();
    }

    /// Scrolls the preview to a point and marks it for two seconds.
    fn tex_reveal(&mut self, page: usize, x: f32, y: f32, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(self.active).and_then(tex_tab) else {
            return;
        };
        let Some(out) = &t.tex.preview else { return };
        if page == 0 || page > out.picture.count {
            return;
        }
        if *t.mode == SourceMode::Edit {
            *t.mode = SourceMode::Split;
        }
        if let Some(pages) = t.pages.as_mut() {
            pages.reveal(page - 1, y);
        }
        if let Some(out) = &mut t.tex.preview {
            let _ = out.picture.go(page - 1);
        }
        t.tex.mark = Some((page - 1, x, y));
        t.tex.notice = None;
        let key = t.tex.key.clone();
        t.tex.mark_task = Some(cx.spawn_in(w, async move |this, cx| {
            cx.background_executor().timer(MARK_TIME).await;
            let _ = this.update(cx, |app, cx| {
                if let Some(i) = app.tex_index(&key)
                    && let Some(t) = tex_tab(&mut app.tabs[i])
                {
                    t.tex.mark = None;
                    cx.notify()
                }
            });
        }));
        cx.notify()
    }

    /// Asks once which TeX the system has, for Settings and new tabs.
    pub fn tex_look(&mut self, cx: &mut Context<Self>) {
        if self.tex.looking || self.tex.installing.is_some() {
            return;
        }
        self.tex.looking = true;
        cx.spawn(async move |this, cx| {
            let status = client::run(async { Ok(tex::tex_status().await) })
                .await
                .unwrap_or_default();
            let method = if status.installed {
                client::run(async { Ok(tex::tex_uninstall_method().await) })
                    .await
                    .ok()
                    .flatten()
            } else {
                None
            };
            let _ = this.update(cx, |app, cx| {
                app.tex.looking = false;
                app.tex.status = Some(status);
                app.tex.removal = method;
                cx.notify()
            });
        })
        .detach();
    }

    /// The install offer: shows at once and asks which TeX the system has.
    pub fn tex_offer(&mut self, cx: &mut Context<Self>) {
        self.tex.offer = true;
        self.tex.error = None;
        self.menu = TEX_INSTALL.into();
        self.tex_look(cx);
    }

    pub fn tex_close_offer(&mut self) {
        // An install that's under way carries on; Settings shows how it's going.
        self.tex.offer = false;
        if self.menu == TEX_INSTALL {
            self.menu.clear();
        }
    }

    pub fn tex_install(&mut self, variant: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.tex.installing.is_some() {
            return;
        }
        self.tex.installing = Some(Progress::default());
        self.tex.error = None;
        let (send, mut events) = tokio::sync::mpsc::unbounded_channel::<Progress>();
        let services = Services::new(move |event, data| {
            if event != "tex-progress" {
                return;
            }
            let stage = match data["stage"].as_str() {
                Some("verify") => Stage::Verify,
                Some("install") => Stage::Install,
                _ => Stage::Download,
            };
            let _ = send.send(Progress {
                stage,
                received: data["received"].as_u64().unwrap_or(0),
                total: data["total"].as_u64().unwrap_or(0),
            });
        });
        cx.spawn_in(w, async move |this, cx| {
            while let Some(progress) = events.recv().await {
                let _ = this.update(cx, |app, cx| {
                    if app.tex.installing.is_some() {
                        app.tex.installing = Some(progress);
                        cx.notify()
                    }
                });
            }
        })
        .detach();
        let variant = variant.to_owned();
        cx.spawn_in(w, async move |this, cx| {
            let result = client::run(tex::tex_install(services, variant)).await;
            let _ = this.update_in(cx, |app, w, cx| {
                app.tex.installing = None;
                match result {
                    Ok(status) if status.installed => {
                        app.tex.status = Some(status);
                        app.tex_close_offer();
                        // Each LaTeX tab compiles with the new TeX.
                        for i in 0..app.tabs.len() {
                            if tex_tab(&mut app.tabs[i]).is_some() {
                                app.tex_compile(i, true, w, cx);
                            }
                        }
                    }
                    Ok(status) => {
                        app.tex.status = Some(status);
                        app.tex.error = Some(
                            "TeX installed, but Writan can’t find it. Restart Writan and try again."
                                .into(),
                        );
                        app.tex.offer = true;
                        app.menu = TEX_INSTALL.into();
                    }
                    Err(e) => {
                        app.tex.error = Some(e);
                        app.tex.offer = true;
                        app.menu = TEX_INSTALL.into();
                    }
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }

    /// Takes TeX off the computer with what installed it, as main does when LaTeX is turned off.
    pub fn tex_remove(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.tex.removing || self.tex.removal.is_none() {
            return;
        }
        self.tex.removing = true;
        self.tex.error = None;
        cx.spawn_in(w, async move |this, cx| {
            let result = client::run(tex::tex_uninstall(Services::new(|_, _| {}))).await;
            let _ = this.update(cx, |app, cx| {
                app.tex.removing = false;
                match result {
                    Ok(status) => {
                        app.tex.status = Some(status);
                        app.tex.removal = None;
                        if app.menu == TEX_REMOVE {
                            app.menu = "Settings".into();
                        }
                    }
                    Err(e) => app.tex.error = Some(e),
                }
                cx.notify()
            });
        })
        .detach();
    }
}

pub const TEX_INSTALL: &str = "Install TeX";
pub const TEX_REMOVE: &str = "Remove TeX";

fn cancel(executor: &BackgroundExecutor, key: String, id: u64) {
    executor
        .spawn(client::run(async move {
            tex::tex_cancel(key, Some(id)).await;
            Ok(())
        }))
        .detach();
}

fn refresh_outline(tex: &mut Typeset, text: &str) {
    tex.outline = crate::tex_outline::outline(text);
    tex.engine_auto = crate::tex_outline::guess_engine(text);
    tex.engine_picked = crate::tex_outline::picked_engine(text);
}

/// What a finished compile shows: the PDF, the problems in its log, or why there's no PDF.
/// Returns the new PDF.
fn compiled(
    t: &mut TexTab<'_>,
    hash: blake3::Hash,
    pdf: Option<Vec<u8>>,
    file: &std::path::Path,
    log: &str,
    title: String,
    dir: Option<PathBuf>,
) -> Option<Arc<[u8]>> {
    t.tex.last_compiled = Some(hash);
    t.tex.compiled_at = Some(crate::sheet::local_now());
    t.tex.problems = crate::tex_log::parse_log(log, &file.to_string_lossy());
    let errors = t.tex.problems.iter().any(|p| p.severity == Severity::Error);
    // A new document's body is empty, which makes no pages: nothing has gone wrong yet.
    let empty = pdf.is_none() && !errors && log.to_ascii_lowercase().contains("no pages of output");
    if empty {
        // The old PDF goes too, so it isn't shown or saved as this one.
        t.tex.pdf = None;
        if let Some(out) = &mut t.tex.preview {
            out.hidden = true;
        }
    }
    let made = pdf.is_some();
    let mut shown = None;
    match pdf {
        Some(bytes) => {
            let data: Arc<[u8]> = bytes.into();
            match show_pdf(t, data.clone(), title, dir) {
                Ok(()) => {
                    t.tex.empty = None;
                    t.tex.pdf = Some(data.clone());
                    t.tex.synced = true;
                    shown = Some(data);
                }
                Err(e) => t
                    .tex
                    .failures
                    .push(Problem::error(format!("Couldn’t show the PDF: {e}"))),
            }
        }
        None if t.tex.pdf.is_none() => {
            t.tex.empty = Some(if empty {
                "The PDF shows here once there’s something in the document."
            } else {
                "No PDF yet."
            })
        }
        None => {}
    }
    if pdf_missing(made, empty, errors) {
        t.tex.failures.push(Problem::error(
            "TeX didn’t make a PDF, and its log doesn’t say why.",
        ));
    }
    shown
}

fn pdf_missing(made: bool, empty: bool, errors: bool) -> bool {
    !made && !empty && !errors
}

/// Shows a new PDF in the preview, keeping the page, the place on it and the zoom.
fn show_pdf(
    t: &mut TexTab<'_>,
    data: Arc<[u8]>,
    title: String,
    dir: Option<PathBuf>,
) -> anyhow::Result<()> {
    let mut picture = Picture::tab("pdf", data)?;
    let mut top = None;
    if let Some(old) = &t.tex.preview {
        picture.generation = old.picture.generation + 1;
        let page = old.picture.page.min(picture.count.saturating_sub(1));
        picture.go(page)?;
        if !old.hidden {
            top = t.pages.as_ref().map(|p| p.list.logical_scroll_top());
        }
    }
    let pages = t
        .pages
        .get_or_insert_with(|| Box::new(Pages::new(picture.count)));
    let zoom = if t.fit {
        fit_zoom(t.tex.pane.get(), &picture)
    } else {
        t.zoom
    };
    pages.sync(&picture, zoom);
    if let Some(top) = top
        && top.item_ix < picture.count
    {
        pages.list.scroll_to(top);
    }
    t.tex.preview = Some(Output {
        picture,
        title,
        dir,
        hidden: false,
    });
    t.tex.mark = None;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn source_lines_use_utf8_byte_offsets() {
        let text = "β\n中\n";
        assert_eq!(super::line_offset(text, 2), Some(3));
        assert_eq!(super::line_offset(text, 3), Some(text.len()));
        assert_eq!(super::line_offset(text, 4), None);
    }

    #[test]
    fn install_choices_match_main() {
        let choices = super::install_choices();
        if cfg!(target_os = "linux") {
            assert_eq!(choices[0].0, "texlive");
            assert_eq!(choices[1].2, "about 400 MB");
        }
    }
}
