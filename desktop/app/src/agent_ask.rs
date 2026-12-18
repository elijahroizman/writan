//! Ask at the caret, as main's `agents/ask.ts` and `AskBox.tsx`: the person selects something in
//! a Word document, presentation or workbook, presses ⌘J and types what they want. Writan starts
//! the agent they connected, as a run of its own command line with no window
//! (`desktop/services/src/agent_launch.rs`), told which document and what's selected. The agent
//! joins the document through Writan's MCP server like any agent, and its caret shows it's
//! working. Until then a note stands in its place, with Stop.
use super::*;
use gpui_component::input::InputEvent;

/// The agents Writan can start.
pub const ASK_AGENTS: [&str; 6] = ["claude", "codex", "antigravity", "grok", "hermes", "pi"];
/// Agents that can't be given an address of their own for one run: known by joining the document.
const NO_RUN_ADDRESS: [&str; 4] = ["antigravity", "grok", "hermes", "pi"];
/// How much selected text goes in the prompt.
const MAX_TEXT: usize = 4000;
/// Room for three agents' logos and a line of what to do.
const WIDTH: f32 = 420.;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum AskState {
    Starting,
    Working,
    Done,
    Failed,
}

pub struct Ask {
    pub id: String,
    pub agent: &'static str,
    /// The document's id for agents.
    pub doc: String,
    pub(super) anchor: Point<Pixels>,
    pub state: AskState,
    /// The agent's copy in the document once it joined.
    pub client: Option<String>,
    pub note: Option<String>,
}

/// The box, while it's open.
pub struct AskBox {
    doc: String,
    anchor: Point<Pixels>,
    input: Entity<InputState>,
    agents: Option<Vec<&'static str>>,
    agent: Option<&'static str>,
    error: Option<String>,
    sending: bool,
    _enter: Subscription,
}

#[derive(Default)]
pub struct Asks {
    pub asking: Option<AskBox>,
    pub asks: BTreeMap<String, Ask>,
    /// Each ask's MCP session, once its agent connected.
    pub(super) sessions: HashMap<String, String>,
    listening: bool,
}

impl Asks {
    /// The ask an agent's MCP session is for: the one its address names, or, for an agent whose
    /// run can't have an address, the oldest of its asks in the document it joins.
    pub fn claim(
        &mut self,
        ask: Option<&str>,
        agent: Option<&str>,
        session: &str,
        joining: Option<&str>,
    ) -> Option<String> {
        let mine = match ask {
            Some(a) => self.asks.get(a),
            None => self.asks.values().find(|a| {
                Some(a.agent) == agent
                    && Some(a.doc.as_str()) == joining
                    && NO_RUN_ADDRESS.contains(&a.agent)
                    && a.state == AskState::Starting
                    && !self.sessions.contains_key(&a.id)
            }),
        }?;
        if mine.state != AskState::Starting || self.sessions.contains_key(&mine.id) {
            return None;
        }
        let id = mine.id.clone();
        self.sessions.insert(id.clone(), session.into());
        Some(id)
    }
    /// An ask's agent joined a document as `client`.
    pub fn joined(&mut self, id: &str, doc: &str, client: &str) {
        if let Some(a) = self.asks.get_mut(id)
            && a.doc == doc
            && a.state == AskState::Starting
        {
            a.state = AskState::Working;
            a.client = Some(client.into());
        }
    }
}

/// The last thing a command said, short enough for a note.
pub(super) fn last_line(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let para = t.rsplit("\n\n").find(|p| !p.trim().is_empty()).unwrap_or(t);
    let para: String = para.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(if para.chars().count() > 280 {
        format!("{}…", para.chars().take(279).collect::<String>())
    } else {
        para
    })
}

/// What the agent is told.
pub fn prompt_for(document: &str, title: &str, instruction: &str, selection: &str) -> String {
    [
        format!("I'm working in Writan, in “{title}”, and I asked you this about what I have selected there:"),
        String::new(),
        instruction.trim().to_owned(),
        String::new(),
        format!("What I have selected: {selection}."),
        String::new(),
        format!("Do it in that document with Writan's MCP tools, as document \"{document}\". I'm not watching a terminal, so don't ask me anything: read the part you need, make the change, and keep to what I asked. When you're done, call leave_document and reply with one short sentence saying what you did."),
    ]
    .join("\n")
}

