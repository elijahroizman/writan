// Updates, as main's src/state/update.ts, src/lib/updater.ts and the title
// bar's update button and panel. The app checks 10 seconds after it starts
// and every 4 hours, on the channel Settings › Updates picks. On Windows and
// macOS a newer version downloads and waits; it installs when you press
// Install and restart, or when you quit. On Linux apt, dnf or pacman installs
// it (desktop/services/src/update.rs).
use crate::{Workspace, icons::icon, tc};
use gpui::{prelude::*, *};
use std::time::Duration;
use writan_services::{remote::client, self_update, update};

const FIRST_CHECK: Duration = Duration::from_secs(10);
const CHECK_EVERY: Duration = Duration::from_secs(4 * 60 * 60);
const RELEASES_PAGE: &str = "https://github.com/elijahroizman/writan/releases";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Downloading,
    Ready,
    Installing,
    Current,
    Error,
}

#[derive(Default)]
pub struct Update {
    pub phase: Phase,
    pub open: bool,
    pub version: Option<String>,
    /// Every release newer than this copy, newest first: version, notes and page.
    pub releases: Vec<(String, String, String)>,
    pub url: Option<String>,
    pub error: Option<String>,
    /// Linux: the package format, and whether its manager can install the update.
    pub linux: Option<(Option<String>, bool)>,
    downloaded: Option<self_update::Downloaded>,
    /// Checks so far, so a changed channel drops what an older check found.
    generation: u64,
}

/// What the panel and button say for a phase, as main's UpdatePanel.
pub fn button_label(phase: Phase) -> &'static str {
    match phase {
        Phase::Checking => "Checking…",
        Phase::Downloading => "Downloading…",
        Phase::Installing => "Updating…",
        Phase::Ready => "Update",
        _ => "Check for updates",
    }
}

/// Whether `version` is newer than this copy.
pub fn newer(version: &str) -> bool {
    version_cmp(version, VERSION) == std::cmp::Ordering::Greater
}

/// Semantic version order, with a nightly before the release of the same number.
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |v: &str| {
        let (base, pre) = v.split_once('-').unwrap_or((v, ""));
        let nums: Vec<u64> = base.split('.').map(|p| p.parse().unwrap_or(0)).collect();
        (nums, pre.to_owned())
    };
    let ((na, pa), (nb, pb)) = (parse(a), parse(b));
    na.cmp(&nb)
        .then_with(|| match (pa.is_empty(), pb.is_empty()) {
            (true, true) => std::cmp::Ordering::Equal,
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            (false, false) => pa.cmp(&pb),
        })
}

fn package_manager(format: Option<&str>) -> &'static str {
    match format {
        Some("rpm") => "dnf",
        Some("pacman") => "pacman",
        _ => "apt",
    }
}

