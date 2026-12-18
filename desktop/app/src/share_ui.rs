//! Sharing's look, as main's `Share.tsx`, `ShareButton.tsx`, `Arrivals.tsx`, `LostChanges.tsx`,
//! `cursors.tsx` (`PeerAvatar`), `AgentChatPanel.tsx` and App.tsx's `SharingEnded`: the title
//! bar's Share button and faces, the Share panel under it, the Join dialog, the notes in the top
//! right corner, the bar over a document someone stopped sharing, and the agents' chat.
use super::agents::{self, Agent};
use super::*;
use gpui_component::input::InputEvent;

/// Lucide icons sharing uses that the rest of the app doesn't.
pub fn glyph(name: &str) -> Svg {
    let body = match name {
        "RefreshCw" => {
            r#"<path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/>"#
        }
        "Link2" => {
            r#"<path d="M9 17H7A5 5 0 0 1 7 7h2"/><path d="M15 7h2a5 5 0 1 1 0 10h-2"/><line x1="8" x2="16" y1="12" y2="12"/>"#
        }
        "LogIn" => {
            r#"<path d="M15 3h4a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2h-4"/><polyline points="10 17 15 12 10 7"/><line x1="15" x2="3" y1="12" y2="12"/>"#
        }
        "LogOut" => {
            r#"<path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"/><polyline points="16 17 21 12 16 7"/><line x1="21" x2="9" y1="12" y2="12"/>"#
        }
        "CircleStop" => {
            r#"<circle cx="12" cy="12" r="10"/><rect x="9" y="9" width="6" height="6" rx="1"/>"#
        }
        "Bot" => {
            r#"<path d="M12 8V4H8"/><rect width="16" height="12" x="4" y="8" rx="2"/><path d="M2 14h2"/><path d="M20 14h2"/><path d="M15 13v2"/><path d="M9 13v2"/>"#
        }
        "MessagesSquare" => {
            r#"<path d="M14 9a2 2 0 0 1-2 2H6l-4 4V4a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2z"/><path d="M18 9h2a2 2 0 0 1 2 2v11l-4-4h-6a2 2 0 0 1-2-2v-1"/>"#
        }
        "SquareFill" => r#"<rect x="5" y="5" width="14" height="14" rx="2" fill="black"/>"#,
        _ => return crate::icons::icon(name),
    };
    svg()
        .data(
            format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#)
                .as_bytes(),
        )
        .size(px(15.))
        .text_color(tc().fg_muted)
}

fn row() -> Div {
    div().flex().flex_row().items_center()
}
fn col() -> Div {
    div().flex().flex_col()
}

/// A text button of main's `Button`: plain, primary or quiet.
#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Plain,
    Primary,
    Quiet,
}
pub fn text_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    look: Look,
    disabled: bool,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let b = row()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .h(px(28.))
        .px(px(11.))
        .gap(px(6.))
        .rounded(px(7.))
        .justify_center()
        .flex_none()
        .child(label);
    let b = match look {
        Look::Primary => b.bg(tc().accent).text_color(tc().accent_fg),
        Look::Plain => b.bg(tc().field).text_color(tc().fg),
        Look::Quiet => b.text_color(tc().fg_muted),
    };
    if disabled {
        b.opacity(0.5)
    } else {
        b.cursor_pointer().hover(move |s| match look {
            Look::Primary => s.opacity(0.9),
            _ => s.bg(tc().hover).text_color(tc().fg),
        })
    }
}
fn icon_button(id: impl Into<ElementId>, icon: Svg) -> Stateful<Div> {
    row()
        .id(id)
        .size(px(26.))
        .rounded(px(6.))
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(tc().hover))
        .child(icon.size(px(14.)))
}

/// Someone's picture: their initial in their color, or an agent's logo with a ring in its color
/// (main's `PeerAvatar`).
pub fn avatar(peer: &Peer, size: f32) -> Div {
    let base = div()
        .size(px(size))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center();
    if let Some(agent) = peer.agent.as_deref() {
        let ring = base
            .border_2()
            .border_color(rgb(peer.color))
            .bg(rgb(0xffffff));
        return match agents::known(agent) {
            Some(a) => ring.child(agents::logo(a, size - 6.)),
            None => ring.child(
                glyph("Bot")
                    .size(px(size * 0.6))
                    .text_color(rgb(peer.color)),
            ),
        };
    }
    let initial = peer
        .shown_name()
        .trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".into());
    base.bg(rgb(peer.color))
        .text_color(rgb(0xffffff))
        .text_size(px(size * 0.5))
        .font_weight(FontWeight::SEMIBOLD)
        .child(initial)
}

/// The Share panel's own state, while it's open.
pub struct Panel {
    pub name: Entity<InputState>,
    pub busy: bool,
    pub error: Option<String>,
    pub renewing: bool,
    pub copied: Option<&'static str>,
    _enter: Subscription,
}

/// The Join dialog's state.
pub struct JoinDialog {
    pub code: Entity<InputState>,
    pub name: Entity<InputState>,
    pub busy: bool,
    pub error: Option<String>,
    pub attempt: u32,
    _enter: [Subscription; 2],
}

/// Where the panel's right edge sits, under the Share button.
fn panel_right(w: &Window) -> Pixels {
    // The panel buttons and, off macOS, the window's own buttons are right of Share.
    let controls = if cfg!(target_os = "macos") { 0. } else { 93. };
    let _ = w;
    px(8. + controls + 60. + 10.)
}

