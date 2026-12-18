//! One range of cells' history, in place of the workbook's inspector, as main's PartHistory.tsx:
//! the cells as they were at each saved version where they changed, newest first, the ones that
//! differ from now marked, and Restore, which puts back just those cells as one undoable change.
use super::*;
use office_core::model::{CellRef, Range};
use office_sheets::view::history::RestoreError;
use writan_history::Version;

/// Cells shown at most; the rest are counted.
const MAX_ROWS: u32 = 30;
const MAX_COLS: u32 = 8;

/// A version, the range's hash in it (None where it hasn't got the sheet) and its cells.
type State = (Version, Option<u64>, Option<Vec<Vec<String>>>);

pub struct RangeHistory {
    /// The workbook's tab, by the address of its model.
    key: usize,
    path: PathBuf,
    name: String,
    sheet: String,
    range: Range,
    /// The changes, newest first: the version where the cells became each state (None where
    /// the version hasn't got the sheet), as far as read.
    changes: Option<Vec<State>>,
    read: Option<(usize, usize)>,
    index: usize,
    message: Option<String>,
    busy: bool,
    generation: u64,
    was_dirty: bool,
}

fn tab_key(f: &File) -> usize {
    match f {
        File::Word(t) => &**t as *const Tab as usize,
        File::Other(n) => &**n as *const crate::file::Native as usize,
    }
}

fn a1(r: u32, c: u32) -> String {
    let mut s = String::new();
    let mut n = c + 1;
    while n > 0 {
        s.insert(0, (b'A' + ((n - 1) % 26) as u8) as char);
        n = (n - 1) / 26;
    }
    format!("{s}{}", r + 1)
}
fn range_name(r: Range) -> String {
    let (a, b) = (a1(r.start.row, r.start.col), a1(r.end.row, r.end.col));
    if a == b { a } else { format!("{a}:{b}") }
}
/// Who made a change, in short, for the list of changes.
fn who_short(v: &Version) -> &'static str {
    match v.source.as_str() {
        "original" => "Before Writan",
        "outside" => "Another app",
        _ => "You",
    }
}
fn who(v: &Version) -> &'static str {
    match v.source.as_str() {
        "original" => "Before Writan first saved it",
        "outside" => "Changed in another app",
        _ => "You",
    }
}

impl Workspace {
    /// Opens the history of the selected cells, as main's showPartHistory does.
    pub fn open_range_history(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let Some(path) = tab.path().cloned() else {
            let ask = crate::prompt::Ask::notice(
                "No versions yet",
                Some("Save this document first. Writan keeps a version each time you save a file."),
            );
            self.ask(ask, w, cx, |_, _, _, _| {});
            return;
        };
        if !self.prefs.history {
            let ask = crate::prompt::Ask::info(
                "Version history is off, so Writan isn’t keeping copies when you save. Turn it on?",
            )
            .cancel("Cancel")
            .primary("Turn On");
            self.ask(ask, w, cx, |app, answer, w, cx| {
                if answer == 1 {
                    app.prefs.history = true;
                    app.save_preferences();
                    app.open_range_history(w, cx)
                }
            });
            return;
        }
        let key = tab_key(tab);
        let name = tab.name().to_owned();
        let Some(s) = self.sheet_ref() else { return };
        let sel = s.selection();
        let range = sel.range();
        let sheet = s.sheets()[sel.sheet].name.clone();
        let was_dirty = s.is_dirty();
        let generation = self
            .panels
            .range_history
            .as_ref()
            .map_or(0, |h| h.generation)
            + 1;
        self.panels.range_history = Some(RangeHistory {
            key,
            path,
            name,
            sheet,
            range,
            changes: None,
            read: None,
            index: 0,
            message: None,
            busy: false,
            generation,
            was_dirty,
        });
        self.read_range_versions(cx);
        cx.notify()
    }
    pub fn close_range_history(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.panels.range_history = None;
        self.focus_editor(w, cx);
        cx.notify()
    }