impl Workspace {
    /// Whether Ask works in the tab in front.
    pub fn can_ask(&self) -> bool {
        self.tabs.get(self.active).is_some_and(File::shareable)
    }
    /// Opens the box at the selection in the tab in front, or closes it.
    pub fn toggle_ask(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.collab.agents.asks.asking.take().is_some() {
            return self.focus_editor(w, cx);
        }
        if !self.can_ask() {
            return;
        }
        let Some(doc) = self
            .agent_documents()
            .into_iter()
            .find(|d| d.index == self.active)
            .map(|d| d.document)
        else {
            return;
        };
        let anchor = self.ask_anchor(w);
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("Ask…"));
        let enter = cx.subscribe_in(&input, w, |app, input, e: &InputEvent, w, cx| {
            if let InputEvent::PressEnter {
                secondary: false, ..
            } = e
                && !input.read(cx).is_composing()
            {
                app.send_ask(w, cx)
            }
        });
        input.focus_handle(cx).focus(w, cx);
        self.collab.agents.asks.asking = Some(AskBox {
            doc,
            anchor,
            input,
            agents: None,
            agent: None,
            error: None,
            sending: false,
            _enter: enter,
        });
        // The agents Writan's MCP server is set up in.
        let last = self.prefs.ask_agent.clone();
        cx.spawn_in(w, async move |this, cx| {
            let mut found = vec![];
            for agent in ASK_AGENTS {
                let on = client::run(writan_services::agents::agents_installed(agent.to_owned()))
                    .await
                    .is_ok_and(|i| i.mcp);
                if on {
                    found.push(agent);
                }
            }
            let _ = this.update_in(cx, |app, w, cx| {
                if let Some(b) = app.collab.agents.asks.asking.as_mut() {
                    b.agent = last
                        .as_deref()
                        .and_then(|l| found.iter().copied().find(|a| *a == l))
                        .or(found.first().copied());
                    let name = b
                        .agent
                        .and_then(known)
                        .map_or("Ask…".to_owned(), |a| format!("Ask {} to…", a.name));
                    b.input.update(cx, |s, cx| s.set_placeholder(name, w, cx));
                    b.agents = Some(found);
                }
                cx.notify()
            });
        })
        .detach();
    }
    /// Where on screen the box opens: under the caret or the selected shape, or near the top of
    /// the document.
    fn ask_anchor(&mut self, w: &Window) -> Point<Pixels> {
        let caret = self
            .slide_caret_bounds()
            .flatten()
            .or_else(|| self.tabs.get(self.active)?.word()?.caret_rect);
        match caret {
            Some(b) => point(b.origin.x - px(14.), b.origin.y + b.size.height + px(8.)),
            None => point((w.viewport_size().width - px(WIDTH)) / 2., px(96.)),
        }
    }
    fn send_ask(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.collab.agents.asks.asking.as_mut() else {
            return;
        };
        let text = b.input.read(cx).value().trim().to_owned();
        let Some(agent) = b.agent.filter(|_| !text.is_empty() && !b.sending) else {
            return;
        };
        let (doc, anchor) = (b.doc.clone(), b.anchor);
        match self.start_ask(&doc, agent, &text, anchor, cx) {
            Ok(()) => {
                self.collab.agents.asks.asking = None;
                self.focus_editor(w, cx);
            }
            Err(e) => {
                if let Some(b) = self.collab.agents.asks.asking.as_mut() {
                    b.error = Some(e);
                    b.sending = false;
                }
            }
        }
        cx.notify()
    }
    /// Asks `agent` to do `instruction` at the selection in document `doc`.
    fn start_ask(
        &mut self,
        doc: &str,
        agent: &'static str,
        instruction: &str,
        anchor: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> ToolResult<()> {
        let local = self.collab.agents.local.clone();
        let Some(local) =
            local.filter(|_| self.ai().agents && self.collab.agents.state == State::On)
        else {
            return Err("Turn on Let agents into your documents in Settings › AI agents.".into());
        };
        let Some(d) = self
            .agent_documents()
            .into_iter()
            .find(|d| d.document == doc)
        else {
            return Err("Agents can’t work in this document.".into());
        };
        self.prefs.ask_agent = Some(agent.into());
        self.save_preferences();
        let id = collab::random_text(16).map_err(|e| e.to_string())?;
        let selection = self.selection_in(d.index);
        let prompt = prompt_for(&d.document, &d.title, instruction, &selection);
        let url = format!("{local}?agent={agent}&ask={id}");
        // The document's folder, so "the numbers in Q3.xlsx next to it" means something.
        let cwd = self.tabs[d.index]
            .path()
            .and_then(|p| p.parent())
            .map(|p| p.display().to_string());
        let asks = &mut self.collab.agents.asks;
        if NO_RUN_ADDRESS.contains(&agent)
            && asks
                .asks
                .values()
                .any(|a| a.agent == agent && a.doc == doc && a.state == AskState::Starting)
        {
            return Err(format!(
                "{} is still starting here. Ask again once it’s in the document.",
                known(agent).map_or(agent, |a| a.name)
            ));
        }
        asks.asks.insert(
            id.clone(),
            Ask {
                id: id.clone(),
                agent,
                doc: doc.into(),
                anchor,
                state: AskState::Starting,
                client: None,
                note: None,
            },
        );
        let services = self.ask_listener(cx);
        let run = id.clone();
        cx.spawn(async move |this, cx| {
            let r = client::run(writan_services::agent_launch::agents_launch(
                services,
                run.clone(),
                agent.into(),
                url,
                prompt,
                cwd,
            ))
            .await;
            if let Err(e) = r {
                let _ = this.update(cx, |app, cx| {
                    app.ask_ended(&run, AskState::Failed, Some(e), cx);
                    cx.notify()
                });
            }
        })
        .detach();
        Ok(())
    }
    /// Hears when runs end, from the first ask on.
    fn ask_listener(&mut self, cx: &mut Context<Self>) -> Services {
        let (send, mut ended) = unbounded_channel::<Value>();
        let services = Services::new(move |event, data| {
            if event == writan_services::agent_launch::ENDED {
                let _ = send.send(data);
            }
        });
        self.collab.agents.asks.listening = true;
        {
            cx.spawn(async move |this, cx| {
                while let Some(p) = ended.recv().await {
                    let run = p["run"].as_str().unwrap_or_default().to_owned();
                    let _ = this.update(cx, |app, cx| {
                        if p["stopped"] == true {
                            app.ask_ended(&run, AskState::Done, None, cx)
                        } else if p["code"] == 0 {
                            let reply = last_line(p["reply"].as_str().unwrap_or_default());
                            app.ask_ended(&run, AskState::Done, reply, cx)
                        } else {
                            let note = last_line(p["error"].as_str().unwrap_or_default())
                                .or_else(|| last_line(p["reply"].as_str().unwrap_or_default()))
                                .unwrap_or_else(|| {
                                    format!(
                                        "It stopped with code {}.",
                                        p["code"]
                                            .as_i64()
                                            .map_or("unknown".into(), |c| c.to_string())
                                    )
                                });
                            app.ask_ended(&run, AskState::Failed, Some(note), cx)
                        }
                        cx.notify()
                    });
                }
            })
            .detach();
        }
        services
    }
    fn ask_ended(
        &mut self,
        id: &str,
        state: AskState,
        note: Option<String>,
        cx: &mut Context<Self>,
    ) {
        // A run that's over leaves the document, even if the agent didn't say so.
        if let Some(session) = self.collab.agents.asks.sessions.remove(id) {
            self.end_session(&session);
        }
        let asks = &mut self.collab.agents.asks.asks;
        if state == AskState::Done && note.is_none() {
            asks.remove(id);
            return;
        }
        if let Some(a) = asks.get_mut(id) {
            a.state = state;
            a.client = None;
            a.note = note;
        }
        // A reply goes after a while; a failure stays until it's read and closed.
        if state == AskState::Done {
            let id = id.to_owned();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(8)).await;
                let _ = this.update(cx, |app, cx| {
                    app.collab.agents.asks.asks.remove(&id);
                    cx.notify()
                });
            })
            .detach();
        }
    }
    /// Stops an ask's agent.
    pub fn stop_ask(&mut self, id: &str, cx: &mut Context<Self>) {
        if !writan_services::agent_launch::agents_stop(id.into()) {
            self.ask_ended(id, AskState::Done, None, cx);
        }
        cx.notify()
    }
    /// The person's selection in a tab, in the words an agent's tools use.
    fn selection_in(&mut self, index: usize) -> String {
        match &mut self.tabs[index] {
            File::Word(t) => word::selection(&t.doc, MAX_TEXT),
            File::Other(n) => match &mut n.model {
                Model::Sheet(s) => {
                    let st = s.selection();
                    let at = json!({ "sheet": s.sheets()[st.sheet].name, "a": [st.anchor.0, st.anchor.1], "f": [st.focus.0, st.focus.1] });
                    sheets::describe_place(&at)
                }
                Model::Slides(v) => {
                    let at = v.collab_presence();
                    let words = if at["e"].is_null() {
                        String::new()
                    } else {
                        v.copy_text()
                    };
                    let place = describe_slides_place(v, &at);
                    if words.is_empty() {
                        place
                    } else {
                        let shown = if words.chars().count() > MAX_TEXT {
                            format!("{}…", words.chars().take(MAX_TEXT).collect::<String>())
                        } else {
                            words
                        };
                        format!("{place}, this text:\n“{shown}”")
                    }
                }
                _ => "not known".into(),
            },
        }
    }
    /// The box at the caret, and the notes that stand in for agents still starting.
    pub fn ask_layer(&self, w: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![];
        let place = |anchor: Point<Pixels>, width: f32| {
            let size = w.viewport_size();
            let left = anchor.x.max(px(12.)).min(size.width - px(width) - px(12.));
            let top = anchor.y.min(size.height - px(64.)).max(px(12.));
            div().absolute().left(left).top(top).w(px(width))
        };
        let active_doc = self.collab.agents.doc_of(self.tabs.get(self.active));
        if let Some(b) = &self.collab.agents.asks.asking {
            let blocked = if !(self.prefs.ai.as_ref().is_some_and(|a| a.agents)
                && self.collab.agents.state == State::On)
            {
                Some("Let agents into your documents in Settings › AI agents first.")
            } else if b.agents.as_ref().is_some_and(Vec::is_empty) {
                Some("Connect an agent in Settings › AI agents first.")
            } else {
                None
            };
            let extra = b.agents.as_ref().map_or(0, |a| a.len().saturating_sub(3)) as f32 * 30.;
            let mut body = col_div()
                .p(px(8.))
                .gap(px(6.))
                .rounded(px(12.))
                .bg(tc().raised)
                .shadow_lg()
                .occlude();
            if let Some(why) = blocked {
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .p(px(4.))
                        .child(div().flex_1().child(why))
                        .child(
                            div()
                                .id("ask-settings")
                                .role(gpui::Role::Button)
                                .aria_label("Open Settings")
                                .text_color(tc().accent)
                                .cursor_pointer()
                                .child("Open Settings")
                                .on_click(cx.listener(|app, _, w, cx| {
                                    app.collab.agents.asks.asking = None;
                                    app.action("Settings", w, cx);
                                })),
                        ),
                );
            } else {
                let mut row = div().flex().items_end().gap(px(8.));
                if let Some(agents) = b.agents.as_ref().filter(|a| a.len() > 1) {
                    let mut pick = div()
                        .flex()
                        .gap(px(2.))
                        .p(px(2.))
                        .rounded(px(9.))
                        .bg(tc().field);
                    for a in agents.iter().copied() {
                        let on = b.agent == Some(a);
                        let agent = known(a).unwrap();
                        pick = pick.child(
                            div()
                                .id(SharedString::from(format!("ask-{a}")))
                                .role(gpui::Role::Button)
                                .aria_label(agent.name)
                                .aria_selected(on)
                                .size(px(28.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(7.))
                                .cursor_pointer()
                                .when(on, |d| d.bg(tc().press))
                                .when(!on, |d| d.opacity(0.55))
                                .child(logo(agent, 16.))
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(agent.product)
                                        .build(w, cx)
                                })
                                .on_click(cx.listener(move |app, _, w, cx| {
                                    if let Some(b) = app.collab.agents.asks.asking.as_mut() {
                                        b.agent = Some(a);
                                        b.input.update(cx, |s, cx| {
                                            s.set_placeholder(
                                                format!("Ask {} to…", agent.name),
                                                w,
                                                cx,
                                            )
                                        });
                                        b.input.focus_handle(cx).focus(w, cx);
                                    }
                                    cx.notify()
                                })),
                        );
                    }
                    row = row.child(pick);
                } else if let Some(a) = b.agent.and_then(known) {
                    row = row.child(
                        div()
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(logo(a, 16.)),
                    );
                }
                let ready =
                    b.agent.is_some() && !b.input.read(cx).value().trim().is_empty() && !b.sending;
                row = row
                    .child(div().flex_1().child(Input::new(&b.input).appearance(false)))
                    .child(
                        div()
                            .id("ask-send")
                            .role(gpui::Role::Button)
                            .aria_label("Send")
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(tc().accent)
                            .when(!ready, |d| d.opacity(0.4))
                            .when(ready, |d| d.cursor_pointer())
                            .child(crate::icons::icon("ArrowUp").text_color(tc().accent_fg))
                            .on_click(cx.listener(|app, _, w, cx| app.send_ask(w, cx))),
                    );
                body = body.child(row);
            }
            if let Some(e) = &b.error {
                body = body.child(
                    div()
                        .px(px(4.))
                        .text_size(px(12.))
                        .text_color(tc().danger)
                        .child(e.clone()),
                );
            }
            out.push(
                div()
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|app, _, _, cx| {
                            // The click goes on to where it landed.
                            app.collab.agents.asks.asking = None;
                            cx.notify()
                        }),
                    )
                    .on_key_down(cx.listener(|app, e: &KeyDownEvent, w, cx| {
                        if e.keystroke.key == "escape" {
                            cx.stop_propagation();
                            app.collab.agents.asks.asking = None;
                            app.focus_editor(w, cx);
                            cx.notify()
                        }
                    }))
                    .child(place(b.anchor, WIDTH + extra).child(
                        body.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                    ))
                    .into_any_element(),
            );
        }
        for a in self.collab.agents.asks.asks.values() {
            if Some(&a.doc) != active_doc.as_ref() {
                continue;
            }
            let Some(agent) = known(a.agent) else {
                continue;
            };
            let text = match a.state {
                AskState::Working => format!("{} is working…", agent.name),
                AskState::Starting => format!("{} is starting…", agent.name),
                AskState::Failed => format!(
                    "{} couldn’t do it. {}",
                    agent.name,
                    a.note.clone().unwrap_or_default()
                ),
                AskState::Done => a.note.clone().unwrap_or_default(),
            };
            let busy = matches!(a.state, AskState::Starting | AskState::Working);
            let id = a.id.clone();
            out.push(
                place(a.anchor, WIDTH)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .p(px(8.))
                            .rounded(px(12.))
                            .bg(tc().raised)
                            .shadow_lg()
                            .occlude()
                            .child(logo(agent, 18.))
                            .child(div().flex_1().child(text))
                            .child(
                                div()
                                    .id(SharedString::from(format!("ask-note-{id}")))
                                    .role(gpui::Role::Button)
                                    .aria_label("Stop")
                                    .size(px(24.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(tc().hover))
                                    .child(if busy {
                                        share_ui::glyph("SquareFill").size(px(10.))
                                    } else {
                                        crate::icons::icon("X").size(px(13.))
                                    })
                                    .tooltip(move |w, cx| {
                                        gpui_component::tooltip::Tooltip::new(if busy {
                                            "Stop"
                                        } else {
                                            "Close"
                                        })
                                        .build(w, cx)
                                    })
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        if busy {
                                            app.stop_ask(&id, cx)
                                        } else {
                                            app.collab.agents.asks.asks.remove(&id);
                                            cx.notify()
                                        }
                                    })),
                            ),
                    )
                    .into_any_element(),
            );
        }
        out
    }
}

/// Where someone is in a presentation, from the person's own presence (no layout needed).
fn describe_slides_place(v: &SlidesView, at: &Value) -> String {
    let infos = v.slide_infos();
    match infos
        .iter()
        .position(|s| Some(s.id.as_str()) == at["slide"].as_str())
    {
        Some(i) => {
            let frames: Vec<String> = at["frames"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|f| format!("\"{f}\""))
                .collect();
            if frames.is_empty() {
                format!("slide {}", i + 1)
            } else {
                format!(
                    "slide {}, shape {}{}",
                    i + 1,
                    frames.join(", "),
                    if at["e"].is_null() { "" } else { ", typing" }
                )
            }
        }
        None => "not known".into(),
    }
}

fn col_div() -> Div {
    div().flex().flex_col()
}

impl Agents {
    /// The document id an open tab has, if agents have seen it.
    pub fn doc_of(&self, f: Option<&File>) -> Option<String> {
        let key = tab_key(f?);
        self.doc_ids
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, d)| d.clone())
    }
}