impl Workspace {
    /// The title bar's Share button and, while people are in the document or agents have said
    /// something, their faces. Nothing for a tab that can't be shared.
    pub fn share_buttons(&self, cx: &Context<Self>) -> Option<Div> {
        let tab = self.tabs.get(self.active)?;
        if !tab.shareable() && tab.shared().is_none() {
            return None;
        }
        let live = tab.shared();
        let public = live.filter(|l| !l.private);
        let peers: &[Peer] = live.map_or(&[], |l| &l.peers);
        let waiting = public.map_or(0, |l| if l.host { l.waiting.len() } else { 0 });
        let dot = public.is_some() && (peers.is_empty() || waiting > 0);
        let label = match public {
            Some(l) if l.host && l.internet() => "Shared",
            Some(l) if l.host => "Shared on your network",
            Some(_) => "Editing a shared document",
            None => "Share",
        };
        let has_chat = live.is_some_and(Live::has_chat);
        let unread = live.map_or(0, Live::unread);
        let mut bar = row().gap(px(4.)).mr(px(10.));
        if !peers.is_empty() || has_chat {
            let shown = has_chat
                && live.is_some_and(|l| self.collab.chat_shown.as_deref() == Some(&l.client));
            let mut faces = row()
                .id("share-faces")
                .role(Role::Button)
                .aria_label("People and chat")
                .h(px(28.))
                .px(px(6.))
                .rounded(px(7.))
                .relative()
                .cursor_pointer()
                .hover(|s| s.bg(tc().hover))
                .when(shown, |s| s.bg(tc().selected))
                .on_click(cx.listener(move |app, _, w, cx| {
                    if has_chat {
                        app.toggle_agents_view();
                    } else {
                        app.toggle_share_panel(w, cx)
                    }
                    cx.notify()
                }));
            if peers.is_empty() {
                faces = faces.child(glyph("MessagesSquare"));
            } else {
                let mut stack = row();
                for (i, p) in peers.iter().take(3).enumerate() {
                    stack = stack.child(
                        div()
                            .when(i > 0, |d| d.ml(px(-6.)))
                            .rounded_full()
                            .border_2()
                            .border_color(tc().chrome)
                            .child(avatar(p, 20.)),
                    );
                }
                faces = faces.child(stack);
            }
            if has_chat && unread > 0 {
                faces = faces.child(dot_mark());
            }
            bar = bar.child(faces);
        }
        bar = bar.child(
            row()
                .id("share-button")
                .role(Role::Button)
                .aria_label("Share")
                .h(px(28.))
                .px(px(11.))
                .rounded(px(7.))
                .relative()
                .cursor_pointer()
                .bg(tc().hover)
                .text_color(tc().fg)
                .hover(|s| s.bg(tc().press))
                .child("Share")
                .when(dot, |d| d.child(dot_mark()))
                .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
                .on_click(cx.listener(|app, _, w, cx| {
                    app.toggle_share_panel(w, cx);
                    cx.notify()
                })),
        );
        Some(bar)
    }
    pub fn toggle_share_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.collab.panel.take().is_some() {
            self.focus_editor(w, cx);
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if !tab.shareable() && tab.shared().is_none() {
            self.status = "Save as DOCX, PPTX or XLSX to share this document".into();
            return;
        }
        self.menu.clear();
        let value = self.display_name();
        let name = cx.new(|cx| {
            let mut s = InputState::new(w, cx).placeholder("How others see you");
            s.set_value(value, w, cx);
            s
        });
        let enter = cx.subscribe_in(&name, w, |app, _, e: &InputEvent, w, cx| {
            if let InputEvent::PressEnter { .. } = e {
                app.panel_share(w, cx)
            }
        });
        let live_view = tab.shared().is_some_and(|l| !l.private);
        if !live_view {
            name.focus_handle(cx).focus(w, cx);
        }
        self.collab.panel = Some(Panel {
            name,
            busy: false,
            error: None,
            renewing: false,
            copied: None,
            _enter: enter,
        });
    }
    /// The panel's Share: takes the name, saves the document if need be, then shares it.
    fn panel_share(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.collab.panel.as_mut() else {
            return;
        };
        if panel.busy {
            return;
        }
        let who = panel.name.read(cx).value().trim().to_owned();
        if who.is_empty() {
            panel.error = Some("Type the name others will see.".into());
            return cx.notify();
        }
        panel.error = None;
        if self.prefs.collab_name != who {
            self.prefs.collab_name = who;
            self.save_preferences();
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        // Others edit the file on disk with you, so it needs to be one, and what they start
        // from is what's saved.
        let private = tab.shared().is_some_and(|l| l.private);
        if !private && (tab.path().is_none() && tab.remote().is_none()) {
            return self.save_then_share(w, cx);
        }
        if !private && tab.dirty(cx) {
            if tab.remote().is_some() {
                self.save("Save", w, cx);
                if let Some(panel) = self.collab.panel.as_mut() {
                    panel.error = Some(
                        "Save the document to share it. Everyone edits the saved file with you."
                            .into(),
                    );
                }
                return cx.notify();
            }
            let versions = self.prefs.versions();
            if let Err(e) = self.tabs[self.active].save(None, versions.as_deref(), cx) {
                if let Some(panel) = self.collab.panel.as_mut() {
                    panel.error = Some(format!(
                        "Save the document to share it. Everyone edits the saved file with you. {e}"
                    ));
                }
                return cx.notify();
            }
        }
        self.start_share(w, cx)
    }
    fn start_share(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = self.collab.panel.as_mut() {
            panel.busy = true;
        }
        writan_services::collab::collab_local_network();
        if let Err(e) = self.share_tab(w, cx)
            && let Some(panel) = self.collab.panel.as_mut()
        {
            panel.busy = false;
            panel.error = Some(e.to_string());
        }
        cx.notify()
    }
    /// An untitled document is saved where the person chooses, then shared.
    fn save_then_share(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let name = self.tabs[index].name().to_owned();
        let prompt = cx.prompt_for_new_path(&std::env::home_dir().unwrap_or_default(), Some(&name));
        cx.spawn_in(w, async move |this, cx| {
            let answer = prompt.await;
            let _ = this.update_in(cx, |app, w, cx| {
                let Ok(Ok(Some(path))) = answer else {
                    if let Some(panel) = app.collab.panel.as_mut() {
                        panel.error = Some("Save the document to share it. Everyone edits the saved file with you.".into());
                    }
                    return cx.notify();
                };
                let versions = app.prefs.versions();
                let Some(tab) = app.tabs.get_mut(index) else {
                    return;
                };
                match tab.save(Some(&path), versions.as_deref(), cx) {
                    Ok(_) => {
                        app.prefs.remember(path);
                        app.save_preferences();
                        if app.active == index {
                            app.start_share(w, cx)
                        }
                    }
                    Err(e) => {
                        if let Some(panel) = app.collab.panel.as_mut() {
                            panel.error = Some(e.to_string());
                        }
                        cx.notify()
                    }
                }
            });
        })
        .detach();
    }
    fn copy_shared(&mut self, what: &'static str, cx: &mut Context<Self>) {
        let Some(code) = self
            .tabs
            .get(self.active)
            .and_then(File::shared)
            .and_then(Live::code)
            .map(str::to_owned)
        else {
            return;
        };
        let text = if what == "web" { web_link(&code) } else { code };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if let Some(panel) = self.collab.panel.as_mut() {
            panel.copied = Some(what);
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |app, cx| {
                if let Some(panel) = app.collab.panel.as_mut() {
                    panel.copied = None;
                }
                cx.notify()
            });
        })
        .detach();
    }
    pub fn open_join(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.collab.panel = None;
        self.menu.clear();
        let value = self.display_name();
        let code = cx.new(|cx| InputState::new(w, cx).placeholder("123 456"));
        let name = cx.new(|cx| {
            let mut s = InputState::new(w, cx).placeholder("How others see you");
            s.set_value(value, w, cx);
            s
        });
        let enter = |app: &mut Workspace,
                     _: &Entity<InputState>,
                     e: &InputEvent,
                     w: &mut Window,
                     cx: &mut Context<Workspace>| {
            if let InputEvent::PressEnter { .. } = e {
                app.join_go(w, cx)
            }
        };
        let subs = [
            cx.subscribe_in(&code, w, enter),
            cx.subscribe_in(&name, w, enter),
        ];
        code.focus_handle(cx).focus(w, cx);
        self.collab.join = Some(JoinDialog {
            code,
            name,
            busy: false,
            error: None,
            attempt: 0,
            _enter: subs,
        });
    }
    /// Closing while joining gives up: if the person sharing lets this copy in later, it
    /// leaves without opening anything.
    pub fn close_join(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.collab.join.take().is_some_and(|j| j.busy) {
            self.cancel_joins();
        }
        self.focus_editor(w, cx);
        cx.notify()
    }
    fn join_go(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(join) = self.collab.join.as_mut() else {
            return;
        };
        if join.busy {
            return;
        }
        let code: String = join
            .code
            .read(cx)
            .value()
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        let who = join.name.read(cx).value().trim().to_owned();
        if code.len() != 6 {
            return;
        }
        if who.is_empty() {
            join.error = Some("Type the name others will see.".into());
            return cx.notify();
        }
        join.busy = true;
        join.error = None;
        if self.prefs.collab_name != who {
            self.prefs.collab_name = who.clone();
            self.save_preferences();
        }
        writan_services::collab::collab_local_network();
        let attempt = self.join_shared(code, who, w, cx);
        if let Some(join) = self.collab.join.as_mut() {
            join.attempt = attempt;
        }
        cx.notify()
    }
    pub fn toggle_agents_view(&mut self) {
        let Some(client) = self
            .tabs
            .get(self.active)
            .and_then(File::shared)
            .map(|l| l.client.clone())
        else {
            return;
        };
        self.collab.chat_shown = if self.collab.chat_shown.as_deref() == Some(&client) {
            None
        } else {
            Some(client)
        };
        self.chat_seen();
    }
    /// While the agents view shows, what comes is seen.
    pub fn chat_seen(&mut self) {
        let Some(client) = self.collab.chat_shown.clone() else {
            return;
        };
        if let Some(live) = self
            .tabs
            .iter_mut()
            .find_map(|f| f.live_mut().filter(|l| l.client == client))
        {
            live.seen = live.chat.len();
        }
    }
    /// Whether the agents view takes the inspector's place in the tab in front.
    pub fn agents_shown(&self) -> bool {
        self.tabs
            .get(self.active)
            .and_then(File::shared)
            .is_some_and(|l| l.has_chat() && self.collab.chat_shown.as_deref() == Some(&l.client))
    }

    /// Everything sharing draws over the window: the Share panel, the Join dialog and the
    /// corner's notes.
    pub fn collab_layer(&self, w: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![];
        if let Some(notes) = self.corner(cx) {
            out.push(notes.into_any_element());
        }
        if let Some(panel) = &self.collab.panel
            && let Some(tab) = self.tabs.get(self.active)
        {
            out.push(self.share_panel(panel, tab, w, cx).into_any_element());
        }
        if let Some(join) = &self.collab.join {
            out.push(self.join_dialog(join, cx).into_any_element());
        }
        out.extend(self.ask_layer(w, cx));
        out.extend(self.pairing_layer(cx));
        out.extend(self.version_panel_layer(cx));
        out.extend(self.convert_layer(cx));
        out.extend(self.report_layer(cx));
        out
    }

    fn people(&self, live: &Live) -> Div {
        let you = live.you.clone().unwrap_or_else(|| {
            let name = Some(self.display_name())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "You".into());
            Peer {
                client: "you".into(),
                color: color_for(&name),
                name,
                host: live.host,
                agent: None,
                owner: None,
                listens: false,
            }
        });
        let line = |p: &Peer, role: Option<&'static str>| {
            row()
                .min_h(px(32.))
                .px(px(6.))
                .gap(px(9.))
                .child(avatar(p, 22.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(p.shown_name().to_owned()),
                )
                .children(role.map(|r| div().text_color(tc().fg_faint).text_size(px(12.)).child(r)))
        };
        let mut list = col().child(line(&you, Some("You")));
        for p in &live.peers {
            let role = if p.agent.is_some() {
                Some("AI agent")
            } else if p.host {
                Some("Sharing")
            } else {
                None
            };
            list = list.child(line(p, role));
        }
        if live.peers.is_empty() {
            list = list.child(
                row()
                    .min_h(px(32.))
                    .px(px(6.))
                    .text_color(tc().fg_faint)
                    .child("No one else is here yet."),
            );
        }
        list
    }

    fn share_panel(&self, panel: &Panel, tab: &File, w: &Window, cx: &Context<Self>) -> Div {
        let live = tab.live();
        let on = live.filter(|l| l.on() && !l.private);
        let title_style = |d: Div| d.text_color(tc().fg_faint).text_size(px(12.));
        let mut body = col()
            .w(px(312.))
            .max_h(w.viewport_size().height - px(60.))
            .p(px(6.))
            .rounded(px(12.))
            .bg(tc().raised)
            .shadow_lg()
            .occlude()
            .id("share-panel")
            .role(Role::Dialog)
            .aria_label("Share")
            .overflow_y_scroll()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let error = panel.error.clone();
        if let Some(live) = on {
            let host = live.host;
            let mut head = col()
                .px(px(8.))
                .pt(px(6.))
                .pb(px(4.))
                .child(title_style(div()).child(if host {
                    if live.internet() {
                        "Shared"
                    } else {
                        "Shared on your network"
                    }
                } else {
                    "Editing a shared document"
                }));
            if live.status == Status::Connecting {
                head = head.child(muted("Connecting…"));
            } else if !host {
                head = head.child(muted("The person sharing keeps the file."));
            }
            body = body.child(head);
            if host && let Some(code) = live.code() {
                let digits = format!(
                    "{} {}",
                    &code[..3.min(code.len())],
                    &code[3.min(code.len())..]
                );
                let copied = panel.copied;
                let mut sec = col().gap(px(4.)).p(px(6.)).child(
                    row()
                        .pl(px(6.))
                        .pr(px(2.))
                        .pt(px(4.))
                        .pb(px(6.))
                        .gap(px(2.))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(28.))
                                .line_height(px(34.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(digits),
                        )
                        .when(live.internet(), |r| {
                            r.child(
                                icon_button("share-renew", glyph("RefreshCw"))
                                    .when(panel.renewing, |b| b.opacity(0.5))
                                    .tooltip(|w, cx| {
                                        gpui_component::tooltip::Tooltip::new("New code")
                                            .build(w, cx)
                                    })
                                    .on_click(cx.listener(|app, _, w, cx| {
                                        if let Some(p) = app.collab.panel.as_mut() {
                                            if p.renewing {
                                                return;
                                            }
                                            p.renewing = true;
                                            p.error = None;
                                        }
                                        app.new_code(w, cx);
                                        cx.notify()
                                    })),
                            )
                        })
                        .child(
                            icon_button(
                                "share-copy-code",
                                glyph(if copied == Some("code") {
                                    "Check"
                                } else {
                                    "Copy"
                                }),
                            )
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(if copied == Some("code") {
                                    "Copied"
                                } else {
                                    "Copy code"
                                })
                                .build(w, cx)
                            })
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.copy_shared("code", cx);
                                cx.notify()
                            })),
                        ),
                );
                if live.internet() {
                    sec = sec.child(
                        row()
                            .h(px(30.))
                            .pl(px(10.))
                            .pr(px(2.))
                            .gap(px(8.))
                            .rounded(px(7.))
                            .bg(tc().hover)
                            .child(glyph("Link2").size(px(13.)).text_color(tc().fg_faint))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(tc().fg_muted)
                                    .child(web_link(code)),
                            )
                            .child(
                                icon_button(
                                    "share-copy-web",
                                    glyph(if copied == Some("web") {
                                        "Check"
                                    } else {
                                        "Copy"
                                    }),
                                )
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(
                                        if copied == Some("web") {
                                            "Copied"
                                        } else {
                                            "Copy link"
                                        },
                                    )
                                    .build(w, cx)
                                })
                                .on_click(cx.listener(
                                    |app, _, _, cx| {
                                        app.copy_shared("web", cx);
                                        cx.notify()
                                    },
                                )),
                            ),
                    );
                }
                if let Some(e) = live.internet_error() {
                    sec = sec.child(faint(format!(
                        "Sharing over the internet didn’t start ({e}), so the code works on your network only."
                    )));
                }
                body = body.child(sec);
            }
            if let Some(e) = &error {
                body = body.child(div().mx(px(6.)).mb(px(8.)).child(error_text(e)));
            }
            let mut sec = col()
                .gap(px(4.))
                .p(px(6.))
                .border_t_1()
                .border_color(tc().line);
            if host {
                for r in &live.waiting {
                    sec = sec.child(self.asking(r, None, cx));
                }
            }
            sec = sec.child(self.people(live));
            body = body.child(sec).child(
                row().px(px(6.)).pt(px(6.)).pb(px(2.)).child(
                    row()
                        .id("share-stop")
                        .role(Role::Button)
                        .aria_label(if host { "Stop sharing" } else { "Leave" })
                        .h(px(30.))
                        .px(px(8.))
                        .gap(px(8.))
                        .rounded(px(7.))
                        .cursor_pointer()
                        .text_color(tc().danger)
                        .hover(|s| s.bg(tc().hover))
                        .child(
                            glyph(if host { "CircleStop" } else { "LogOut" })
                                .text_color(tc().danger),
                        )
                        .child(if host { "Stop sharing" } else { "Leave" })
                        .on_click(cx.listener(|app, _, w, cx| {
                            app.stop_sharing(app.active);
                            app.collab.panel = None;
                            app.focus_editor(w, cx);
                            cx.notify()
                        })),
                ),
            );
        } else {
            let ended =
                live.is_some_and(|l| matches!(l.status, Status::Ended | Status::Disconnected));
            let mut head = col()
                .px(px(8.))
                .pt(px(6.))
                .pb(px(4.))
                .child(title_style(div()).child(if ended {
                    "Not shared any more"
                } else {
                    "Share"
                }));
            if let Some(m) = live.and_then(|l| l.message.clone()) {
                head = head.child(muted(m));
            }
            // Agents in a document only they were let into.
            let agents_here: Vec<String> = live
                .filter(|l| l.private && l.on())
                .map(|l| l.peers.iter().map(|p| p.name.clone()).collect())
                .unwrap_or_default();
            if !agents_here.is_empty() {
                head = head.child(muted(format!(
                    "{} {} working in it from this computer.",
                    agents_here.join(" and "),
                    if agents_here.len() == 1 { "is" } else { "are" }
                )));
            }
            body = body.child(head);
            if live.is_none_or(|l| l.host) {
                body = body.child(
                    col()
                        .mx(px(6.))
                        .mt(px(4.))
                        .mb(px(8.))
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(tc().fg_muted)
                                .child("Your name"),
                        )
                        .child(Input::new(&panel.name)),
                );
                if let Some(e) = &error {
                    body = body.child(div().mx(px(6.)).mb(px(8.)).child(error_text(e)));
                }
            }
            let unsaved = tab.path().is_none() && tab.remote().is_none();
            let unsaved = unsaved || (tab.dirty(cx) && !live.is_some_and(|l| l.private && l.on()));
            let closable = live.is_some_and(|l| !l.private || !l.on());
            body = body.child(
                row()
                    .px(px(6.))
                    .pt(px(6.))
                    .pb(px(2.))
                    .gap(px(8.))
                    .child(
                        row()
                            .id("share-join")
                            .role(Role::Button)
                            .aria_label("Join a shared document")
                            .gap(px(6.))
                            .text_size(px(12.))
                            .text_color(tc().fg_muted)
                            .cursor_pointer()
                            .hover(|s| s.text_color(tc().fg))
                            .child(glyph("LogIn").size(px(13.)))
                            .child("Join a shared document…")
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.open_join(w, cx);
                                cx.notify()
                            })),
                    )
                    .child(div().flex_1())
                    .child(if closable {
                        text_button("share-close", "Close", Look::Plain, false).on_click(
                            cx.listener(|app, _, w, cx| {
                                app.stop_sharing(app.active);
                                app.collab.panel = None;
                                app.focus_editor(w, cx);
                                cx.notify()
                            }),
                        )
                    } else {
                        text_button(
                            "share-go",
                            if panel.busy {
                                "Sharing…"
                            } else if unsaved {
                                "Save and Share"
                            } else {
                                "Share"
                            },
                            Look::Primary,
                            panel.busy,
                        )
                        .on_click(cx.listener(|app, _, w, cx| app.panel_share(w, cx)))
                    }),
            );
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, _, w, cx| {
                    app.collab.panel = None;
                    app.focus_editor(w, cx);
                    cx.notify()
                }),
            )
            .on_key_down(cx.listener(|app, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    app.collab.panel = None;
                    app.focus_editor(w, cx);
                    cx.stop_propagation();
                    cx.notify()
                }
            }))
            .child(
                div()
                    .absolute()
                    .top(px(46.))
                    .right(panel_right(w))
                    .child(body),
            )
    }

    /// Someone asking to join, with Deny and Let in: in the panel, or as a card in the corner
    /// with the document's name.
    fn asking(&self, r: &Request, title: Option<String>, cx: &Context<Self>) -> Stateful<Div> {
        let peer = Peer {
            client: r.request.clone(),
            name: r.name.clone(),
            color: r
                .agent
                .as_deref()
                .and_then(agents::known)
                .map(|a| a.color)
                .unwrap_or_else(|| color_for(&r.name)),
            host: false,
            agent: r.agent.clone(),
            owner: None,
            listens: false,
        };
        let deny = r.request.clone();
        let allow = r.request.clone();
        row()
            .id(SharedString::from(format!("ask-{}", r.request)))
            .min_h(px(40.))
            .pl(px(6.))
            .pr(px(4.))
            .gap(px(9.))
            .rounded(px(7.))
            .bg(tc().hover)
            .child(avatar(&peer, 22.))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        row()
                            .gap(px(4.))
                            .child(div().truncate().child(r.name.clone()))
                            .child(div().text_color(tc().fg_faint).child(if title.is_some() {
                                "wants to join"
                            } else {
                                "wants in"
                            })),
                    )
                    .children(title.map(faint)),
            )
            .child(
                text_button(
                    SharedString::from(format!("deny-{}", r.request)),
                    "Deny",
                    if peer.client.is_empty() {
                        Look::Plain
                    } else {
                        Look::Quiet
                    },
                    false,
                )
                .on_click(cx.listener(move |app, _, _, cx| app.let_in(&deny, false, cx))),
            )
            .child(
                text_button(
                    SharedString::from(format!("allow-{}", r.request)),
                    "Let in",
                    Look::Primary,
                    false,
                )
                .on_click(cx.listener(move |app, _, _, cx| app.let_in(&allow, true, cx))),
            )
    }

    /// The top right corner, under the Share button: changes of this person's that someone
    /// else's beat, who's asking to join a document shared from here, and who came or went.
    fn corner(&self, cx: &Context<Self>) -> Option<Div> {
        let mut notes = col().gap(px(8.)).w(px(340.));
        let mut any = false;
        let card = || {
            row()
                .p(px(10.))
                .gap(px(10.))
                .rounded(px(10.))
                .bg(tc().raised)
                .shadow_lg()
        };
        for (index, file) in self.tabs.iter().enumerate() {
            let Some(live) = file.shared() else {
                continue;
            };
            let title = Some(file.title());
            for lost in &live.lost {
                let Some(id) = lost["id"].as_u64() else {
                    continue;
                };
                any = true;
                let restore = lost["restore"] == true;
                let text = lost["text"].as_str().map(str::to_owned);
                let mut actions = row().gap(px(6.)).child(
                    text_button(
                        SharedString::from(format!("lost-dismiss-{index}-{id}")),
                        "Dismiss",
                        Look::Plain,
                        false,
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if let Some(f) = app.tabs.get_mut(index) {
                            f.dismiss_lost(id)
                        }
                        cx.notify()
                    })),
                );
                if restore {
                    actions = actions.child(
                        text_button(
                            SharedString::from(format!("lost-back-{index}-{id}")),
                            "Put back",
                            Look::Primary,
                            false,
                        )
                        .tooltip(|w, cx| {
                            gpui_component::tooltip::Tooltip::new(
                                "Put your change back over theirs",
                            )
                            .build(w, cx)
                        })
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if let Some(f) = app.tabs.get_mut(index)
                                && !f.restore_lost(id)
                            {
                                app.status = "Can no longer restore this change".into();
                            }
                            cx.notify()
                        })),
                    );
                } else if let Some(text) = text.clone().filter(|t| !t.is_empty()) {
                    actions = actions.child(
                        text_button(
                            SharedString::from(format!("lost-copy-{index}-{id}")),
                            "Copy text",
                            Look::Primary,
                            false,
                        )
                        .tooltip(|w, cx| {
                            gpui_component::tooltip::Tooltip::new("Copy the text you wrote")
                                .build(w, cx)
                        })
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                            if let Some(f) = app.tabs.get_mut(index) {
                                f.dismiss_lost(id)
                            }
                            cx.notify()
                        })),
                    );
                }
                notes = notes.child(
                    card().items_start().child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Your change didn’t go in"),
                            )
                            .child(muted(lost_detail(lost)))
                            .children(title.clone().map(faint))
                            .child(actions.mt(px(6.))),
                    ),
                );
            }
        }
        for file in &self.tabs {
            let Some(live) = file.shared().filter(|l| l.host) else {
                continue;
            };
            for r in &live.waiting {
                any = true;
                notes = notes.child(
                    div()
                        .rounded(px(10.))
                        .bg(tc().raised)
                        .shadow_lg()
                        .p(px(4.))
                        .child(self.asking(r, Some(file.title()), cx)),
                );
            }
        }
        for a in &self.collab.arrivals {
            any = true;
            notes = notes.child(
                card().child(avatar(&a.peer, 24.)).child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            row()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(a.peer.shown_name().to_owned()),
                                )
                                .child(if a.joined { "joined" } else { "left" }),
                        )
                        .child(faint(a.title.clone())),
                ),
            );
        }
        any.then(|| div().absolute().top(px(46.)).right(px(16.)).child(notes))
    }

    fn join_dialog(&self, join: &JoinDialog, cx: &Context<Self>) -> Div {
        let code: String = join
            .code
            .read(cx)
            .value()
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        let usable = code.len() == 6;
        let field = |label: &'static str, input: &Entity<InputState>| {
            col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(tc().fg_muted)
                        .child(label),
                )
                .child(Input::new(input))
        };
        let dialog = col()
            .w(px(380.))
            .p(px(18.))
            .gap(px(12.))
            .rounded(px(12.))
            .bg(tc().raised)
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                col()
                    .gap(px(4.))
                    .child(div().font_weight(FontWeight::MEDIUM).child("Join a shared document"))
                    .child(muted(
                        "Type the code the person sharing sees in their Share panel. You wait here for them to let you in.",
                    )),
            )
            .child(field("Code", &join.code))
            .child(field("Your name", &join.name))
            .children(join.error.as_ref().map(|e| error_text(e)))
            .child(
                row()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        text_button("join-cancel", "Cancel", Look::Plain, false)
                            .on_click(cx.listener(|app, _, w, cx| app.close_join(w, cx))),
                    )
                    .child(
                        text_button(
                            "join-go",
                            if join.busy { "Joining…" } else { "Join" },
                            Look::Primary,
                            join.busy || !usable,
                        )
                        .on_click(cx.listener(|app, _, w, cx| app.join_go(w, cx))),
                    ),
            );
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
                cx.listener(|app, _, w, cx| app.close_join(w, cx)),
            )
            .on_key_down(cx.listener(|app, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    app.close_join(w, cx)
                }
            }))
            .child(dialog)
    }

    /// Above a document someone else shared, once they've stopped or the connection dropped:
    /// says so and offers to save it. Gone once it's saved somewhere.
    pub fn sharing_ended_bar(&self, cx: &Context<Self>) -> Option<Div> {
        let tab = self.tabs.get(self.active)?;
        let live = tab.live()?;
        if tab.path().is_some()
            || live.host
            || !matches!(live.status, Status::Ended | Status::Disconnected)
        {
            return None;
        }
        let message = live.message.clone()?;
        Some(
            row()
                .mx(px(8.))
                .mb(px(6.))
                .px(px(12.))
                .py(px(6.))
                .gap(px(12.))
                .rounded(px(10.))
                .bg(tc().accent_soft)
                .child(div().flex_1().child(message))
                .child(
                    text_button("ended-save", "Save a Copy…", Look::Plain, false)
                        .on_click(cx.listener(|app, _, w, cx| app.action("Save As", w, cx))),
                ),
        )
    }

    /// The agents in a shared document and their chat, docked in the inspector's column.
    pub fn agents_panel(&self, cx: &Context<Self>) -> Option<Div> {
        if !self.agents_shown() {
            return None;
        }
        let tab = self.tabs.get(self.active)?;
        let live = tab.shared()?;
        let agents: Vec<&Peer> = live.peers.iter().filter(|p| p.agent.is_some()).collect();
        let ids = match tab {
            File::Word(t) if live.chat.iter().any(|m| m.text.contains('#')) => {
                agents::word_ids(&t.doc)
            }
            _ => Default::default(),
        };
        let section = |title: &'static str| {
            row()
                .h(px(30.))
                .px(px(12.))
                .text_size(px(12.))
                .text_color(tc().fg_faint)
                .child(title)
        };
        let mut panel = col()
            .w(px(272.))
            .h_full()
            .flex_none()
            .bg(tc().chrome)
            .border_l_1()
            .border_color(tc().line_soft);
        if !agents.is_empty() {
            let mut block = col().pb(px(6.)).child(section("Agents"));
            for p in agents {
                block = block.child(
                    row()
                        .h(px(30.))
                        .px(px(12.))
                        .gap(px(8.))
                        .child(avatar(p, 20.))
                        .child(div().truncate().child(p.name.clone())),
                );
            }
            panel = panel.child(block);
        }
        let mut list = col()
            .id("chat-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(16.))
            .pt(px(4.))
            .pb(px(14.))
            .gap(px(10.));
        for (i, m) in live.chat.iter().enumerate() {
            let sender = live.peer(&m.client).cloned().unwrap_or_else(|| Peer {
                client: m.client.clone(),
                name: m.name.clone(),
                color: agents::known(&m.agent).map_or(0x6e56cf, |a| a.color),
                host: false,
                agent: Some(m.agent.clone()),
                owner: None,
                listens: false,
            });
            let time = (!m.earlier).then(|| clock(m.at));
            list = list.child(
                row()
                    .items_start()
                    .gap(px(8.))
                    .child(avatar(&sender, 20.).mt(px(1.)))
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .child(
                                row()
                                    .gap(px(6.))
                                    .text_size(px(12.))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(m.name.clone()),
                                    )
                                    .children(time.map(|t| {
                                        div().text_size(px(11.)).text_color(tc().fg_muted).child(t)
                                    })),
                            )
                            .child(self.chat_text(i, &m.text, &ids, cx)),
                    ),
            );
        }
        Some(panel.child(col().flex_1().min_h_0().child(section("Chat")).child(list)))
    }

    /// A message's text, with each paragraph id it names (#k3f9x2) as a button that goes to
    /// that paragraph while it's still there.
    fn chat_text(
        &self,
        index: usize,
        text: &str,
        ids: &HashMap<String, Vec<u32>>,
        cx: &Context<Self>,
    ) -> Div {
        let mut out = div().flex().flex_wrap().text_size(px(13.));
        let mut rest = text;
        let mut n = 0;
        while let Some((before, id, after)) = agents::next_id(rest) {
            if !before.is_empty() {
                out = out.child(before.to_owned());
            }
            if ids.contains_key(id) {
                let id_owned = id.to_owned();
                n += 1;
                out = out.child(
                    div()
                        .id(SharedString::from(format!("chat-{index}-{n}")))
                        .text_color(tc().accent)
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .child(id.to_owned())
                        .on_click(cx.listener(move |app, _, w, cx| {
                            app.go_to_paragraph_id(&id_owned, w, cx)
                        })),
                );
            } else {
                out = out.child(id.to_owned());
            }
            rest = after;
        }
        if !rest.is_empty() {
            out = out.child(rest.to_owned());
        }
        out
    }
    fn go_to_paragraph_id(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        if let Some(path) = agents::word_ids(&t.doc).remove(id) {
            let path = office_engine::pos::Path(path);
            t.doc.set_selection(office_engine::pos::Selection::caret(
                office_engine::pos::Pos::new(path, 0),
            ));
            t.goto(&mut crate::Host(w.text_system().clone()));
        }
        self.redraw(w, cx)
    }
}