impl Workspace {
    /// Checks on a schedule, in release builds that a person started.
    pub fn schedule_update_checks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if cfg!(debug_assertions) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(FIRST_CHECK).await;
            loop {
                if this
                    .update_in(cx, |this, w, cx| {
                        if matches!(
                            this.update.phase,
                            Phase::Idle | Phase::Current | Phase::Error
                        ) {
                            this.check_updates(w, cx)
                        }
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor().timer(CHECK_EVERY).await;
            }
        })
        .detach()
    }

    /// Looks for a newer version on the chosen channel, and on Windows and
    /// macOS downloads it.
    pub fn check_updates(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let channel = Some(self.prefs.update_channel.clone());
        self.update.generation += 1;
        let generation = self.update.generation;
        self.update.phase = Phase::Checking;
        self.update.error = None;
        self.update.downloaded = None;
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let notes = client::run(update::release_notes(channel.clone())).await;
            let feed = client::run(update::check_update(channel)).await;
            let linux = if cfg!(target_os = "linux") {
                Some(client::run(async { Ok(update::linux_package().await) }).await)
            } else {
                None
            };
            let found = this.update_in(cx, |this, _, cx| {
                if this.update.generation != generation {
                    return None;
                }
                let u = &mut this.update;
                match notes.map(|n| serde_json::to_value(n).unwrap_or_default()) {
                    Ok(n) => {
                        u.version = n["version"].as_str().map(str::to_owned);
                        u.url = n["url"].as_str().map(str::to_owned);
                        u.releases = n["releases"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|r| {
                                let s = |k: &str| r[k].as_str().unwrap_or_default().to_owned();
                                (s("version"), s("notes"), s("url"))
                            })
                            .collect();
                    }
                    Err(e) => u.error = Some(e),
                }
                if let Some(Ok(p)) =
                    linux.map(|p| p.map(|p| serde_json::to_value(p).unwrap_or_default()))
                {
                    let format = p["format"].as_str().map(str::to_owned);
                    let stable = this.prefs.update_channel != "nightly";
                    let ok = p["manager"] == true && (!stable || p["repo"] == true);
                    this.update.linux = Some((format, ok));
                }
                let u = &mut this.update;
                let result = match feed {
                    Ok(Some(feed)) => {
                        u.version = feed["version"]
                            .as_str()
                            .map(str::to_owned)
                            .or(u.version.take());
                        if cfg!(target_os = "linux") {
                            u.phase = if u.linux.as_ref().is_some_and(|l| l.1) {
                                Phase::Ready
                            } else {
                                Phase::Current
                            };
                            None
                        } else {
                            u.phase = Phase::Downloading;
                            Some(feed)
                        }
                    }
                    Ok(None) => {
                        u.phase = Phase::Current;
                        None
                    }
                    Err(e) => {
                        u.phase = Phase::Error;
                        u.error = Some(e);
                        None
                    }
                };
                cx.notify();
                result
            });
            let Ok(Some(feed)) = found else { return };
            let downloaded = client::run(self_update::download(feed)).await;
            let _ = this.update_in(cx, |this, _, cx| {
                if this.update.generation != generation {
                    return;
                }
                match downloaded {
                    Ok(d) => {
                        this.update.phase = Phase::Ready;
                        this.update.downloaded = Some(d);
                    }
                    Err(e) => {
                        this.update.phase = Phase::Error;
                        this.update.error = Some(e)
                    }
                }
                cx.notify()
            });
        })
        .detach()
    }

    /// Installs the update that's ready. On Windows and macOS this quits, and
    /// with `restart` the new version opens. Returns whether one started.
    pub fn install_update(
        &mut self,
        restart: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.update.phase != Phase::Ready {
            return false;
        }
        if cfg!(target_os = "linux") {
            if !restart {
                // apt and dnf ask for a password, so they only run from the button.
                return false;
            }
            let version = self.update.version.clone();
            self.update.phase = Phase::Installing;
            cx.notify();
            cx.spawn_in(w, async move |this, cx| {
                let done = client::run(update::package_upgrade(
                    writan_services::Services::new(|_, _| {}),
                    version,
                ))
                .await;
                let _ = this.update_in(cx, |this, w, cx| match done {
                    Ok(()) => {
                        // The package replaced the executable; open it and quit.
                        if let Ok(exe) = std::env::current_exe() {
                            let _ = std::process::Command::new(exe).spawn();
                        }
                        this.action("Quit", w, cx)
                    }
                    Err(e) => {
                        this.update.phase = Phase::Ready;
                        // pkexec's prompt was dismissed: nothing to say.
                        if !e.ends_with(" was cancelled.") {
                            this.update.error = Some(e)
                        }
                        cx.notify()
                    }
                });
            })
            .detach();
            return true;
        }
        let Some(downloaded) = self.update.downloaded.take() else {
            return false;
        };
        self.update.phase = Phase::Installing;
        match self_update::install(downloaded, restart) {
            Ok(()) => true,
            Err(e) => {
                self.update.phase = Phase::Error;
                self.update.error = Some(e);
                cx.notify();
                false
            }
        }
    }

    /// The title bar's update button.
    pub fn update_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let phase = self.update.phase;
        let busy = matches!(
            phase,
            Phase::Checking | Phase::Downloading | Phase::Installing
        );
        let label: SharedString = match (&self.update.version, phase) {
            (Some(v), Phase::Ready) => format!("Writan {v} is ready to install").into(),
            _ => button_label(phase).into(),
        };
        div()
            .id("update-button")
            .role(Role::Button)
            .aria_label(label)
            .flex()
            .items_center()
            .justify_center()
            .h(px(28.))
            .min_w(px(28.))
            .px(px(if phase == Phase::Ready { 9. } else { 0. }))
            .gap(px(6.))
            .rounded(px(7.))
            .cursor_pointer()
            .text_color(if phase == Phase::Ready {
                tc().accent_fg
            } else {
                tc().fg_faint
            })
            .when(phase == Phase::Ready, |d| d.bg(tc().accent))
            .when(phase != Phase::Ready, |d| {
                d.hover(|s| s.bg(tc().hover).text_color(tc().fg))
            })
            .child(icon(if busy { "RotateCw" } else { "CircleArrowUp" }).size(px(14.)))
            .when(phase == Phase::Ready, |d| d.child("Update"))
            .on_click(cx.listener(|this, _, w, cx| {
                this.update.open = !this.update.open;
                if this.update.open
                    && matches!(
                        this.update.phase,
                        Phase::Idle | Phase::Error | Phase::Current
                    )
                {
                    this.check_updates(w, cx)
                }
                cx.notify()
            }))
    }

    /// The panel under the update button: the release's notes, or every one
    /// this copy missed, and the button that checks again or installs.
    pub fn update_panel(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.update.open {
            return None;
        }
        let u = &self.update;
        let c = tc();
        let latest = u.phase == Phase::Current && !u.version.as_deref().is_some_and(newer);
        let heading = match (u.phase, &u.version) {
            (Phase::Error, None) => "Couldn\u{2019}t check for updates".to_owned(),
            (Phase::Checking, None) => "Checking for updates".to_owned(),
            _ if latest => format!("Writan {VERSION}"),
            (_, Some(v)) => format!("Writan {v}"),
            _ => "Updates".to_owned(),
        };
        let manager = package_manager(u.linux.as_ref().and_then(|l| l.0.as_deref()));
        let detail = match u.phase {
            Phase::Error => u
                .error
                .clone()
                .unwrap_or_else(|| "Couldn\u{2019}t check for updates.".into()),
            Phase::Checking => "Looking at the latest GitHub release".into(),
            Phase::Downloading => "Downloading the update".into(),
            Phase::Installing if cfg!(target_os = "macos") => "Writan will quit and reopen".into(),
            Phase::Installing if cfg!(target_os = "linux") => {
                format!("Installing with {manager}, then Writan reopens")
            }
            Phase::Installing => "The installer will restart Writan".into(),
            Phase::Ready if u.error.is_some() => u.error.clone().unwrap_or_default(),
            Phase::Ready if cfg!(target_os = "linux") => {
                format!("Installs with {manager} after asking for your password")
            }
            Phase::Ready => "Ready to install".into(),
            _ if cfg!(target_os = "linux") && u.version.as_deref().is_some_and(newer) => format!(
                "Writan {} is out. Download it from GitHub.",
                u.version.as_deref().unwrap_or_default()
            ),
            _ if latest => "You\u{2019}re on the latest version".into(),
            _ => "This is the newest release".into(),
        };
        let busy = matches!(
            u.phase,
            Phase::Checking | Phase::Downloading | Phase::Installing
        );
        let action = match u.phase {
            Phase::Ready if cfg!(target_os = "linux") => "Install",
            Phase::Ready => "Install and restart",
            Phase::Error => "Try again",
            _ if busy => button_label(u.phase),
            _ => "Check again",
        };
        let mut notes = div()
            .id("update-notes")
            .flex()
            .flex_col()
            .gap(px(10.))
            .max_h(px(300.))
            .overflow_y_scroll()
            .text_color(c.fg_muted);
        let shown: Vec<_> = if latest || u.releases.is_empty() {
            vec![]
        } else {
            u.releases.iter().take(10).collect()
        };
        for (version, text, _) in &shown {
            notes = notes.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .when(shown.len() > 1, |d| {
                        d.child(div().text_color(c.fg).child(format!("Writan {version}")))
                    })
                    .child(div().child(plain_notes(text))),
            );
        }
        Some(
            div()
                .id("update-panel")
                .role(Role::Dialog)
                .aria_label(SharedString::from(heading.clone()))
                .absolute()
                .top(px(40.))
                .right(px(110.))
                .w(px(360.))
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .rounded(px(12.))
                .bg(c.raised)
                .border_1()
                .border_color(c.line)
                .shadow_lg()
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.update.open = false;
                    cx.notify()
                }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().font_weight(FontWeight::MEDIUM).child(heading))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(c.fg_muted)
                                .child(detail),
                        ),
                )
                .when(!shown.is_empty(), |d| d.child(notes))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .justify_end()
                        .child(
                            div()
                                .id("update-notes-link")
                                .role(Role::Link)
                                .h(px(28.))
                                .px(px(11.))
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .rounded(px(7.))
                                .cursor_pointer()
                                .text_color(c.fg_muted)
                                .hover(|s| s.bg(c.hover).text_color(c.fg))
                                .child("Release notes")
                                .child(icon("MoveUpRight").size(px(12.)))
                                .on_click({
                                    let url = u.url.clone();
                                    cx.listener(move |_, _, _, cx| {
                                        cx.open_url(url.as_deref().unwrap_or(RELEASES_PAGE))
                                    })
                                }),
                        )
                        .child(
                            div()
                                .id("update-action")
                                .role(Role::Button)
                                .aria_label(action)
                                .h(px(28.))
                                .px(px(11.))
                                .flex()
                                .items_center()
                                .rounded(px(7.))
                                .when(busy, |d| d.opacity(0.5))
                                .when(!busy, |d| d.cursor_pointer())
                                .bg(if u.phase == Phase::Ready {
                                    c.accent
                                } else {
                                    c.field
                                })
                                .text_color(if u.phase == Phase::Ready {
                                    c.accent_fg
                                } else {
                                    c.fg
                                })
                                .child(action)
                                .on_click(cx.listener(
                                    move |this, _, w, cx| match this.update.phase {
                                        Phase::Ready => this.action("Install update", w, cx),
                                        Phase::Checking
                                        | Phase::Downloading
                                        | Phase::Installing => {}
                                        _ => this.check_updates(w, cx),
                                    },
                                )),
                        ),
                )
                .into_any_element(),
        )
    }
}

/// Release notes are Markdown. The panel shows them as text, with list
/// markers and headings' hashes taken off.
pub fn plain_notes(markdown: &str) -> String {
    markdown
        .lines()
        .map(|l| {
            let t = l.trim_start();
            let t = t.trim_start_matches('#').trim_start();
            let t = t.replace("**", "");
            match t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
                Some(rest) => format!("• {rest}"),
                None => t,
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::{plain_notes, version_cmp};
    use std::cmp::Ordering::*;

    #[test]
    fn versions_order_as_releases_do() {
        assert_eq!(version_cmp("1.2.0", "1.1.0"), Greater);
        assert_eq!(version_cmp("1.2.0-nightly.202612180000", "1.1.0"), Greater);
        assert_eq!(version_cmp("1.2.0-nightly.202612180000", "1.2.0"), Less);
        assert_eq!(
            version_cmp("1.2.0-nightly.202612190000", "1.2.0-nightly.202612180000"),
            Greater
        );
        assert_eq!(version_cmp("1.10.0", "1.9.0"), Greater);
    }

    #[test]
    fn notes_read_as_text() {
        assert_eq!(
            plain_notes("## Fixes\n- **Faster** open\n* Two"),
            "Fixes\n• Faster open\n• Two"
        );
    }
}
