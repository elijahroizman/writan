// Settings › Other computers, as main's ComputersSettings.tsx: what this computer lets paired
// computers open (all folders in the home folder, or chosen ones), and pairing with another
// computer by a code, a computer on the tailnet, or `writan pair` on a server.
use super::settings::{Variant, btn, on, row_of, section, segmented};
use super::*;
use gpui_component::input::InputEvent;
use writan_services::remote::{self, client, pair};

#[derive(Default)]
pub struct ComputersPage {
    status: Option<remote::Status>,
    /// The name field while it's being edited.
    name: Option<(Entity<InputState>, Subscription)>,
    pub adding: Option<Pairing>,
    seen: std::cell::Cell<Option<std::time::Instant>>,
}

/// The Add a computer dialog: this computer's code, someone else's code, or a computer on the
/// tailnet.
pub struct Pairing {
    code: Option<String>,
    asks: Vec<(String, String)>,
    typed: Entity<InputState>,
    offers: Vec<(String, String)>,
    busy: bool,
    paired: Option<String>,
    error: Option<String>,
    /// Goes up when the dialog closes, so what an earlier one started lets go.
    generation: u64,
    _enter: Subscription,
}

fn tildify(path: &str) -> String {
    match std::env::home_dir().map(|h| h.display().to_string()) {
        Some(home) if !home.is_empty() && path.starts_with(&home) => {
            format!("~{}", &path[home.len()..])
        }
        _ => path.to_owned(),
    }
}

