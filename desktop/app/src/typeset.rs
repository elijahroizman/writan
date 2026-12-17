use super::*;
use crate::{file::PictureImage, picture::Picture};
use gpui_component::input::EditorState;
use std::{cell::Cell, rc::Rc, sync::Arc};
use writan_services::{
    Services,
    remote::client,
    tex::{self, sync::Location},
};

pub struct Typeset {
    pub engine: &'static str,
    key: String,
    executor: BackgroundExecutor,
    built: bool,
    pub preview: Option<Output>,
    pub log: String,
    pub show_log: bool,
    pub visible: bool,
}
pub struct Output {
    pub page: Picture<PictureImage>,
    data: Arc<[u8]>,
    source: blake3::Hash,
    title: String,
    dir: Option<PathBuf>,
    pub bounds: Rc<Cell<Bounds<Pixels>>>,
    pub mark: Option<(f32, f32)>,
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
    pub fn new(state: &Entity<EditorState>, cx: &mut Context<Workspace>) -> Self {
        let key = format!("{}-{}", std::process::id(), state.entity_id().as_u64());
        Self {
            executor: cx.background_executor().clone(),
            built: false,
            key,
            engine: "pdflatex",
            preview: None,
            log: String::new(),
            show_log: false,
            visible: false,
        }
    }
}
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
impl Workspace {
    fn typeset(&mut self) -> Option<(&Entity<EditorState>, &mut Typeset)> {
        let n = self.tabs.get_mut(self.active)?.native()?;
        let Model::Source {
            state,
            typeset: Some(tex),
            ..
        } = &mut n.model
        else {
            return None;
        };
        Some((state, tex))
    }
    pub fn tex_command(&mut self, cmd: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some((editor, tex)) = self.typeset() else {
            return;
        };
        match cmd {
            "TeX engine" => {
                tex.engine = match tex.engine {
                    "pdflatex" => "xelatex",
                    "xelatex" => "lualatex",
                    _ => "pdflatex",
                }
            }
            "TeX log" => {
                tex.show_log = !tex.show_log;
                tex.visible = true;
            }
            "TeX preview" => {
                tex.visible = !tex.visible;
                tex.show_log = false;
            }
            "TeX locate" => {
                let input = editor.read(cx);
                let value = input.value();
                let line = value[..input.cursor()]
                    .bytes()
                    .filter(|b| *b == b'\n')
                    .count()
                    + 1;
                self.tex_jump(
                    Location::Source {
                        path: None,
                        line: line as u32,
                    },
                    w,
                    cx,
                );
            }
            "TeX open" => {
                if let Some(out) = &tex.preview {
                    let tab = File::from_bytes(
                        None,
                        &format!("{}.pdf", out.title),
                        Some(out.data.clone()),
                        w,
                        cx,
                    );
                    match tab {
                        Ok(tab) => self.show(tab, w, cx),
                        Err(e) => self.status = e.to_string(),
                    }
                }
            }
            "TeX next" | "TeX previous" => {
                if let Some(out) = &mut tex.preview {
                    let i = out.page.page;
                    if let Err(e) = out.page.go(if cmd == "TeX next" {
                        i + 1
                    } else {
                        i.saturating_sub(1)
                    }) {
                        self.status = e.to_string()
                    } else {
                        out.mark = None;
                    }
                }
            }
            _ => {}
        }
        cx.notify()
    }
    pub fn tex_jump(&mut self, query: Location, w: &mut Window, cx: &mut Context<Self>) {
        let Some((state, tex)) = self.typeset() else {
            return;
        };
        let Some(out) = &tex.preview else { return };
        if blake3::hash(state.read(cx).value().as_bytes()) != out.source {
            self.status = "Compile again to update source positions".into();
            cx.notify();
            return;
        }
        let (generation, dir, key, job) = (
            out.page.generation,
            out.dir.clone(),
            tex.key.clone(),
            out.title.clone(),
        );

        cx.spawn_in(w, async move |this, cx| {
            let result = client::run(async move {
                Ok(tex::sync::tex_sync(Services::new(|_, _| {}), key, job, dir, query).await)
            })
            .await;
            let _ = this.update_in(cx, |app, w, cx| {
                let Some((state, tex)) = app.typeset() else {
                    return;
                };
                let Some(out) = &mut tex.preview else { return };
                if out.page.generation != generation
                    || blake3::hash(state.read(cx).value().as_bytes()) != out.source
                {
                    return;
                }
                match result {
                    Ok(Some(Location::Pdf { page, x, y }))
                        if page > 0 && page as usize <= out.page.count =>
                    {
                        if let Err(e) = out.page.go(page as usize - 1) {
                            app.status = e.to_string()
                        } else {
                            out.mark = Some((x as f32, y as f32));
                            tex.visible = true;
                            tex.show_log = false;
                        }
                    }
                    Ok(Some(Location::Source { path, line })) => {
                        if let Some(path) = path {
                            app.open(vec![path.clone()], w, cx);
                            if app.tabs.get(app.active).and_then(File::path) != Some(&path) {
                                return;
                            }
                        }
                        if let Some(File::Other(n)) = app.tabs.get(app.active)
                            && let Model::Source { state, .. } = &n.model
                            && let Some(i) = line_offset(&state.read(cx).value(), line)
                        {
                            state.update(cx, |e, cx| e.set_selected_range(i..i, cx));
                            state.focus_handle(cx).focus(w, cx);
                        }
                    }
                    _ => app.status = "No matching SyncTeX position".into(),
                }
                cx.notify()
            });
        })
        .detach();
    }
    pub fn compile_tex(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let title = tab.title();
        let dir = tab.path().and_then(|p| p.parent()).map(|p| p.to_owned());
        let Some((state, tex)) = self.typeset() else {
            return;
        };
        tex.built = true;
        let source = state.read(cx).value().to_string();
        let hash = blake3::hash(source.as_bytes());
        let (key, engine) = (tex.key.clone(), tex.engine.to_owned());
        self.busy = true;
        self.status = "Compiling…".into();
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let build = tex::tex_compile(
                Services::new(|_, _| {}),
                key.clone(),
                source,
                dir.as_ref().map(|p| p.to_string_lossy().into_owned()),
                engine,
                title.clone(),
                None,
            );
            let result = client::run(build).await;
            let _ = this.update_in(cx, |app, _, cx| {
                app.busy = false;
                app.status.clear();
                if let Some((_, tex)) = app.typeset()
                    && tex.key == key
                {
                    tex.visible = true;
                    tex.show_log = true;
                    tex.preview = None;
                    match result {
                        Ok((pdf, _, log)) => {
                            tex.log = log;
                            if let Some(bytes) = pdf {
                                let data: Arc<[u8]> = bytes.into();
                                match Picture::open("pdf", data.clone()) {
                                    Ok(page) => {
                                        tex.preview = Some(Output {
                                            page,
                                            data,
                                            source: hash,
                                            title,
                                            dir,
                                            bounds: Default::default(),
                                            mark: None,
                                        });
                                        tex.show_log = false;
                                    }
                                    Err(e) => tex.log.push_str(&format!("\n{e}")),
                                }
                            }
                        }
                        Err(e) => tex.log = e,
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }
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
}
