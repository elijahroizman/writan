//! Paired computers have their own namespace. Never pass a peer's path to a
//! local file API, including recovery, history, or Save As.
use super::*;
use std::future::Future;
use writan_services::{
    files,
    remote::{self, client, pair},
};
const JOIN: &str = "Enter the other computer’s code";
const NAME: &str = "Name this computer";

#[derive(Clone)]
pub struct Origin {
    path: String,
    sha256: String,
}
impl File {
    pub fn remote(&self) -> Option<&Origin> {
        match self {
            File::Word(t) => t.remote.as_ref(),
            File::Other(n) => n.remote.as_ref(),
        }
    }
    pub fn remote_mut(&mut self) -> &mut Option<Origin> {
        match self {
            File::Word(t) => &mut t.remote,
            File::Other(n) => &mut n.remote,
        }
    }
}
#[derive(Default)]
pub struct Browser {
    pub entries: Vec<Entry>,
    code: Option<String>,
}
pub struct Entry {
    pub label: String,
    action: Action,
}
#[derive(Clone)]
enum Action {
    Home,
    Computer(String),
    Folder(String, std::sync::Arc<Action>),
    File(String),
    Forget(String),
    Add(Vec<String>),
    Remove(Vec<String>),
    All(bool),
    Rename(String),
    Join(String),
    Offer,
    Stop,
}
impl Entry {
    fn new(label: impl Into<String>, action: Action) -> Self {
        Self {
            label: label.into(),
            action,
        }
    }
}
fn home(status: remote::Status, code: Option<&str>) -> Vec<Entry> {
    let mut rows = vec![Entry::new(
        format!("This computer · {}", status.name),
        Action::Rename(status.name),
    )];
    let shared = if status.all_folders {
        "your home folder".to_owned()
    } else {
        format!("{} selected folders", status.folders.len())
    };
    for machine in status.machines {
        rows.push(Entry::new(
            format!("Open {}…", machine.name),
            Action::Computer(machine.id.clone()),
        ));
        rows.push(Entry::new(
            format!("Forget {}", machine.name),
            Action::Forget(machine.id),
        ));
    }
    if let Some(code) = code {
        rows.push(Entry::new(
            format!("Pairing code {code} · Stop pairing"),
            Action::Stop,
        ));
    } else {
        rows.push(Entry::new("Pair with a code…", Action::Join(shared)));
        rows.push(Entry::new("Show a pairing code", Action::Offer));
    }
    rows.push(Entry::new(
        if status.all_folders {
            "Share selected folders only"
        } else {
            "Share my home folder…"
        },
        Action::All(!status.all_folders),
    ));
    if !status.all_folders {
        for (index, folder) in status.folders.iter().enumerate() {
            let mut next = status.folders.clone();
            next.remove(index);
            rows.push(Entry::new(
                format!("Stop sharing {folder}"),
                Action::Remove(next),
            ));
        }
    }
    rows.push(Entry::new(
        "Choose a folder to share…",
        Action::Add(status.folders),
    ));
    rows
}
enum ResultView {
    Status(remote::Status),
    List(Vec<Entry>),
    Open(String, String, Vec<u8>, String),
}
fn leaf(name: &str) -> String {
    name.rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .replace([':', '\0'], "_")
}
impl Workspace {
    pub fn show_computers(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.fetch_remote(
            async { Ok(ResultView::Status(remote::remote_status().await)) },
            w,
            cx,
        )
    }
    fn fetch_remote(
        &mut self,
        f: impl Future<Output = Result<ResultView, String>> + Send + 'static,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.status = "Connecting…".into();
        self.busy = true;
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let response = client::run(f).await;
            let _ = this.update_in(cx, |app, w, cx| {
                app.busy = false;
                app.status.clear();
                match response {
                    Ok(ResultView::Status(s)) => {
                        app.computers.entries = home(s, app.computers.code.as_deref());
                        app.menu = "Computers".into()
                    }
                    Ok(ResultView::List(entries)) => {
                        app.computers.entries = entries;
                        app.menu = "Computers".into()
                    }
                    Ok(ResultView::Open(path, name, bytes, sha256)) => {
                        match File::from_bytes(None, &name, Some(bytes.into()), w, cx) {
                            Ok(mut f) => {
                                *f.remote_mut() = Some(Origin { path, sha256 });
                                app.show(f, w, cx);
                                app.status = "On a paired computer".into()
                            }
                            Err(e) => app.status = e.to_string(),
                        }
                    }
                    Err(e) => app.status = e,
                }
                cx.notify();
            });
        })
        .detach()
    }
    pub fn computer_action(&mut self, cmd: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = cmd
            .strip_prefix("Computer action ")
            .and_then(|s| s.parse::<usize>().ok())
            .and_then(|i| self.computers.entries.get(i))
        else {
            return;
        };
        let action = entry.action.clone();
        let label = entry.label.clone();
        match action {
            Action::Home => self.show_computers(w, cx),
            Action::Computer(id) => self.fetch_remote(
                async move {
                    let mut entries = vec![Entry::new("‹ Computers", Action::Home)];
                    for folder in remote::remote_folders(id.clone()).await? {
                        entries.push(Entry::new(
                            folder.name,
                            Action::Folder(
                                folder.path,
                                std::sync::Arc::new(Action::Computer(id.clone())),
                            ),
                        ));
                    }
                    if entries.len() == 1 {
                        return Err("That computer is not sharing any folders.".into());
                    }
                    Ok(ResultView::List(entries))
                },
                w,
                cx,
            ),
            Action::Folder(path, parent) => self.fetch_remote(
                async move {
                    let (id, _) = remote::split(&path).ok_or("Missing computer")?;
                    let back = match parent.as_ref() {
                        Action::Folder(dir, _) => format!("‹ {}", leaf(dir)),
                        _ => "‹ Shared folders".to_string(),
                    };
                    let mut entries = vec![Entry::new(back, parent.as_ref().clone())];
                    let here = std::sync::Arc::new(Action::Folder(path.clone(), parent));
                    for f in files::list_dir(path.clone()).await? {
                        if remote::split(&f.path).is_none_or(|(other, _)| other != id) {
                            continue;
                        }
                        entries.push(if f.is_dir {
                            Entry::new(
                                format!("{}  ›", f.name),
                                Action::Folder(f.path, here.clone()),
                            )
                        } else {
                            Entry::new(f.name, Action::File(f.path))
                        });
                    }
                    Ok(ResultView::List(entries))
                },
                w,
                cx,
            ),
            Action::File(path) => {
                if let Some(i) = self
                    .tabs
                    .iter()
                    .position(|t| t.remote().is_some_and(|r| r.path == path))
                {
                    return self.activate(i, w, cx);
                }
                self.fetch_remote(
                    async move {
                        let (id, p) = remote::split(&path).ok_or("Missing computer")?;
                        let name = leaf(p);
                        let bytes = client::read(id.into(), p.into()).await?;
                        let digest = writan_history::sha256_hex(&bytes);
                        Ok(ResultView::Open(path, name, bytes, digest))
                    },
                    w,
                    cx,
                )
            }
            Action::Add(mut paths) => {
                let prompt = cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: true,
                    prompt: Some("Share with paired computers".into()),
                });
                cx.spawn_in(w, async move |this, cx| {
                    if let Ok(Ok(Some(folders))) = prompt.await
                        && !folders.is_empty()
                    {
                        paths.extend(folders.iter().map(|p| p.display().to_string()));
                        let _ = this.update_in(cx, |app, w, cx| {
                            app.fetch_remote(
                                async move {
                                    remote::remote_set_folders(paths)
                                        .await
                                        .map(ResultView::Status)
                                },
                                w,
                                cx,
                            )
                        });
                    }
                })
                .detach()
            }
            Action::Forget(_) | Action::All(_) | Action::Remove(_) => {
                let prompt = crate::prompt::ask(
                    crate::prompt::Ask::confirm(
                        format!("{label}?"),
                        Some(
                            "Paired computers can read and change files in the folders you share.",
                        ),
                        "Continue",
                        false,
                    ),
                    w,
                    cx,
                );
                cx.spawn_in(w, async move |this, cx| {
                    if prompt.await == 1 {
                        let _ = this.update_in(cx, |app, w, cx| {
                            app.fetch_remote(
                                async move {
                                    match action {
                                        Action::Forget(id) => remote::remote_forget(id).await,
                                        Action::All(on) => remote::remote_share_all(on).await,
                                        Action::Remove(paths) => {
                                            remote::remote_set_folders(paths).await
                                        }
                                        _ => unreachable!(),
                                    }
                                    .map(ResultView::Status)
                                },
                                w,
                                cx,
                            )
                        });
                    }
                })
                .detach()
            }
            Action::Rename(name) => self.computer_dialog(NAME, name, w, cx),
            Action::Join(scope) => {
                let prompt = crate::prompt::ask(
                    crate::prompt::Ask::confirm(
                        "Pair with another computer?",
                        Some(&format!(
                            "The other computer will be able to read and edit files in {scope}. Only pair with computers you trust."
                        )),
                        "Enter code",
                        false,
                    ),
                    w,
                    cx,
                );
                cx.spawn_in(w, async move |this, cx| {
                    if prompt.await == 1 {
                        let _ = this.update_in(cx, |app, w, cx| {
                            app.computer_dialog(JOIN, String::new(), w, cx)
                        });
                    }
                })
                .detach()
            }
            Action::Offer => self.offer_code(w, cx),
            Action::Stop => {
                pair::remote_pair_stop();
                self.computers.code = None;
                self.show_computers(w, cx)
            }
        }
    }
    fn computer_dialog(
        &mut self,
        name: &str,
        value: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(w, cx).default_value(value));
        input.focus_handle(cx).focus(w, cx);
        self.dialog = Some((name.into(), input, None));
        cx.notify();
    }
    pub fn apply_computer_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((name, input, _)) = &self.dialog else {
            return false;
        };
        if !matches!(name.as_str(), NAME | JOIN) {
            return false;
        }
        let joining = name == JOIN;
        let value = input.read(cx).value().trim().to_string();
        self.dialog = None;
        self.focus_editor(w, cx);
        self.fetch_remote(
            async move {
                if joining {
                    pair::remote_pair_join(Some(value), None).await?;
                    Ok(ResultView::Status(remote::remote_status().await))
                } else {
                    remote::remote_set_name(value).await.map(ResultView::Status)
                }
            },
            w,
            cx,
        );
        true
    }
    fn offer_code(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (send, mut requests) = tokio::sync::mpsc::unbounded_channel();
        self.busy = true;
        self.status = "Requesting a pairing code…".into();
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let result = client::run(pair::remote_pair_show(send)).await;
            let ok = result.is_ok();
            let updated = this.update_in(cx, |app,w,cx| {
                app.busy = false;
                match result {
                    Ok(code) => {
                        app.computers.code = Some(code.code);
                        app.show_computers(w,cx);
                    }
                    Err(e) => app.status = e,
                }
                cx.notify()
            });
            if updated.is_err() {
                pair::remote_pair_stop();
                return;
            }
            if !ok { return }
            while let Some(event) = requests.recv().await {
                match event["type"].as_str() {
                    Some("request") => {
                        let Some(request) = event["request"].as_str() else { continue };
                        let name = event["name"].as_str().unwrap_or("New computer");
                        let Ok(status) = client::run(async { Ok(remote::remote_status().await) }).await else {
                            pair::remote_pair_answer(request.into(), false);
                            continue;
                        };
                        let scope = if status.all_folders { "your home folder".into() }
                            else { format!("{} selected folders", status.folders.len()) };
                        let detail = format!("This computer will be able to read and edit files in {scope}. Only allow computers you trust.");
                        let prompt = this.update_in(cx, |_,w,cx| {
                            let ask = crate::prompt::Ask::warning(format!("Pair with {name}?"))
                                .message(detail.clone())
                                .cancel("Decline")
                                .primary("Pair");
                            crate::prompt::ask(ask, w, cx)
                        });
                        let allow = match prompt {
                            Ok(p) => p.await == 1,
                            Err(_) => false,
                        };
                        pair::remote_pair_answer(request.into(), allow);
                    }
                    Some("paired") => {
                        let _ = this.update_in(cx, |app,w,cx| {
                            app.computers.code = None;
                            app.show_computers(w,cx);
                        });
                        break;
                    }
                    Some("error") => {
                        let _ = this.update(cx, |app,cx| {
                            app.status = event["message"].as_str().unwrap_or("Pairing failed").into();
                            cx.notify()
                        });
                    }
                    _ => {}
                }
            }
        }).detach()
    }
    pub fn save_remote(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let file = &mut self.tabs[self.active];
        let Some(origin) = file.remote().cloned() else {
            return;
        };
        let Some((id, path)) = remote::split(&origin.path) else {
            return;
        };
        let Ok(bytes) = file.bytes(cx).map_err(|e| self.status = e.to_string()) else {
            cx.notify();
            return;
        };
        let revision = file.revision(cx);
        let save = client::write(id.into(), path.into(), bytes, Some(origin.sha256), false);
        self.status = "Saving on the paired computer…".into();
        self.busy = true;
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let result = client::run(save).await;
            let _ = this.update_in(cx, |app, _, cx| {
                app.busy = false;
                if let Some(file) = app
                    .tabs
                    .iter_mut()
                    .find(|t| t.remote().is_some_and(|r| r.path == origin.path))
                {
                    match result {
                        Err(e) => app.status = format!("Save failed · {e}"),
                        Ok(hash) => {
                            file.remote_mut().as_mut().unwrap().sha256 = hash;
                            if file.revision(cx) == revision {
                                match file {
                                    File::Word(t) => t.doc.mark_saved(),
                                    File::Other(n) => n.mark_saved(cx),
                                }
                                app.status = match file.clear_snapshot() {
                                    Ok(()) => "Saved on the paired computer".into(),
                                    Err(e) => format!("Saved · {e}"),
                                };
                            } else {
                                app.status =
                                    "Saved the earlier revision. New edits are still unsaved."
                                        .into()
                            }
                        }
                    }
                }
                cx.notify()
            });
        })
        .detach()
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn peer_paths_are_never_local_destinations() {
        assert_eq!(super::leaf("C:\\Users\\test\\File.docx"), "File.docx");
        assert_eq!(super::leaf("/home/user/test.xlsx"), "test.xlsx");
        assert_eq!(super::leaf("../foo:bar.md"), "foo_bar.md");
    }
}

/// The paired computer a tab's file is on, if it came from one.
pub fn machine_of(f: &File) -> Option<String> {
    let origin = f.remote()?;
    remote::split(&origin.path).map(|(id, _)| id.to_owned())
}