impl Workspace {
    fn load_computers(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let status =
                client::run(async { Ok::<_, String>(remote::remote_status().await) }).await;
            let _ = this.update(cx, |app, cx| {
                if let Ok(s) = status {
                    app.panels.computers_page.status = Some(s);
                }
                cx.notify()
            });
        })
        .detach();
    }
    /// Runs a change to what this computer shares; its answer is the new status.
    fn change_computers(
        &mut self,
        what: impl Into<String>,
        job: impl std::future::Future<Output = Result<remote::Status, String>> + Send + 'static,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let what = what.into();
        cx.spawn_in(w, async move |this, cx| {
            let r = client::run(job).await;
            let _ = this.update_in(cx, |app, w, cx| {
                match r {
                    Ok(s) => app.panels.computers_page.status = Some(s),
                    Err(e) => {
                        let ask = crate::prompt::Ask::error(what).message(e).cancel("OK");
                        app.ask(ask, w, cx, |_, _, _, _| {});
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }
    fn edit_computer_name(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let now = self
            .panels
            .computers_page
            .status
            .as_ref()
            .map(|s| s.name.clone())
            .unwrap_or_default();
        let input = cx.new(|cx| InputState::new(w, cx).default_value(now));
        let sub = cx.subscribe_in(&input, w, |app, _, e: &InputEvent, w, cx| match e {
            InputEvent::PressEnter { .. } | InputEvent::Blur => app.save_computer_name(w, cx),
            _ => {}
        });
        input.focus_handle(cx).focus(w, cx);
        self.panels.computers_page.name = Some((input, sub));
    }
    fn save_computer_name(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((input, _)) = self.panels.computers_page.name.take() else {
            return;
        };
        let next = input.read(cx).value().trim().to_owned();
        let was = self
            .panels
            .computers_page
            .status
            .as_ref()
            .map(|s| s.name.clone());
        if !next.is_empty() && Some(&next) != was.as_ref() {
            self.change_computers(
                "Couldn’t rename this computer",
                remote::remote_set_name(next),
                w,
                cx,
            );
        }
        cx.notify()
    }
    fn add_shared_folder(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let folders = self
            .panels
            .computers_page
            .status
            .as_ref()
            .map(|s| s.folders.clone())
            .unwrap_or_default();
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(w, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = prompt.await
                && let Some(path) = paths.first().map(|p| p.display().to_string())
                && !folders.contains(&path)
            {
                let mut next = folders;
                next.push(path);
                let _ = this.update_in(cx, |app, w, cx| {
                    app.change_computers(
                        "Couldn’t change the folders",
                        remote::remote_set_folders(next),
                        w,
                        cx,
                    )
                });
            }
        })
        .detach();
    }

    pub fn settings_computers(&self, cx: &Context<Self>) -> Div {
        let page = &self.panels.computers_page;
        let fresh = page
            .seen
            .get()
            .is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(2));
        page.seen.set(Some(std::time::Instant::now()));
        if fresh {
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |app, cx| app.load_computers(cx));
            })
            .detach();
        }
        let Some(status) = &page.status else {
            return div().text_color(tc().fg_muted).child("Loading…");
        };
        let all = status.all_folders;
        let mut rows = vec![];
        let name_control = match &page.name {
            Some((input, _)) => div()
                .w(px(220.))
                .child(Input::new(input))
                .into_any_element(),
            None => btn(
                "computer-name",
                status.name.clone(),
                Variant::Plain,
                true,
                cx,
                on(|app, w, cx| app.edit_computer_name(w, cx)),
            )
            .into_any_element(),
        };
        rows.push(row_of("Name", None, Some(name_control)));
        rows.push(row_of(
            "Share",
            None,
            Some(
                segmented(
                    "computers-share",
                    &[("All folders", None), ("Chosen folders", None)],
                    if all { 0 } else { 1 },
                    true,
                    cx,
                    |app, i, w, cx| {
                        app.change_computers(
                            "Couldn’t change the folders",
                            remote::remote_share_all(i == 0),
                            w,
                            cx,
                        )
                    },
                )
                .into_any_element(),
            ),
        ));
        if !all {
            if status.folders.is_empty() {
                rows.push(row_of(
                    "No folders yet",
                    Some("Add one to share it.".into()),
                    None,
                ));
            }
            for (i, f) in status.folders.iter().enumerate() {
                let folders = status.folders.clone();
                let f2 = f.clone();
                rows.push(row_of(
                    tildify(f),
                    None,
                    Some(
                        div()
                            .id(("unshare", i))
                            .role(Role::Button)
                            .aria_label("Stop sharing this folder")
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(tc().hover))
                            .child(icon("X").size(px(14.)))
                            .tooltip(|w, cx| {
                                gpui_component::tooltip::Tooltip::new("Stop sharing this folder")
                                    .build(w, cx)
                            })
                            .on_click(cx.listener(move |app, _, w, cx| {
                                let next: Vec<String> =
                                    folders.iter().filter(|x| **x != f2).cloned().collect();
                                app.change_computers(
                                    "Couldn’t change the folders",
                                    remote::remote_set_folders(next),
                                    w,
                                    cx,
                                )
                            }))
                            .into_any_element(),
                    ),
                ));
            }
        }
        let hint = if all {
            "Computers you pair with can open every folder in your home folder, except hidden ones."
        } else {
            "Computers you pair with can open these folders."
        };
        let add = (!all).then(|| {
            div().child(btn(
                "add-folder",
                "Add folder…",
                Variant::Quiet,
                true,
                cx,
                on(|app, w, cx| app.add_shared_folder(w, cx)),
            ))
        });
        let mut machines = vec![];
        for m in &status.machines {
            let (id, name) = (m.id.clone(), m.name.clone());
            machines.push(row_of(
                m.name.clone(),
                None,
                Some(
                    btn(
                        SharedString::from(format!("forget-{}", m.id)),
                        "Forget",
                        Variant::Quiet,
                        true,
                        cx,
                        on(move |app, w, cx| {
                            app.change_computers(
                                format!("Couldn’t forget {name}"),
                                remote::remote_forget(id.clone()),
                                w,
                                cx,
                            )
                        }),
                    )
                    .into_any_element(),
                ),
            ));
        }
        if machines.is_empty() {
            machines.push(row_of(
                "No computers yet",
                Some("Pair one to open its files here.".into()),
                None,
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .child(section("This computer", Some(hint.into()), add, rows))
            .child(section(
                "Computers",
                None,
                Some(div().child(btn(
                    "add-computer",
                    "Add a computer",
                    Variant::Quiet,
                    true,
                    cx,
                    on(|app, w, cx| app.open_pairing(w, cx)),
                ))),
                machines,
            ))
    }

    fn open_pairing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let typed = cx.new(|cx| InputState::new(w, cx).placeholder("123 456"));
        let enter = cx.subscribe_in(&typed, w, |app, _, e: &InputEvent, w, cx| {
            if let InputEvent::PressEnter { .. } = e {
                app.pair_with_code(w, cx)
            }
        });
        typed.focus_handle(cx).focus(w, cx);
        let generation = self
            .panels
            .computers_page
            .adding
            .as_ref()
            .map_or(0, |p| p.generation)
            + 1;
        self.panels.computers_page.adding = Some(Pairing {
            code: None,
            asks: vec![],
            typed,
            offers: vec![],
            busy: false,
            paired: None,
            error: None,
            generation,
            _enter: enter,
        });
        let (send, mut events) = tokio::sync::mpsc::unbounded_channel::<serde_json::Value>();
        let current = move |app: &Workspace| {
            app.panels
                .computers_page
                .adding
                .as_ref()
                .is_some_and(|p| p.generation == generation)
        };
        cx.spawn_in(w, async move |this, cx| {
            let shown = client::run(pair::remote_pair_show(send)).await;
            let _ = this.update(cx, |app, cx| {
                if !current(app) {
                    return;
                }
                let p = app.panels.computers_page.adding.as_mut().unwrap();
                match shown {
                    Ok(s) => p.code = Some(s.code),
                    Err(e) => p.error = Some(e),
                }
                cx.notify()
            });
            while let Some(e) = events.recv().await {
                let ok = this.update(cx, |app, cx| {
                    if !current(app) {
                        return false;
                    }
                    let p = app.panels.computers_page.adding.as_mut().unwrap();
                    match e["type"].as_str() {
                        Some("request") => {
                            if let Some(r) = e["request"].as_str() {
                                p.asks.retain(|(x, _)| x != r);
                                p.asks.push((
                                    r.into(),
                                    e["name"].as_str().unwrap_or("A computer").into(),
                                ));
                            }
                        }
                        Some("paired") => {
                            p.paired =
                                Some(e["machine"]["name"].as_str().unwrap_or("a computer").into())
                        }
                        _ => p.error = e["message"].as_str().map(str::to_owned),
                    }
                    cx.notify();
                    true
                });
                if !matches!(ok, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        // Writans on the tailnet that show a code too: pairing with one needs no typing.
        cx.spawn(async move |this, cx| {
            loop {
                let offers =
                    client::run(async { Ok::<_, String>(pair::remote_tailnet_offers().await) })
                        .await
                        .unwrap_or_default();
                let offers: Vec<(String, String)> = offers
                    .into_iter()
                    .filter_map(|o| {
                        let v = serde_json::to_value(o).ok()?;
                        Some((
                            v["name"].as_str()?.to_owned(),
                            v["invite"].as_str()?.to_owned(),
                        ))
                    })
                    .collect();
                let go_on = this.update(cx, |app, cx| {
                    if !current(app) {
                        return false;
                    }
                    app.panels.computers_page.adding.as_mut().unwrap().offers = offers;
                    cx.notify();
                    true
                });
                if !matches!(go_on, Ok(true)) {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(3))
                    .await;
            }
        })
        .detach();
    }
    pub fn close_pairing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.panels.computers_page.adding.take().is_some() {
            pair::remote_pair_stop();
        }
        self.load_computers(cx);
        self.focus_editor(w, cx);
        cx.notify()
    }
    fn pair_with_code(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.panels.computers_page.adding.as_ref() else {
            return;
        };
        let digits: String = p
            .typed
            .read(cx)
            .value()
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        if digits.len() == 6 {
            self.join_pairing(Some(digits), None, w, cx)
        }
    }
    fn join_pairing(
        &mut self,
        code: Option<String>,
        invite: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.panels.computers_page.adding.as_mut() else {
            return;
        };
        if p.busy {
            return;
        }
        p.busy = true;
        p.error = None;
        let generation = p.generation;
        cx.spawn_in(w, async move |this, cx| {
            let r = client::run(pair::remote_pair_join(code, invite)).await;
            let _ = this.update(cx, |app, cx| {
                if let Some(p) = app
                    .panels
                    .computers_page
                    .adding
                    .as_mut()
                    .filter(|p| p.generation == generation)
                {
                    p.busy = false;
                    match r {
                        Ok(m) => p.paired = Some(m.name),
                        Err(e) => p.error = Some(e),
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }

    /// The Add a computer dialog, over the window.
    pub fn pairing_layer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let p = self.panels.computers_page.adding.as_ref()?;
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .w(px(400.))
            .p(px(18.))
            .rounded(px(12.))
            .bg(tc().raised)
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(match &p.paired {
                        Some(n) => format!("Paired with {n}"),
                        None => "Add a computer".into(),
                    }),
            );
        if p.paired.is_none() {
            body = body.child(
                div()
                    .text_size(px(12.))
                    .text_color(tc().fg_muted)
                    .child("Enter this code on the other computer, or its code here."),
            );
            let code = match &p.code {
                Some(c) => div()
                    .text_size(px(28.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(format!("{} {}", &c[..3.min(c.len())], &c[3.min(c.len())..])),
                None => div().text_color(tc().fg_faint).child("Getting a code…"),
            };
            body = body.child(code);
            if let Some(c) = &p.code {
                body = body.child(
                    div()
                        .text_size(px(12.))
                        .text_color(tc().fg_faint)
                        .child(format!("On a server, run writan pair {c}")),
                );
            }
            for (request, name) in &p.asks {
                let (deny, allow) = (request.clone(), request.clone());
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .p(px(6.))
                        .rounded(px(7.))
                        .bg(tc().hover)
                        .child(div().flex_1().child(format!("{name} wants to pair")))
                        .child(btn(
                            SharedString::from(format!("deny-{request}")),
                            "Deny",
                            Variant::Quiet,
                            true,
                            cx,
                            on(move |app, _, cx| {
                                pair::remote_pair_answer(deny.clone(), false);
                                if let Some(p) = app.panels.computers_page.adding.as_mut() {
                                    p.asks.retain(|(x, _)| *x != deny);
                                }
                                cx.notify()
                            }),
                        ))
                        .child(btn(
                            SharedString::from(format!("allow-{request}")),
                            "Allow",
                            Variant::Primary,
                            true,
                            cx,
                            on(move |app, _, cx| {
                                pair::remote_pair_answer(allow.clone(), true);
                                if let Some(p) = app.panels.computers_page.adding.as_mut() {
                                    p.asks.retain(|(x, _)| *x != allow);
                                }
                                cx.notify()
                            }),
                        )),
                );
            }
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(tc().fg_muted)
                            .child("Enter a code"),
                    )
                    .child(Input::new(&p.typed)),
            );
            for (name, invite) in &p.offers {
                let invite = invite.clone();
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .p(px(6.))
                        .rounded(px(7.))
                        .bg(tc().hover)
                        .child(div().flex_1().child(format!("{name} on your tailnet")))
                        .child(btn(
                            SharedString::from(format!("pair-{name}")),
                            "Pair",
                            Variant::Plain,
                            !p.busy,
                            cx,
                            on(move |app, w, cx| {
                                app.join_pairing(None, Some(invite.clone()), w, cx)
                            }),
                        )),
                );
            }
            if let Some(e) = &p.error {
                body = body.child(
                    div()
                        .text_size(px(12.))
                        .text_color(tc().danger)
                        .child(e.clone()),
                );
            }
        }
        let digits = p
            .typed
            .read(cx)
            .value()
            .chars()
            .filter(char::is_ascii_digit)
            .count();
        let mut actions = div().flex().justify_end().gap(px(8.)).child(btn(
            "pair-close",
            if p.paired.is_some() { "Done" } else { "Cancel" },
            Variant::Plain,
            true,
            cx,
            on(|app, w, cx| app.close_pairing(w, cx)),
        ));
        if p.paired.is_none() {
            actions = actions.child(btn(
                "pair-go",
                if p.busy { "Pairing…" } else { "Pair" },
                Variant::Primary,
                !p.busy && digits == 6,
                cx,
                on(|app, w, cx| app.pair_with_code(w, cx)),
            ));
        }
        body = body.child(actions);
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(80.))
                .bg(tc().scrim)
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, w, cx| app.close_pairing(w, cx)),
                )
                .on_key_down(cx.listener(|app, e: &KeyDownEvent, w, cx| {
                    if e.keystroke.key == "escape" {
                        cx.stop_propagation();
                        app.close_pairing(w, cx)
                    }
                }))
                .child(body)
                .into_any_element(),
        )
    }
}