    /// Reads each version's state of the range, newest first, showing what is known as it goes.
    fn read_range_versions(&mut self, cx: &mut Context<Self>) {
        let Some(h) = self.panels.range_history.as_mut() else {
            return;
        };
        h.generation += 1;
        let generation = h.generation;
        let (path, name, sheet, range) = (h.path.clone(), h.name.clone(), h.sheet.clone(), h.range);
        let shown = Range {
            start: range.start,
            end: CellRef::new(
                range.end.row.min(range.start.row + MAX_ROWS - 1),
                range.end.col.min(range.start.col + MAX_COLS - 1),
            ),
        };
        let Some(root) = crate::storage::history_dir() else {
            return;
        };
        let key = path.to_string_lossy().into_owned();
        let versions = writan_history::list(&root, key.clone()).unwrap_or_default();
        let current = move |app: &Workspace| {
            app.panels
                .range_history
                .as_ref()
                .is_some_and(|h| h.generation == generation)
        };
        cx.spawn(async move |this, cx| {
            // Each version's state, oldest last, as the list reads them.
            let mut states: Vec<State> = vec![];
            for (i, v) in versions.iter().enumerate() {
                let (root, key, id, name, sheet) = (
                    root.clone(),
                    key.clone(),
                    v.id.clone(),
                    name.clone(),
                    sheet.clone(),
                );
                let read = cx
                    .background_executor()
                    .spawn(async move {
                        let bytes = writan_history::read(&root, key, id).ok()?;
                        let state =
                            office_sheets::view::history::range_state(&bytes, &name, &sheet, range)
                                .ok()?;
                        let text =
                            office_sheets::view::history::range_text(&bytes, &name, &sheet, shown)
                                .ok()
                                .flatten();
                        Some((state, text))
                    })
                    .await;
                let (state, text) = read.unwrap_or((None, None));
                states.push((v.clone(), state, text));
                let last = i + 1 == versions.len();
                if i % 4 == 3 || last {
                    // A change is a version whose state differs from the one before it (older).
                    let mut changes = vec![];
                    for k in 0..states.len() {
                        let older = states.get(k + 1).map(|s| s.1);
                        if older != Some(states[k].1)
                            || k + 1 == states.len() && states[k].1.is_some()
                        {
                            changes.push(states[k].clone());
                        }
                    }
                    let ok = this.update(cx, |app, cx| {
                        if !current(app) {
                            return false;
                        }
                        let h = app.panels.range_history.as_mut().unwrap();
                        h.index = h.index.min(changes.len().saturating_sub(1));
                        h.changes = Some(changes);
                        h.read = (!last).then_some((i + 1, versions.len()));
                        cx.notify();
                        true
                    });
                    if !matches!(ok, Ok(true)) {
                        return;
                    }
                }
            }
            if versions.is_empty() {
                let _ = this.update(cx, |app, cx| {
                    if current(app) {
                        let h = app.panels.range_history.as_mut().unwrap();
                        h.changes = Some(vec![]);
                        h.read = None;
                    }
                    cx.notify()
                });
            }
        })
        .detach();
    }

    fn restore_range_change(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(h) = self.panels.range_history.as_mut() else {
            return;
        };
        let Some((version, Some(_), _)) = h.changes.as_ref().and_then(|c| c.get(h.index)).cloned()
        else {
            return;
        };
        if h.busy {
            return;
        }
        h.busy = true;
        h.message = None;
        let (path, name, sheet, range) = (h.path.clone(), h.name.clone(), h.sheet.clone(), h.range);
        let bytes = crate::storage::history_dir()
            .ok_or_else(|| "No profile directory".to_string())
            .and_then(|root| {
                writan_history::read(
                    &root,
                    path.to_string_lossy().into_owned(),
                    version.id.clone(),
                )
            });
        let result = match (bytes, self.sheet_mut()) {
            (Ok(b), Some(s)) => s
                .restore_range(&b, &name, &sheet, range)
                .map(|_| ())
                .map_err(|e| match e {
                    RestoreError::NotInDocument => {
                        "This range isn’t in the document any more.".to_string()
                    }
                    RestoreError::NotInVersion => "That version hasn’t got this range.".to_string(),
                }),
            (Err(e), _) => Err(e),
            (_, None) => Err("The workbook isn’t open any more.".into()),
        };
        let h = self.panels.range_history.as_mut().unwrap();
        h.busy = false;
        match result {
            Ok(()) => self.focus_editor(w, cx),
            Err(e) => h.message = Some(e),
        }
        self.sheet_after_change(w, cx);
        self.redraw(w, cx)
    }