fn dot_mark() -> Div {
    div()
        .absolute()
        .top(px(3.))
        .right(px(3.))
        .size(px(7.))
        .rounded_full()
        .bg(tc().accent)
}
fn muted(text: impl Into<SharedString>) -> Div {
    div()
        .mt(px(4.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(tc().fg_muted)
        .child(text.into())
}
fn faint(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .text_color(tc().fg_faint)
        .truncate()
        .child(text.into())
}
fn error_text(text: &str) -> Div {
    div()
        .text_size(px(12.))
        .text_color(tc().danger)
        .child(text.to_owned())
}

/// A message's time, like 3:07 PM, in this computer's time zone.
fn clock(at: i64) -> String {
    let offset = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    let Ok(t) = time::OffsetDateTime::from_unix_timestamp(at / 1000) else {
        return String::new();
    };
    let t = t.to_offset(offset);
    let hour = match t.hour() % 12 {
        0 => 12,
        h => h,
    };
    format!(
        "{hour}:{:02} {}",
        t.minute(),
        if t.hour() < 12 { "AM" } else { "PM" }
    )
}

/// The link that opens a shared document in a browser, in this version's web build
/// (main's `webLink`).
pub fn web_link(code: &str) -> String {
    format!(
        "https://{}.writan.pages.dev/#{code}",
        web_alias(env!("CARGO_PKG_VERSION"))
    )
}
fn web_alias(version: &str) -> String {
    let v = version.to_lowercase().replace("-nightly.", "-n");
    let mut out = String::from("v");
    let mut dash = false;
    for c in v.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    out
}

/// What a lost change was to, as a sentence about the other person (main's `lostDetail`).
pub fn lost_detail(l: &Value) -> String {
    let slide = l["slide"].as_u64();
    match l["what"].as_str().unwrap_or_default() {
        "paragraph" => {
            let text = l["text"]
                .as_str()
                .unwrap_or_default()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let short = if text.chars().count() > 40 {
                format!("{}…", text.chars().take(40).collect::<String>().trim_end())
            } else {
                text
            };
            format!(
                "Someone changed the same paragraph at the same moment.{}",
                if short.is_empty() {
                    String::new()
                } else {
                    format!(" Yours said “{short}”.")
                }
            )
        }
        "header" => "Someone changed that header or footer at the same moment.".into(),
        "note" => "Someone changed that note at the same moment.".into(),
        "slide" => match slide {
            Some(n) => format!("Someone changed slide {n} at the same moment."),
            None => "Someone changed that slide at the same moment.".into(),
        },
        "notes" => match slide {
            Some(n) => format!("Someone changed the notes on slide {n} at the same moment."),
            None => "Someone changed those notes at the same moment.".into(),
        },
        "slides" => "Someone added, moved or removed slides at the same moment.".into(),
        "cells" => {
            let at = l["at"].as_str().unwrap_or("those cells");
            let cells = l["cells"].as_u64().unwrap_or(1);
            let where_ = if cells > 1 {
                format!(
                    "{at} and {} more {}",
                    cells - 1,
                    if cells == 2 { "cell" } else { "cells" }
                )
            } else {
                at.to_owned()
            };
            let sheet = l["sheet"]
                .as_str()
                .map(|s| format!(" on {s}"))
                .unwrap_or_default();
            format!("Someone changed {where_}{sheet} at the same moment.")
        }
        "sheet" => format!(
            "Someone changed {} at the same moment.",
            l["sheet"].as_str().unwrap_or("the workbook")
        ),
        _ => "Someone changed the same thing at the same moment.".into(),
    }
}

/// Unused by agents' own copies; keeps `Agent` in scope for the avatar's logo.
#[allow(dead_code)]
fn _agent(_: &Agent) {}

#[cfg(test)]
mod tests {
    use super::{lost_detail, web_alias};

    #[test]
    fn web_links_name_this_version() {
        assert_eq!(web_alias("1.0.1"), "v1-0-1");
        assert_eq!(
            web_alias("1.0.1-nightly.202611300930"),
            "v1-0-1-n202611300930"
        );
    }

    #[test]
    fn lost_changes_read_as_main_says_them() {
        let l = serde_json::json!({"what":"cells","at":"B2","cells":3,"sheet":"Data"});
        assert_eq!(
            lost_detail(&l),
            "Someone changed B2 and 2 more cells on Data at the same moment."
        );
        let l = serde_json::json!({"what":"paragraph","text":"  An   old\nline "});
        assert_eq!(
            lost_detail(&l),
            "Someone changed the same paragraph at the same moment. Yours said “An old line”."
        );
    }
}
