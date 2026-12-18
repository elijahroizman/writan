// One slide's history, in place of the inspector, as main's PartHistory.tsx:
// the slide as it was at each saved version where it changed, newest first,
// and Restore, which puts back just that slide as one undoable change. A
// slide is the same slide in every version where it is in the same part
// (`ppt/slides/slide3.xml`), as lib/partHistory.ts finds it.
//
// Each version's hash of a slide is kept while the tab is open, at most
// MAX_STATES of them, so opening the history again reads no version again.
use super::*;
use office_slides::view::SlidesView;
use office_slides::view::history::RestoreError;
use writan_history::Version;

/// Hashes kept per tab, as main's MAX_PARTS.
pub const MAX_STATES: usize = 2_000;

/// Each version's hash of a slide, by version id and slide id, least recently used first.
#[derive(Default)]
pub struct States(Vec<((String, String), Option<u64>)>);

impl States {
    fn get(&mut self, key: &(String, String)) -> Option<Option<u64>> {
        let i = self.0.iter().position(|(k, _)| k == key)?;
        let entry = self.0.remove(i);
        let state = entry.1;
        self.0.push(entry);
        Some(state)
    }
    fn put(&mut self, key: (String, String), state: Option<u64>) {
        self.0.retain(|(k, _)| *k != key);
        self.0.push((key, state));
        if self.0.len() > MAX_STATES {
            self.0.remove(0);
        }
    }
    #[cfg(test)]
    fn len(&self) -> usize {
        self.0.len()
    }
}

/// A point on the slide's timeline: the version where it became `state`.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub version: Version,
    /// The slide's hash, or `None` where the version hasn't got it.
    pub state: Option<u64>,
}

impl Change {
    /// Who made it, in short, for the list of changes.
    pub fn who_short(&self) -> &'static str {
        match self.version.source.as_str() {
            "original" => "Before Writan",
            "outside" => "Another app",
            _ => "You",
        }
    }
    /// Who made it, as main's sourceNote says.
    pub fn who(&self) -> &'static str {
        match self.version.source.as_str() {
            "original" => "Before Writan first saved it",
            "outside" => "Changed in another app",
            _ => "You",
        }
    }
}

/// The slide drawn from a version.
pub struct Preview {
    pub version: String,
    pub shown: Result<(Box<SlidesView>, usize), String>,
    pub styles: Vec<office_engine::style::PaintStyle>,
}

pub struct SlideHistory {
    /// The slide's id: its part in the file.
    pub part: String,
    pub number: usize,
    /// Its changes, newest first, as far as they are read.
    pub changes: Option<Vec<Change>>,
    /// Versions read and how many there are, while reading.
    pub read: Option<(usize, usize)>,
    /// The change picked, newest first.
    pub index: usize,
    pub message: Option<String>,
    pub preview: Option<Preview>,
    /// Bumped to read the versions again, so an older read stops.
    generation: u64,
    busy: bool,
    /// The slide's hash now, and the revision it is for.
    live: Option<(u64, Option<u64>)>,
    was_dirty: bool,
}

