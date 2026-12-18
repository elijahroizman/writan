// Settings › AI agents, as main's AiSettings.tsx: letting AI agents into open documents through
// Writan's MCP server, and setting that up in the agent someone uses. The first-run setup's AI
// agents step (main's Setup.tsx AgentsStep) uses the same rows.
use super::settings::{Variant, btn, on, row_of, section, switch};
use super::*;
use crate::sharing::agents::{AGENTS, AiSettings, State, logo, new_token};
use std::collections::HashMap;
use writan_services::{collab, remote::client};

/// What the page has found out, and what it's doing.
#[derive(Default)]
pub struct AiPage {
    /// What Writan has put in each agent: its MCP server, and whether the agent is there.
    installed: HashMap<&'static str, (bool, bool)>,
    busy: HashMap<&'static str, &'static str>,
    errors: HashMap<&'static str, String>,
    tailnet: Option<collab::tailnet::Tailnet>,
    tailnet_busy: bool,
    tailnet_error: Option<String>,
    cli: Option<serde_json::Value>,
    cli_busy: bool,
    copied: Option<&'static str>,
    /// When the page was last drawn: one drawn again after a gap checks everything again.
    seen: std::cell::Cell<Option<std::time::Instant>>,
}

/// An MCP address with most of its secret hidden, for showing on screen.
fn masked(url: &str) -> String {
    match url.find("/mcp/") {
        Some(i) => {
            let start = i + 5;
            let rest = &url[start..];
            let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            let keep: String = rest[..end].chars().take(4).collect();
            format!("{}{keep}••••••{}", &url[..start], &rest[end..])
        }
        None => url.to_owned(),
    }
}

