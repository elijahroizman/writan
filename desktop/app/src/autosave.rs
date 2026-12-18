// Autosave, as main's src/lib/autosave.ts: a few seconds after the last edit,
// a file that already has a place on disk is saved there. Keep typing and it
// still saves every 30 seconds. A file that has never been saved waits for
// Save. Closing a tab or quitting saves what autosave covers first, so only
// the rest ask about unsaved changes.
use super::*;
use crate::recovery::Revision;
use std::time::{Duration, Instant};

/// Keep typing and it still saves at least this often.
const MAX_WAIT: Duration = Duration::from_secs(30);

/// One tab's autosave: the edit it last saw, when the unsaved changes began,
/// when it saves next, and how the last autosave went.
#[derive(Default)]
pub struct Track {
    revision: Option<Revision>,
    since: Option<Instant>,
    due: Option<Instant>,
    pub status: Option<Status>,
    /// A save of this tab is writing on another thread.
    pub saving: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Saved,
    Failed(String),
}

/// Why a tab isn't autosaved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Block {
    Off,
    /// The file has no place on disk yet. Saving it once enables autosave.
    Unsaved,
    /// A PowerPoint 97 file, which saves as .pptx first.
    Legacy,
    /// Two tabs writing one file would overwrite each other's changes.
    Twice,
    /// A file on another computer saves over the network with Save.
    Remote,
    /// Settings › Autosave leaves this kind of file to Save.
    Kind,
}

impl Block {
    pub fn message(self) -> &'static str {
        match self {
            Block::Off => "Autosave is off.",
            Block::Unsaved => "Save this file once. After that, changes autosave.",
            Block::Legacy => "Save this PowerPoint file as .pptx first.",
            Block::Twice => "This file is open in another tab too.",
            Block::Remote => "Files on another computer save with Save.",
            Block::Kind => "Autosave is off for this kind of file in Settings.",
        }
    }
}

impl Track {
    /// Notes the tab's state at a frame. Answers when it saves next, if it does.
    fn note(&mut self, now: Instant, delay: Duration, edit: Option<Revision>) -> Option<Instant> {
        let Some(revision) = edit else {
            self.revision = None;
            self.since = None;
            self.due = None;
            return None;
        };
        if self.revision.as_ref() != Some(&revision) {
            let since = *self.since.get_or_insert(now);
            self.due = Some((now + delay).min(since + MAX_WAIT));
            self.revision = Some(revision);
        }
        self.due
    }
    fn saved(&mut self, status: Status) {
        *self = Track {
            status: Some(status),
            ..Track::default()
        };
    }
}

impl Workspace {
    /// Why tab `i` isn't autosaved, or None when it is.
    pub fn autosave_block(&self, i: usize) -> Option<Block> {
        let t = &self.tabs[i];
        let path = t.path();
        if !self.prefs.autosave {
            Some(Block::Off)
        } else if t.remote().is_some() {
            Some(Block::Remote)
        } else if path.is_none() || t.recovered() {
            Some(Block::Unsaved)
        } else if crate::ui::settings::kind_of(t.name())
            .is_some_and(|k| self.prefs.autosave_kinds.get(k) == Some(&false))
        {
            Some(Block::Kind)
        } else if crate::file::extension(t.name()) == "ppt" {
            Some(Block::Legacy)
        } else if self
            .tabs
            .iter()
            .enumerate()
            .any(|(j, o)| j != i && o.path() == path)
        {
            Some(Block::Twice)
        } else {
            None
        }
    }