    /// The range's history in place of the workbook's inspector, while it's open for the tab
    /// in front.
    pub fn range_history_panel(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let key = tab_key(self.tabs.get(self.active)?);
        let dirty = self.sheet_ref().map(|s| s.is_dirty())?;
        let h = self.panels.range_history.as_mut()?;
        if h.key != key {
            return None;
        }
        // A save makes a version: read again once it is written.
        let saved = h.was_dirty && !dirty;
        h.was_dirty = dirty;
        if saved {
            self.read_range_versions(cx);
        }
        let h = self.panels.range_history.as_ref()?;
        let shown = Range {
            start: h.range.start,
            end: CellRef::new(
                h.range.end.row.min(h.range.start.row + MAX_ROWS - 1),
                h.range.end.col.min(h.range.start.col + MAX_COLS - 1),
            ),
        };
        // The cells now, to mark the ones that differ and to tell when restoring would change nothing.
        let s = self.sheet_ref()?;
        let sheet_index = s.sheets().iter().position(|x| x.name == h.sheet);
        let now: Option<Vec<Vec<String>>> = sheet_index.map(|i| {
            (shown.start.row..=shown.end.row)
                .map(|r| {
                    (shown.start.col..=shown.end.col)
                        .map(|c| s.cell_info(i, CellRef::new(r, c)).display)
                        .collect()
                })
                .collect()
        });
        let now_state = s.range_hash(&h.sheet, h.range);
        let muted = tc().fg_faint;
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
                    .child(format!("{} history", range_name(h.range)))
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("Close range history")
                            .role(Role::Button)
                            .aria_label("Close range history")
                            .cursor_pointer()
                            .px(px(6.))
                            .rounded(px(6.))
                            .hover(|s| s.bg(tc().hover))
                            .child(crate::icons::icon("X").size(px(14.)))
                            .on_click(cx.listener(|a, _, w, cx| a.close_range_history(w, cx))),
                    ),
            );
        match h.changes.as_deref() {
            None => card = card.child(div().text_color(muted).child("Reading versions…")),
            Some([]) => {
                card = card.child(div().text_color(muted).text_size(px(13.)).child(
                    if h.read.is_some() {
                        "Reading versions…"
                    } else {
                        "No saved version has this range yet."
                    },
                ));
                card = card.child(
                    div()
                        .id("Check again")
                        .role(Role::Button)
                        .aria_label("Check again")
                        .h(px(28.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .rounded(px(7.))
                        .bg(tc().field)
                        .cursor_pointer()
                        .child("Check again")
                        .on_click(cx.listener(|a, _, _, cx| a.read_range_versions(cx))),
                );
            }
            Some(list) => {
                let (version, state, text) = &list[h.index.min(list.len() - 1)];
                let preview = match (state, text) {
                    (None, _) => div().text_color(muted).child("Not in this version."),
                    (_, None) => div()
                        .text_color(muted)
                        .child("This version couldn’t be read."),
                    (_, Some(rows)) => {
                        let mut table = div()
                            .flex()
                            .flex_col()
                            .text_size(px(12.))
                            .border_1()
                            .border_color(tc().line);
                        let cell = |d: Div| {
                            d.w(px(64.))
                                .h(px(22.))
                                .px(px(4.))
                                .flex()
                                .items_center()
                                .border_r_1()
                                .border_color(tc().line_soft)
                                .overflow_hidden()
                        };
                        let mut head = div().flex().bg(tc().field).child(cell(div()).w(px(32.)));
                        for c in 0..rows.first().map_or(0, Vec::len) {
                            head = head.child(
                                cell(div()).justify_center().text_color(muted).child(
                                    a1(0, shown.start.col + c as u32)
                                        .trim_end_matches('1')
                                        .to_owned(),
                                ),
                            );
                        }
                        table = table.child(head);
                        for (r, row) in rows.iter().enumerate() {
                            let mut line = div()
                                .flex()
                                .border_t_1()
                                .border_color(tc().line_soft)
                                .child(
                                    cell(div())
                                        .w(px(32.))
                                        .justify_center()
                                        .bg(tc().field)
                                        .text_color(muted)
                                        .child((shown.start.row + r as u32 + 1).to_string()),
                                );
                            for (c, value) in row.iter().enumerate() {
                                let was_now = now
                                    .as_ref()
                                    .and_then(|n| n.get(r)?.get(c))
                                    .cloned()
                                    .unwrap_or_default();
                                let differs = was_now != *value;
                                let tip = format!(
                                    "Now: {}",
                                    if was_now.is_empty() {
                                        "empty".into()
                                    } else {
                                        was_now
                                    }
                                );
                                line = line.child(
                                    cell(div())
                                        .id(("range-cell", r * 64 + c))
                                        .when(differs, |d| {
                                            d.bg(tc().accent_soft).tooltip(move |w, cx| {
                                                gpui_component::tooltip::Tooltip::new(tip.clone())
                                                    .build(w, cx)
                                            })
                                        })
                                        .child(div().truncate().child(value.clone())),
                                );
                            }
                            table = table.child(line);
                        }
                        let more: Vec<String> = [
                            (h.range.end.row > shown.end.row)
                                .then(|| format!("{} more rows", h.range.end.row - shown.end.row)),
                            (h.range.end.col > shown.end.col).then(|| {
                                format!("{} more columns", h.range.end.col - shown.end.col)
                            }),
                        ]
                        .into_iter()
                        .flatten()
                        .collect();
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(div().id("range-cells").overflow_x_scroll().child(table))
                            .when(!more.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(muted)
                                        .child(format!("And {}", more.join(", "))),
                                )
                            })
                    }
                };
                card = card
                    .child(preview)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(px(6.))
                            .text_size(px(13.))
                            .child(crate::sheet::saved_when(
                                version.time,
                                crate::sheet::local_now(),
                            ))
                            .child(div().text_color(muted).child(who(version))),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(muted)
                            .child("Changes to this range, newest first"),
                    );
                let mut rows = div().flex().flex_col().gap(px(2.));
                for (k, (v, state, _)) in list.iter().enumerate() {
                    let on = k == h.index;
                    rows = rows.child(
                        div()
                            .id(("range-change", k))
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
                            .child(crate::sheet::saved_when(v.time, crate::sheet::local_now()))
                            .child(div().flex_1())
                            .child(div().text_color(muted).child(if state.is_none() {
                                "Removed"
                            } else {
                                who_short(v)
                            }))
                            .on_click(cx.listener(move |a, _, _, cx| {
                                if let Some(h) = a.panels.range_history.as_mut() {
                                    h.index = k;
                                    h.message = None;
                                }
                                cx.notify()
                            })),
                    );
                }
                let is_now = state.is_some() && *state == now_state;
                let can = !h.busy && state.is_some() && !is_now;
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
                        .child(
                            div()
                                .id("Restore range")
                                .role(Role::Button)
                                .aria_label("Restore range")
                                .h(px(30.))
                                .px(px(12.))
                                .flex()
                                .items_center()
                                .rounded(px(7.))
                                .text_size(px(13.))
                                .map(|d| {
                                    if can {
                                        d.bg(tc().accent)
                                            .text_color(tc().accent_fg)
                                            .cursor_pointer()
                                    } else {
                                        d.bg(tc().field).text_color(muted)
                                    }
                                })
                                .when(is_now, |d| {
                                    d.tooltip(|w, cx| {
                                        gpui_component::tooltip::Tooltip::new(
                                            "This is how the range is now",
                                        )
                                        .build(w, cx)
                                    })
                                })
                                .when(can, |d| {
                                    d.on_click(
                                        cx.listener(|a, _, w, cx| a.restore_range_change(w, cx)),
                                    )
                                })
                                .child("Restore"),
                        ),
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
}

#[cfg(test)]
mod tests {
    #[test]
    fn ranges_are_named_as_main_names_them() {
        use office_core::model::{CellRef, Range};
        assert_eq!(
            super::range_name(Range {
                start: CellRef::new(2, 1),
                end: CellRef::new(8, 3)
            }),
            "B3:D9"
        );
        assert_eq!(
            super::range_name(Range {
                start: CellRef::new(0, 27),
                end: CellRef::new(0, 27)
            }),
            "AB1"
        );
    }
}