/// The changes, newest first: each version (newest first in `versions`) where
/// the slide became something it wasn't in the version before. A slide's part
/// can be taken by another slide once it's gone, so its history goes back only
/// to the newest version without it.
pub fn fold(versions: &[Version], states: &[Option<u64>]) -> Vec<Change> {
    let mut versions = versions;
    let mut states = states;
    if let Some(gap) =
        (0..states.len()).find(|&i| states[i].is_none() && states[..i].iter().any(Option::is_some))
    {
        versions = &versions[..=gap];
        states = &states[..=gap];
    }
    let mut out: Vec<Change> = Vec::new();
    for i in (0..versions.len()).rev() {
        let older = states.get(i + 1).copied();
        if older.is_none() && i + 1 >= versions.len() && states[i].is_none() {
            continue;
        }
        if i + 1 < versions.len() && older == Some(states[i]) {
            continue;
        }
        if out.is_empty() && states[i].is_none() {
            continue;
        }
        out.push(Change {
            version: versions[i].clone(),
            state: states[i],
        });
    }
    out.reverse();
    out
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// "Today at 10:27", "Yesterday at 9:05", "18 Nov at 10:39", as main's PartHistory says it.
pub fn when(ms: u64, now_ms: u64) -> String {
    let offset = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    let at = |ms: u64| {
        time::OffsetDateTime::from_unix_timestamp((ms / 1000) as i64)
            .unwrap_or(time::OffsetDateTime::UNIX_EPOCH)
            .to_offset(offset)
    };
    let (d, today) = (at(ms), at(now_ms));
    let day = if d.date() == today.date() {
        "Today".to_owned()
    } else if today.date().previous_day() == Some(d.date()) {
        "Yesterday".to_owned()
    } else if d.year() == today.year() {
        format!("{} {}", d.day(), MONTHS[d.month() as usize - 1])
    } else {
        format!(
            "{} {} {}",
            d.day(),
            MONTHS[d.month() as usize - 1],
            d.year()
        )
    };
    format!("{day} at {}:{:02}", d.hour(), d.minute())
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn root() -> Option<std::path::PathBuf> {
    crate::storage::history_dir()
}

fn read(path: &std::path::Path, id: &str) -> Result<Vec<u8>, String> {
    let root = root().ok_or("No profile directory")?;
    writan_history::read(&root, path.to_string_lossy().into_owned(), id.into())
}

impl Workspace {
    fn slide_tab(
        &mut self,
    ) -> Option<(
        &mut SlidesView,
        &mut crate::slides::SlideUi,
        Option<std::path::PathBuf>,
    )> {
        let n = self.tabs.get_mut(self.active).and_then(File::native)?;
        let path = n.path.clone();
        let Model::Slides(v) = &mut n.model else {
            return None;
        };
        Some((v, &mut n.slides, path))
    }

    /// Opens slide `index`'s history, as main's showPartHistory does.
    pub fn open_slide_history(
        &mut self,
        index: usize,
        path: Option<std::path::PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if path.is_none() {
            drop(crate::prompt::ask(
                crate::prompt::Ask::notice(
                    "No versions yet",
                    Some(
                        "Save this document first. Writan keeps a version each time you save a file.",
                    ),
                ),
                w,
                cx,
            ));
            return;
        }
        if !self.prefs.history {
            let answer = crate::prompt::ask(
                crate::prompt::Ask::info(
                    "Version history is off, so Writan isn\u{2019}t keeping copies when you save. Turn it on?",
                )
                .cancel("Cancel")
                .primary("Turn On"),
                w,
                cx,
            );
            cx.spawn_in(w, async move |this, cx| {
                if answer.await == 1 {
                    let _ = this.update_in(cx, |a, w, cx| {
                        a.prefs.history = true;
                        a.save_preferences();
                        a.show_slide_history(index, w, cx)
                    });
                }
            })
            .detach();
            return;
        }
        self.show_slide_history(index, w, cx)
    }

    fn show_slide_history(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some((v, ui, _)) = self.slide_tab() else {
            return;
        };
        let Some(part) = v.slide_id(index) else {
            return;
        };
        ui.history = Some(SlideHistory {
            part,
            number: index + 1,
            changes: None,
            read: None,
            index: 0,
            message: None,
            preview: None,
            generation: 0,
            busy: false,
            live: None,
            was_dirty: v.is_dirty(),
        });
        self.read_slide_versions(w, cx)
    }

    /// Reads each version's hash of the slide, newest first, showing what is
    /// known every few versions.
    fn read_slide_versions(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let Some((_, ui, Some(path))) = self.slide_tab() else {
            return;
        };
        let Some(h) = &mut ui.history else { return };
        h.generation += 1;
        let generation = h.generation;
        let part = h.part.clone();
        let root = root();
        let key = path.to_string_lossy().into_owned();
        let versions = root
            .as_ref()
            .and_then(|r| writan_history::list(r, key.clone()).ok())
            .unwrap_or_default();
        cx.spawn_in(w, async move |this, cx| {
            let mut states = Vec::with_capacity(versions.len());
            for (i, version) in versions.iter().enumerate() {
                let cache_key = (version.id.clone(), part.clone());
                let known = this
                    .update(cx, |a, _| {
                        let n = a.tabs.get_mut(index).and_then(File::native)?;
                        let current = n.slides.history.as_ref()?.generation == generation;
                        current.then(|| n.slides.history_states.get(&cache_key))
                    })
                    .ok()
                    .flatten();
                let Some(known) = known else { return };
                let state = match known {
                    Some(state) => state,
                    None => {
                        let (root, key, id, part) =
                            (root.clone(), key.clone(), version.id.clone(), part.clone());
                        cx.background_executor()
                            .spawn(async move {
                                let root = root?;
                                let bytes = writan_history::read(&root, key, id).ok()?;
                                office_slides::view::history::slide_state(&bytes, &part)
                                    .ok()
                                    .flatten()
                            })
                            .await
                    }
                };
                states.push(state);
                let last = i + 1 == versions.len();
                if i % 4 == 3 || last {
                    let shown = fold(&versions[..=i], &states);
                    let done = this
                        .update_in(cx, |a, w, cx| {
                            let Some(n) = a.tabs.get_mut(index).and_then(File::native) else {
                                return false;
                            };
                            let ui = &mut n.slides;
                            ui.history_states.put(cache_key.clone(), state);
                            let Some(h) =
                                ui.history.as_mut().filter(|h| h.generation == generation)
                            else {
                                return false;
                            };
                            h.changes = Some(shown);
                            h.read = (!last).then_some((i + 1, versions.len()));
                            h.index = h
                                .index
                                .min(h.changes.as_ref().map_or(0, |c| c.len().saturating_sub(1)));
                            a.load_slide_preview(w, cx);
                            a.redraw(w, cx);
                            true
                        })
                        .unwrap_or(false);
                    if !done {
                        return;
                    }
                } else {
                    let _ = this.update(cx, |a, _| {
                        if let Some(n) = a.tabs.get_mut(index).and_then(File::native) {
                            n.slides.history_states.put(cache_key, state)
                        }
                    });
                }
            }
            if versions.is_empty() {
                let _ = this.update_in(cx, |a, w, cx| {
                    if let Some((_, ui, _)) = a.slide_tab()
                        && let Some(h) = ui.history.as_mut().filter(|h| h.generation == generation)
                    {
                        h.changes = Some(Vec::new());
                        h.read = None;
                    }
                    a.redraw(w, cx)
                });
            }
        })
        .detach()
    }

    /// Draws the picked change's version of the slide, reading it once.
    fn load_slide_preview(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let Some((_, ui, Some(path))) = self.slide_tab() else {
            return;
        };
        let Some(h) = &mut ui.history else { return };
        let Some(change) = h.changes.as_ref().and_then(|c| c.get(h.index)) else {
            return;
        };
        if change.state.is_none() {
            h.preview = None;
            return;
        }
        let id = change.version.id.clone();
        if h.preview.as_ref().is_some_and(|p| p.version == id) {
            return;
        }
        let part = h.part.clone();
        h.preview = Some(Preview {
            version: id.clone(),
            shown: Err(String::new()),
            styles: Vec::new(),
        });
        cx.spawn_in(w, async move |this, cx| {
            let bytes = cx
                .background_executor()
                .spawn({
                    let id = id.clone();
                    async move { read(&path, &id) }
                })
                .await;
            let _ = this.update_in(cx, |a, w, cx| {
                let shown = bytes
                    .and_then(|b| SlidesView::open(&b).map_err(|e| e.to_string()))
                    .and_then(|view| {
                        let i = view
                            .slide_index(&part)
                            .ok_or_else(|| "This version couldn\u{2019}t be read.".to_owned())?;
                        Ok((Box::new(view), i))
                    })
                    .map_err(|_| "This version couldn\u{2019}t be read.".to_owned());
                if let Some(n) = a.tabs.get_mut(index).and_then(File::native)
                    && let Some(h) = &mut n.slides.history
                    && let Some(p) = h.preview.as_mut().filter(|p| p.version == id)
                {
                    p.shown = shown;
                }
                a.redraw(w, cx)
            });
        })
        .detach()
    }

    pub fn pick_slide_change(&mut self, k: usize, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, ui, _)) = self.slide_tab()
            && let Some(h) = &mut ui.history
        {
            h.index = k.min(h.changes.as_ref().map_or(0, |c| c.len().saturating_sub(1)));
            h.message = None;
        }
        self.load_slide_preview(w, cx);
        self.redraw(w, cx)
    }

    pub fn restore_slide_change(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let Some((_, ui, Some(path))) = self.slide_tab() else {
            return;
        };
        let Some(h) = &mut ui.history else { return };
        let Some(change) = h.changes.as_ref().and_then(|c| c.get(h.index)) else {
            return;
        };
        if change.state.is_none() || h.busy {
            return;
        }
        h.busy = true;
        h.message = None;
        let (id, part) = (change.version.id.clone(), h.part.clone());
        cx.spawn_in(w, async move |this, cx| {
            let bytes = cx
                .background_executor()
                .spawn(async move { read(&path, &id) })
                .await;
            let _ = this.update_in(cx, |a, w, cx| {
                let Some(n) = a.tabs.get_mut(index).and_then(File::native) else {
                    return;
                };
                let Model::Slides(v) = &mut n.model else {
                    return;
                };
                let Some(h) = &mut n.slides.history else {
                    return;
                };
                h.busy = false;
                h.message = match bytes.map(|b| v.restore_slide(&b, &part)) {
                    Ok(Ok(_)) => None,
                    Ok(Err(RestoreError::NotInDocument)) => {
                        Some("This slide isn\u{2019}t in the document any more.".into())
                    }
                    Ok(Err(RestoreError::HasParts)) => Some(
                        "It had a chart, diagram or video that changed since. Open the whole version from Version History instead."
                            .into(),
                    ),
                    Ok(Err(RestoreError::NotInVersion)) => {
                        Some("That version hasn\u{2019}t got this slide.".into())
                    }
                    Err(e) => Some(e),
                };
                if h.message.is_none() {
                    a.focus.focus(w, cx);
                }
                a.text_input_changed(w, cx)
            });
        })
        .detach()
    }

    /// The slide's hash now, worked out again only when the slide changed.
    fn live_slide_state(&mut self) -> Option<u64> {
        let (v, ui, _) = self.slide_tab()?;
        let h = ui.history.as_mut()?;
        let index = v.slide_index(&h.part)?;
        let revision = v.revisions().get(index).copied().unwrap_or(0);
        if let Some((r, state)) = h.live
            && r == revision
        {
            return state;
        }
        let state = v.slide_hash(&h.part);
        h.live = Some((revision, state));
        state
    }

    /// The history panel in place of the inspector, while it is open.
    pub fn slide_history_panel(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        use crate::slides::SlideCmd;
        // A save makes a version: read again once it is written.
        let saved = self.slide_tab().and_then(|(v, ui, _)| {
            let dirty = v.is_dirty();
            let h = ui.history.as_mut()?;
            let saved = h.was_dirty && !dirty;
            h.was_dirty = dirty;
            Some(saved)
        })?;
        if saved {
            self.read_slide_versions(w, cx)
        }
        let now = self.live_slide_state();
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return None;
        };
        let h = n.slides.history.as_ref()?;
        let muted = rgb(0x8b8b93);
        let button = |id: &'static str, label: &'static str, cmd: SlideCmd, on: bool| {
            div()
                .id(id)
                .h(px(30.))
                .px(px(12.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .text_size(px(13.))
                .when_else(
                    on,
                    |d| {
                        d.bg(tc().accent)
                            .text_color(tc().accent_fg)
                            .cursor_pointer()
                            .on_click(
                                cx.listener(move |a, _, w, cx| a.slide_cmd(cmd.clone(), w, cx)),
                            )
                    },
                    |d| d.bg(tc().field).text_color(muted),
                )
                .child(label)
        };
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(10.))
            .rounded(px(11.))
            .bg(tc().block)
            .child(
                div()
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .text_color(muted)
                    .child(format!("Slide {} history", h.number))
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("Close history")
                            .cursor_pointer()
                            .px(px(6.))
                            .rounded(px(6.))
                            .hover(|s| s.bg(tc().hover))
                            .child(crate::icons::icon("X").size(px(14.)))
                            .on_click(cx.listener(|a, _, w, cx| {
                                a.slide_cmd(SlideCmd::HistoryClose, w, cx)
                            })),
                    ),
            );
        let changes = h.changes.as_deref();
        match changes {
            None => card = card.child(div().text_color(muted).child("Reading versions\u{2026}")),
            Some([]) => {
                card = card.child(div().text_color(muted).text_size(px(13.)).child(
                    if h.read.is_some() {
                        "Reading versions\u{2026}"
                    } else {
                        "No saved version has this slide yet."
                    },
                ))
            }
            Some(list) => {
                let change = &list[h.index.min(list.len() - 1)];
                let view = cx.entity();
                let preview = match (&change.state, h.preview.as_ref().map(|p| &p.shown)) {
                    (None, _) => div().text_color(muted).child("Not in this version."),
                    (_, Some(Ok(_))) => div().h(px(140.)).w_full().child(
                        canvas(
                            |_, _, _| (),
                            move |b, _, w, cx| {
                                view.update(cx, |a, cx| a.paint_history_preview(b, w, cx))
                            },
                        )
                        .size_full(),
                    ),
                    (_, Some(Err(e))) if !e.is_empty() => div().text_color(muted).child(e.clone()),
                    _ => div().h(px(140.)).text_color(muted).child("Reading\u{2026}"),
                };
                card = card
                    .child(preview)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(px(6.))
                            .text_size(px(13.))
                            .child(when(change.version.time, now_ms()))
                            .child(div().text_color(muted).child(change.who())),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(muted)
                            .child("Changes to this slide, newest first"),
                    );
                let mut rows = div().flex().flex_col().gap(px(2.));
                for (k, c) in list.iter().enumerate() {
                    let on = k == h.index;
                    rows = rows.child(
                        div()
                            .id(("slide-change", k))
                            .h(px(28.))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_size(px(13.))
                            .when(on, |d| d.bg(tc().accent_soft).text_color(tc().accent_ink))
                            .hover(|s| s.bg(tc().hover))
                            .child(when(c.version.time, now_ms()))
                            .child(div().flex_1())
                            .child(div().text_color(muted).child(if c.state.is_none() {
                                "Removed"
                            } else {
                                c.who_short()
                            }))
                            .on_click(cx.listener(move |a, _, w, cx| {
                                a.slide_cmd(SlideCmd::HistoryPick(k), w, cx)
                            })),
                    );
                }
                let is_now = change.state.is_some() && change.state == now;
                card = card.child(rows).child(
                    div()
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.))
                                .text_color(muted)
                                .when_some(h.read, |d, (done, of)| {
                                    d.child(format!("Reading {done} of {of}"))
                                }),
                        )
                        .child(button(
                            "Restore slide",
                            "Restore",
                            SlideCmd::HistoryRestore,
                            !h.busy && change.state.is_some() && !is_now,
                        )),
                );
            }
        }
        if let Some(m) = &h.message {
            card = card.child(
                div()
                    .text_size(px(13.))
                    .text_color(tc().danger)
                    .child(m.clone()),
            );
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(8.))
                .w(px(272.))
                .h_full()
                .id("inspector")
                .overflow_y_scroll()
                .child(card),
        )
    }

    fn paint_history_preview(&mut self, b: Bounds<Pixels>, w: &mut Window, cx: &mut App) {
        let mut host = Host(w.text_system().clone());
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let Some(Preview {
            shown: Ok((view, i)),
            styles,
            ..
        }) = n.slides.history.as_mut().and_then(|h| h.preview.as_mut())
        else {
            return;
        };
        let scene = view.paint(&mut host, *i);
        styles.extend(view.new_styles());
        let scale = (f32::from(b.size.width) as f64 / scene.width)
            .min(f32::from(b.size.height) as f64 / scene.height);
        let origin = b.center()
            - point(
                px((scene.width * scale / 2.) as f32),
                px((scene.height * scale / 2.) as f32),
            );
        let mut p = crate::paint::Painter {
            window: w,
            cx,
            origin,
            scale,
        };
        p.rect(0., 0., scene.width, scene.height, rgb(0xffffff));
        p.items(&scene.items, styles, &view.doc);
        p.outline_color(0., 0., scene.width, scene.height, rgb(0xd5d5da));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(id: &str, time: u64, source: &str) -> Version {
        Version {
            id: id.into(),
            hash: String::new(),
            time,
            size: 0,
            label: None,
            source: source.into(),
        }
    }

    #[::core::prelude::v1::test]
    fn changes_fold_to_the_versions_where_the_slide_changed() {
        let vs = [
            version("5", 5, "save"),
            version("4", 4, "save"),
            version("3", 3, "save"),
            version("2", 2, "outside"),
            version("1", 1, "original"),
        ];
        // Newest first: the slide changed in 4 and 2, and 5 is the same as 4.
        let states = [Some(3), Some(3), Some(2), Some(2), Some(1)];
        let ids: Vec<_> = fold(&vs, &states)
            .into_iter()
            .map(|c| c.version.id)
            .collect();
        assert_eq!(ids, ["4", "2", "1"]);
        assert_eq!(fold(&vs, &states)[2].who(), "Before Writan first saved it");
        // A slide part that was missing in an older version stops the history there.
        let gap = [Some(3), Some(2), None, Some(9), Some(9)];
        let ids: Vec<_> = fold(&vs, &gap)
            .into_iter()
            .map(|c| (c.version.id, c.state))
            .collect();
        assert_eq!(ids, [("5".into(), Some(3)), ("4".into(), Some(2))]);
        // Not in any version: no changes.
        assert!(fold(&vs, &[None; 5]).is_empty());
    }

    #[::core::prelude::v1::test]
    fn the_cache_keeps_its_limit() {
        let mut s = States::default();
        for i in 0..MAX_STATES + 10 {
            s.put((i.to_string(), "p".into()), Some(i as u64));
        }
        assert_eq!(s.len(), MAX_STATES);
        assert_eq!(s.get(&("0".into(), "p".into())), None);
        assert_eq!(
            s.get(&((MAX_STATES + 9).to_string(), "p".into())),
            Some(Some(MAX_STATES as u64 + 9))
        );
    }

    #[::core::prelude::v1::test]
    fn days_read_as_main_says_them() {
        let now = 1_766_000_000_000;
        assert!(when(now, now).starts_with("Today at "));
        assert!(when(now - 86_400_000, now).starts_with("Yesterday at "));
        assert!(when(now - 40 * 86_400_000, now).contains(" at "));
    }

    #[::core::prelude::v1::test]
    fn a_restored_slide_comes_back_as_one_undo_step() -> anyhow::Result<()> {
        use office_engine::measure::FixedMeasurer;
        let mut v = SlidesView::blank();
        let host = &mut FixedMeasurer::default();
        let id = v.insert_text_box();
        assert!(v.begin_edit(host, id, None));
        v.insert_text("Before");
        v.end_edit();
        let saved = v.save()?;
        let mut v = SlidesView::open(&saved)?;
        let part = v.slide_id(0).unwrap();
        let old = office_slides::view::history::slide_state(&saved, &part)?;
        assert_eq!(old, v.slide_hash(&part));
        let id = v.slides()[0].frames.last().unwrap().id;
        v.select_frames(vec![id]);
        crate::slides::tests::exec(&mut v, crate::slides::SlideCmd::Delete)?;
        assert_ne!(old, v.slide_hash(&part));
        assert!(v.restore_slide(&saved, &part).is_ok());
        assert_eq!(old, v.slide_hash(&part));
        assert!(v.undo());
        assert_ne!(old, v.slide_hash(&part));
        Ok(())
    }
}