    /// Called at each frame: sets when each tab with unsaved changes saves.
    pub fn schedule_autosave(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let delay = Duration::from_secs(self.prefs.autosave_delay);
        let mut next: Option<Instant> = None;
        for i in 0..self.tabs.len() {
            let edit = (self.autosave_block(i).is_none() && self.tabs[i].dirty(cx))
                .then(|| self.tabs[i].revision(cx));
            if let Some(due) = self.tabs[i].autosave_mut().note(now, delay, edit) {
                next = Some(next.map_or(due, |n| n.min(due)));
            }
        }
        let Some(next) = next else { return };
        if self.autosave_at.is_some_and(|at| at <= next) {
            return;
        }
        self.autosave_at = Some(next);
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(next.saturating_duration_since(Instant::now()))
                .await;
            let _ = weak.update(cx, |a, cx| {
                a.autosave_at = None;
                let now = Instant::now();
                let wait = Duration::from_secs(a.prefs.autosave_delay);
                for i in 0..a.tabs.len() {
                    if a.tabs[i].autosave_mut().due.is_some_and(|d| d <= now) {
                        // Mid-entry: try again after the delay, as main's retryWhenIdle.
                        if a.autosave_busy(i) {
                            a.tabs[i].autosave_mut().due = Some(now + wait);
                        } else {
                            a.autosave_in_background(i, cx);
                        }
                    }
                }
                // Draws again, which schedules what is still waiting.
                cx.notify()
            });
        })
        .detach();
    }

    /// Whether tab `i` is in the middle of an entry that a save would cut
    /// short: a word being composed with an input method, a cell, a PDF
    /// form field or text box being typed. Or its last save is still writing.
    fn autosave_busy(&self, i: usize) -> bool {
        let f = &self.tabs[i];
        f.autosave().saving
            || match f {
                File::Word(t) => t.marked.is_some(),
                File::Other(n) => match &n.model {
                    Model::Sheet(s) => s.edit.is_some(),
                    Model::Picture(p) => p.view.editing.is_some() || p.view.draft.is_some(),
                    _ => false,
                },
            }
    }

    /// Autosaves tab `i` from the timer: the file is serialized here and
    /// written on another thread, so a slow disk never stops the window.
    /// What is being typed stays open and waits for the next save.
    fn autosave_in_background(&mut self, i: usize, cx: &mut Context<Self>) {
        if !self.tabs[i].dirty(cx) || self.autosave_block(i).is_some() {
            return;
        }
        let versions = self.prefs.versions();
        let write = match self.tabs[i].prepare_save(false, versions.as_deref(), cx) {
            Ok(write) => write,
            Err(e) => {
                return self.tabs[i]
                    .autosave_mut()
                    .saved(Status::Failed(e.to_string()));
            }
        };
        self.tabs[i].autosave_mut().saving = true;
        let id = write.id;
        cx.spawn(async move |weak, cx| {
            let (revision, result) = cx
                .background_executor()
                .spawn(async move { write.run() })
                .await;
            let _ = weak.update(cx, |a, cx| {
                let Some(i) = a.tab_index(id) else { return };
                let status = match result {
                    Ok(warning) => {
                        if let Some(warning) = a.tabs[i].finish_save(&revision, warning, cx) {
                            a.status = warning
                        }
                        a.autosaved(i);
                        Status::Saved
                    }
                    Err(e) => Status::Failed(e.to_string()),
                };
                a.tabs[i].autosave_mut().saved(status);
                cx.notify()
            });
        })
        .detach();
    }

    /// Autosaves count once per file in a session, as main counts automatic actions.
    fn autosaved(&mut self, i: usize) {
        if let Some(path) = self.tabs[i].path().cloned()
            && self.analytics.autosaved.insert(path)
        {
            let kind = crate::analytics::kind(self.tabs[i].name());
            self.track(
                "document_saved",
                serde_json::json!({ "kind": kind, "autosave": true }),
            );
        }
    }

    /// Saves tab `i` now, if autosave covers it and it has changes, before
    /// it closes or the app quits. Answers whether it has none left.
    pub fn autosave(&mut self, i: usize, cx: &mut Context<Self>) -> bool {
        if !self.tabs[i].dirty(cx) {
            return true;
        }
        if self.autosave_block(i).is_some() {
            return false;
        }
        let versions = self.prefs.versions();
        let status = match self.tabs[i].save(None, versions.as_deref(), cx) {
            Ok(warning) => {
                if let Some(warning) = warning {
                    self.status = warning
                }
                self.autosaved(i);
                Status::Saved
            }
            Err(e) => Status::Failed(e.to_string()),
        };
        self.tabs[i].autosave_mut().saved(status);
        !self.tabs[i].dirty(cx)
    }

    /// Saves every tab autosave covers, before closing or quitting.
    pub fn flush_autosave(&mut self, cx: &mut Context<Self>) {
        for i in 0..self.tabs.len() {
            self.autosave(i, cx);
        }
    }

    /// The active tab's autosave state in the title bar: where it saves, how
    /// the last autosave went, or why it doesn't autosave.
    pub fn autosave_chip(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let i = self.active;
        let t = self.tabs.get(i)?;
        let block = self.autosave_block(i);
        let dirty = t.dirty(cx);
        let path = t
            .path()
            .map(|p| crate::ui::word_inspector::home_path(p))
            .unwrap_or_default();
        // A picture out of a document saves back into it, as on main.
        let owner = self.picture_owner(i);
        let picture = owner.as_ref().map(|o| {
            if dirty {
                format!("Save to {o}")
            } else {
                format!("In {o}")
            }
        });
        let (name, text, tip): (&str, &str, String) = match (block, &t.autosave().status) {
            _ if let Some(o) = &owner => (
                if dirty { "Save" } else { "Check" },
                "",
                format!(
                    "Press {}S to put the picture back in \u{201c}{o}\u{201d}.",
                    if cfg!(target_os = "macos") {
                        "⌘"
                    } else {
                        "Ctrl+"
                    }
                ),
            ),
            (Some(Block::Unsaved), _) => (
                "Save",
                "Save to enable autosave",
                format!("{} Click to save.", Block::Unsaved.message()),
            ),
            (Some(Block::Legacy), _) => (
                "Save",
                "Save as .pptx to autosave",
                Block::Legacy.message().into(),
            ),
            (Some(b), _) => ("Save", "Not autosaved", b.message().into()),
            (None, Some(Status::Failed(e))) => ("X", "Couldn’t autosave", e.clone()),
            (None, Some(Status::Saved)) if !dirty => {
                ("Check", "Saved", format!("Autosaves to {path}"))
            }
            (None, _) => ("Save", "", format!("Autosaves to {path}")),
        };
        let clickable = picture.is_some() || matches!(block, Some(Block::Unsaved | Block::Legacy));
        let text: SharedString = picture.map_or(text.into(), SharedString::from);
        let tip = SharedString::from(tip);
        Some(
            row()
                .id("autosave")
                .h(px(28.))
                .px(px(6.))
                .gap(px(5.))
                .rounded(px(7.))
                .text_size(px(12.))
                .text_color(if text.as_ref() == "Couldn’t autosave" {
                    tc().danger
                } else {
                    tc().fg_faint
                })
                .child(icon(name).size(px(14.)))
                .when(!text.is_empty(), |s| s.child(text))
                .when(clickable, |s| {
                    s.cursor_pointer()
                        .hover(|s| s.bg(tc().hover).text_color(tc().fg))
                        .on_click(cx.listener(|a, _, w, cx| {
                            a.action(
                                if a.tabs
                                    .get(a.active)
                                    .is_some_and(|t| crate::file::extension(t.name()) == "ppt")
                                {
                                    "Save As"
                                } else {
                                    "Save"
                                },
                                w,
                                cx,
                            )
                        }))
                })
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn it_saves_after_the_delay_and_at_least_every_thirty_seconds() {
        let start = Instant::now();
        let delay = Duration::from_secs(3);
        let mut t = Track::default();
        assert_eq!(t.note(start, delay, None), None);
        assert_eq!(
            t.note(start, delay, Some(Revision::Office(1))),
            Some(start + delay)
        );
        // A frame without a new edit keeps the time.
        let later = start + Duration::from_secs(1);
        assert_eq!(
            t.note(later, delay, Some(Revision::Office(1))),
            Some(start + delay)
        );
        // Each edit moves it on, until thirty seconds after the first.
        let typing = start + Duration::from_secs(29);
        assert_eq!(
            t.note(typing, delay, Some(Revision::Office(2))),
            Some(start + MAX_WAIT)
        );
        // Saved or undone back to the file: nothing waits.
        assert_eq!(t.note(typing, delay, None), None);
        t.saved(Status::Saved);
        assert_eq!(t.status, Some(Status::Saved));
        assert_eq!(
            t.note(typing, delay, Some(Revision::Office(3))),
            Some(typing + delay)
        );
    }
}