impl Workspace {
    fn ai_now(&self) -> AiSettings {
        self.prefs.ai.clone().unwrap_or(AiSettings {
            agents: true,
            token: String::new(),
            messages: true,
            background: false,
        })
    }
    fn set_ai_with(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut AiSettings),
    ) {
        let mut ai = self.ai();
        f(&mut ai);
        self.set_ai(ai, w, cx);
    }
    /// Checks each agent, Tailscale and the command again.
    pub fn refresh_ai_page(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut installed = HashMap::new();
            for a in &AGENTS {
                if let Ok(i) =
                    client::run(writan_services::agents::agents_installed(a.id.into())).await
                {
                    installed.insert(a.id, (i.mcp, i.present));
                }
            }
            let tailnet = client::run(async { Ok::<_, String>(collab::agents_tailnet().await) })
                .await
                .unwrap_or_default();
            let cli = serde_json::to_value(writan_services::cli::cli_status(
                writan_services::Services::new(|_, _| {}),
            ))
            .ok();
            let _ = this.update(cx, |app, cx| {
                let page = &mut app.panels.ai_page;
                page.installed = installed;
                page.tailnet = Some(tailnet);
                page.cli = cli;
                cx.notify()
            });
        })
        .detach();
    }
    fn agent_job(
        &mut self,
        id: &'static str,
        what: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let url = self.collab.agents.local.clone().unwrap_or_default();
        self.panels.ai_page.busy.insert(id, what);
        self.panels.ai_page.errors.remove(id);
        cx.spawn_in(w, async move |this, cx| {
            let result = if what == "connect" {
                client::run(writan_services::agents::agents_install_mcp(id.into(), url)).await
            } else {
                client::run(writan_services::agents::agents_remove(id.into())).await
            };
            let _ = this.update_in(cx, |app, _, cx| {
                app.panels.ai_page.busy.remove(id);
                if let Err(e) = result {
                    app.panels.ai_page.errors.insert(id, e);
                }
                app.refresh_ai_page(cx);
                cx.notify()
            });
        })
        .detach();
    }
    fn remove_agent(&mut self, id: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        let product = crate::sharing::agents::known(id).map_or(id, |a| a.product);
        let ask = crate::prompt::Ask::confirm(
            format!("Remove Writan from {product}?"),
            Some(&format!(
                "Takes Writan’s MCP server back out of {product}. Everything else stays."
            )),
            "Remove",
            true,
        );
        self.ask(ask, w, cx, move |app, answer, w, cx| {
            if answer == 1 {
                app.agent_job(id, "remove", w, cx)
            }
        });
    }
    fn copy_ai(&mut self, what: &'static str, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.panels.ai_page.copied = Some(what);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |app, cx| {
                app.panels.ai_page.copied = None;
                cx.notify()
            });
        })
        .detach();
    }
    fn set_tailnet(&mut self, turn_on: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.panels.ai_page.tailnet_busy = true;
        self.panels.ai_page.tailnet_error = None;
        let services = writan_services::Services::new(|event, data| {
            if event == "tailnet-auth-url"
                && let Some(url) = data.as_str()
            {
                let _ = std::process::Command::new(if cfg!(windows) {
                    "explorer"
                } else if cfg!(target_os = "macos") {
                    "open"
                } else {
                    "xdg-open"
                })
                .arg(url)
                .spawn();
            }
        });
        cx.spawn_in(w, async move |this, cx| {
            let r = client::run(collab::agents_tailnet_set(services, turn_on)).await;
            let _ = this.update(cx, |app, cx| {
                let page = &mut app.panels.ai_page;
                page.tailnet_busy = false;
                match r {
                    Ok(t) => page.tailnet = Some(t),
                    Err(e) => page.tailnet_error = Some(e),
                }
                cx.notify()
            });
        })
        .detach();
    }
    fn install_command(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.panels.ai_page.cli_busy = true;
        cx.spawn_in(w, async move |this, cx| {
            let r = client::run(writan_services::cli::cli_install(
                writan_services::Services::new(|_, _| {}),
            ))
            .await;
            let _ = this.update_in(cx, |app, w, cx| {
                app.panels.ai_page.cli_busy = false;
                if let Err(e) = r {
                    let ask = crate::prompt::Ask::error("Couldn’t install the command")
                        .message(e)
                        .cancel("OK");
                    app.ask(ask, w, cx, |_, _, _, _| {});
                }
                app.refresh_ai_page(cx);
            });
        })
        .detach();
    }

    /// One agent: Connect adds Writan's MCP server to it, and then it says Connected.
    fn agent_row(
        &self,
        a: &'static crate::sharing::agents::Agent,
        cx: &Context<Self>,
    ) -> AnyElement {
        let page = &self.panels.ai_page;
        let (connected, present) = page.installed.get(a.id).copied().unwrap_or((false, true));
        let busy = page.busy.get(a.id).copied();
        let hint = page
            .errors
            .get(a.id)
            .cloned()
            .or_else(|| (!present && !connected).then(|| "Not installed".into()));
        let id = a.id;
        let control = if connected {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_color(tc().success)
                        .child(icon("Check").size(px(14.)).text_color(tc().success))
                        .child("Connected"),
                )
                .child(btn(
                    SharedString::from(format!("remove-{id}")),
                    if busy == Some("remove") {
                        "Removing…"
                    } else {
                        "Remove"
                    },
                    Variant::Quiet,
                    busy.is_none(),
                    cx,
                    on(move |app, w, cx| app.remove_agent(id, w, cx)),
                ))
        } else {
            div().child(btn(
                SharedString::from(format!("connect-{id}")),
                if busy == Some("connect") {
                    "Connecting…"
                } else {
                    "Connect"
                },
                Variant::Plain,
                busy.is_none(),
                cx,
                on(move |app, w, cx| app.agent_job(id, "connect", w, cx)),
            ))
        };
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .pl(px(16.))
            .child(
                div()
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(logo(a, 20.)),
            )
            .child(
                div()
                    .flex_1()
                    .child(row_of(a.product, hint, Some(control.into_any_element()))),
            )
            .into_any_element()
    }

    pub fn settings_ai(&self, cx: &Context<Self>) -> Div {
        let page = &self.panels.ai_page;
        // Opened again: check everything again.
        let fresh = page
            .seen
            .get()
            .is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(2));
        page.seen.set(Some(std::time::Instant::now()));
        if fresh {
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |app, cx| app.refresh_ai_page(cx));
            })
            .detach();
        }
        let ai = self.ai_now();
        let status = &self.collab.agents;
        let live = ai.agents && status.state == State::On;
        let mut out = div().flex().flex_col().gap(px(28.));
        if live && let Some(local) = status.local.clone() {
            let mut rows: Vec<AnyElement> = AGENTS.iter().map(|a| self.agent_row(a, cx)).collect();
            let copied = page.copied == Some("agents");
            let url = local.clone();
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .pl(px(16.))
                    .child(
                        div()
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(crate::sharing::share_ui::glyph("Bot").size(px(18.))),
                    )
                    .child(
                        div().flex_1().child(row_of(
                            "Another AI",
                            Some("Add the address as a remote MCP server.".into()),
                            Some(
                                btn(
                                    "copy-agents",
                                    if copied { "Copied" } else { "Copy address" },
                                    Variant::Plain,
                                    true,
                                    cx,
                                    on(move |app, _, cx| app.copy_ai("agents", url.clone(), cx)),
                                )
                                .into_any_element(),
                            ),
                        )),
                    )
                    .into_any_element(),
            );
            out = out.child(section("Agents", Some("Connect adds Writan’s MCP server. Start a new session in the agent afterwards.".into()), None, rows));
        }
        let mut perms: Vec<AnyElement> = vec![];
        let error = (ai.agents && status.state == State::Error)
            .then(|| status.message.clone().unwrap_or_default());
        let control = if ai.agents && status.state == State::Starting {
            div()
                .text_color(tc().fg_faint)
                .child("Starting…")
                .into_any_element()
        } else {
            switch(
                "ai-agents",
                ai.agents,
                "Let agents into your documents",
                true,
                cx,
                on(|app, w, cx| app.set_ai_with(w, cx, |a| a.agents = !a.agents)),
            )
            .into_any_element()
        };
        perms.push(row_of(
            "Let agents into your documents",
            Some(match error {
                Some(e) => format!(
                    "Agents such as Claude Code and Codex join the documents you have open. {e}"
                ),
                None => {
                    "Agents such as Claude Code and Codex join the documents you have open.".into()
                }
            }),
            Some(control),
        ));
        if ai.agents {
            perms.push(row_of(
                "Run MCP in the background",
                Some("Keep MCP running after you quit and start it at login so agents can open Writan.".into()),
                Some(switch("ai-background", ai.background, "Run MCP in the background", true, cx, on(|app, w, cx| app.set_ai_with(w, cx, |a| a.background = !a.background))).into_any_element()),
            ));
        }
        perms.push(row_of(
            "Let agents message each other",
            Some(
                "They split up the work in the document’s chat, which everyone in it can read."
                    .into(),
            ),
            Some(
                switch(
                    "ai-messages",
                    ai.messages,
                    "Let agents message each other",
                    true,
                    cx,
                    on(|app, w, cx| app.set_ai_with(w, cx, |a| a.messages = !a.messages)),
                )
                .into_any_element(),
            ),
        ));
        out = out.child(section("Permissions", None, None, perms));
        if live && let Some(local) = status.local.clone() {
            let mut rows = vec![];
            let copied = page.copied == Some("address");
            let url = local.clone();
            rows.push(row_of(
                "Address",
                Some(masked(&local)),
                Some(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(btn("copy-address", if copied { "Copied" } else { "Copy address" }, Variant::Plain, true, cx, on(move |app, _, cx| app.copy_ai("address", url.clone(), cx))))
                        .child(btn("new-address", "New address", Variant::Plain, true, cx, on(|app, w, cx| {
                            let ask = crate::prompt::Ask::confirm("Make a new address?", Some("Agents set up with the current address won’t be able to connect until you set them up again."), "New Address", false);
                            app.ask(ask, w, cx, |app, answer, w, cx| {
                                if answer == 1 {
                                    app.set_ai_with(w, cx, |a| a.token = new_token())
                                }
                            });
                        })))
                        .into_any_element(),
                ),
            ));
            // One button that lets agents on your other devices in through Tailscale.
            if let Some(t) = page.tailnet.as_ref().filter(|t| t.installed) {
                let url =
                    t.on.then(|| t.url.clone())
                        .flatten()
                        .map(|u| format!("{u}/mcp/{}", ai.token));
                let hint = match (&url, &page.tailnet_error) {
                    (_, Some(e)) => e.clone(),
                    (Some(u), _) => masked(u),
                    (None, _) if !t.running => "Tailscale isn’t connected.".into(),
                    (None, _) if page.tailnet_busy => {
                        "If Tailscale asks, finish in your browser.".into()
                    }
                    _ => "For agents on your other devices.".into(),
                };
                let busy = page.tailnet_busy;
                let mut control = div().flex().gap(px(6.));
                if let Some(u) = url.clone() {
                    let copied = page.copied == Some("tailnet");
                    control = control
                        .child(btn(
                            "copy-tailnet",
                            if copied { "Copied" } else { "Copy" },
                            Variant::Plain,
                            true,
                            cx,
                            on(move |app, _, cx| app.copy_ai("tailnet", u.clone(), cx)),
                        ))
                        .child(btn(
                            "tailnet-off",
                            "Turn off",
                            Variant::Quiet,
                            !busy,
                            cx,
                            on(|app, w, cx| app.set_tailnet(false, w, cx)),
                        ));
                } else {
                    control = control.child(btn(
                        "tailnet-on",
                        if busy {
                            "Sharing…"
                        } else {
                            "Share on Tailscale"
                        },
                        Variant::Plain,
                        !busy && t.running,
                        cx,
                        on(|app, w, cx| app.set_tailnet(true, w, cx)),
                    ));
                }
                rows.push(row_of(
                    "On Tailscale",
                    Some(hint),
                    Some(control.into_any_element()),
                ));
            }
            // The writan command runs this server (writan mcp) and says where it is (writan status).
            if let Some(cli) = &page.cli {
                let usable = cli["installed"] == true && cli["outdated"] != true;
                let offer = !usable && cli["supported"] == true && cli["taken"] != true;
                let control = offer.then(|| {
                    btn(
                        "install-command",
                        if page.cli_busy {
                            "Installing…"
                        } else if cli["outdated"] == true {
                            "Update command"
                        } else {
                            "Install command"
                        },
                        Variant::Plain,
                        !page.cli_busy,
                        cx,
                        on(|app, w, cx| app.install_command(w, cx)),
                    )
                    .into_any_element()
                });
                rows.push(row_of("Command line", Some("writan status shows this address. writan mcp runs the server in your terminal.".into()), control));
            }
            out = out.child(section(
                "MCP server",
                Some("Anyone with the address can edit the documents you have open.".into()),
                None,
                rows,
            ));
        }
        out
    }
}

impl Workspace {
    /// The first-run setup's AI agents step: each agent with its Connect button, as main's
    /// Setup.tsx AgentsStep. Agents are on from the first start, as on main.
    pub fn setup_agents(&self, cx: &Context<Self>) -> Div {
        let page = &self.panels.ai_page;
        let fresh = page
            .seen
            .get()
            .is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(2));
        page.seen.set(Some(std::time::Instant::now()));
        if fresh {
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |app, cx| app.refresh_ai_page(cx));
            })
            .detach();
        }
        let mut list = div().flex().flex_col();
        if self.collab.agents.state != State::On {
            return list.child(div().text_color(tc().fg_muted).child(
                match self.collab.agents.state {
                    State::Error => self.collab.agents.message.clone().unwrap_or_default(),
                    _ => "Starting Writan’s MCP server…".into(),
                },
            ));
        }
        for a in &AGENTS {
            list = list.child(self.agent_row(a, cx));
        }
        list
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn addresses_hide_their_secret() {
        assert_eq!(
            super::masked("http://127.0.0.1:4/mcp/abcdefgh?x"),
            "http://127.0.0.1:4/mcp/abcd••••••?x"
        );
    }
}
