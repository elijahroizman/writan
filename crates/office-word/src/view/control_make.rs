//! Filling, making and changing content controls, for the inspector, the page and agents. In Word's second file
//! (`on_demand`).

use office_core::formats::docx::{controls as marks, val};
use office_core::model::{Block, Image, Inline, Origin, Paragraph, Run, RunProps};
use office_core::units::Emu;
use office_core::xml::{ns, Element, Node};
use office_engine::edit;
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use serde::{Deserialize, Serialize};

use super::control_edit::{blank, no_delete, no_edit, prompts, set_own_prompt, set_prompts, Found, Site, SDT_PR};
use super::controls::{ControlKind, PROMPT_STYLE};
use super::WordView;
use crate::glossary;

/// What to do with a control: the one with this `key`, or the one the caret is in.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ControlDraft {
    /// `check`, `choose`, `date`, `text`, `clear`, `insert`, `change` or `remove`.
    pub r#do: String,
    pub key: Option<String>,
    /// For a new one.
    pub kind: Option<ControlKind>,
    /// Whether to check the box.
    pub on: bool,
    /// What it says then: the text typed or picked, or the date as its format has it.
    pub text: String,
    /// The day, as `2026-12-28`.
    pub date: String,
    /// What to change of it.
    pub set: ControlSettings,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ControlSettings {
    pub title: Option<String>,
    pub placeholder: Option<String>,
    pub choices: Option<Vec<String>>,
    /// As Word writes one: `d MMMM yyyy`.
    pub format: Option<String>,
    pub no_delete: Option<bool>,
    pub no_edit: Option<bool>,
}

/// A control, as the inspector and agents have it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlInfo {
    pub key: String,
    pub kind: ControlKind,
    pub title: String,
    pub placeholder: String,
    /// It has nothing in it yet but its placeholder.
    pub empty: bool,
    pub text: String,
    pub checked: bool,
    pub choices: Vec<String>,
    pub date: String,
    pub format: String,
    /// The language its date is in.
    pub lang: String,
    pub no_delete: bool,
    pub no_edit: bool,
    /// The paragraph it starts in.
    pub path: Vec<u32>,
}

fn w(local: &str, value: &str) -> Element {
    Element::new(ns::W, local).with_attr(ns::W, "val", value)
}

/// The part of a control's settings for its kind.
fn own<'a>(control: &'a Element, names: &[&str]) -> Option<&'a Element> {
    control.child(ns::W, "sdtPr")?.elements().find(|e| names.contains(&&*e.local))
}

fn own_mut<'a>(control: &'a mut Element, names: &[&str]) -> Option<&'a mut Element> {
    control.child_mut(ns::W, "sdtPr")?.elements_mut().find(|e| names.contains(&&*e.local))
}

const LISTS: &[&str] = &["dropDownList", "comboBox"];

fn choice(item: &Element) -> &str {
    item.attr_ns(ns::W, "displayText").or(item.attr_ns(ns::W, "value")).unwrap_or("")
}

fn choices(control: &Element) -> Vec<String> {
    own(control, LISTS).into_iter().flat_map(|l| l.children_named(ns::W, "listItem")).map(|i| choice(i).to_string()).collect()
}

fn is_checked(control: &Element) -> bool {
    let checked = own(control, &["checkbox"]).and_then(|c| c.child(ns::W14, "checked"));
    checked.is_some_and(|c| !matches!(c.attr_ns(ns::W14, "val"), Some("0" | "false" | "off")))
}

fn set_checked(control: &mut Element, on: bool) {
    let Some(checkbox) = own_mut(control, &["checkbox"]) else { return };
    checkbox.remove_children(ns::W14, "checked");
    let checked = Element::new(ns::W14, "checked").with_attr(ns::W14, "val", if on { "1" } else { "0" });
    checkbox.children.insert(0, Node::Element(checked));
}

/// Says a control has nothing in it but its placeholder.
fn empty_out(control: &mut Element) {
    if let Some(d) = own_mut(control, &["date"]) {
        d.remove_attr(ns::W, "fullDate");
    }
    set_prompts(control, true);
}

/// The character of a check box, and its font.
fn box_of(control: &Element, on: bool) -> (String, String) {
    let state = own(control, &["checkbox"]).and_then(|c| c.child(ns::W14, if on { "checkedState" } else { "uncheckedState" }));
    let code = state.and_then(|s| u32::from_str_radix(s.attr_ns(ns::W14, "val")?, 16).ok()).and_then(char::from_u32);
    let font = state.and_then(|s| s.attr_ns(ns::W14, "font")).unwrap_or(BOX_FONT);
    (code.unwrap_or(if on { '\u{2612}' } else { '\u{2610}' }).to_string(), font.to_string())
}

/// What Word draws its own check boxes with.
const BOX_FONT: &str = "MS Gothic";

impl WordView {
    /// Every control in the story being edited, in order.
    pub(super) fn all_controls(&self) -> Vec<Found> {
        fn walk(blocks: &[Block], at: &mut Vec<u32>, out: &mut Vec<Found>) {
            let add = |control: &Element, site: Site, out: &mut Vec<Found>| {
                let key = marks::key(control).unwrap_or("").to_string();
                if control.local == "sdt" && !out.iter().any(|f| f.key == key) {
                    out.push(Found { key, control: control.clone(), site });
                }
            };
            for (i, b) in blocks.iter().enumerate() {
                at.push(i as u32);
                marks::held(b).for_each(|c| add(c, Site::Blocks(Path(at.clone())), out));
                match b {
                    Block::Paragraph(p) => {
                        for (c, from, to) in super::control_edit::lines(p) {
                            add(c, Site::Line(Path(at.clone()), from, to), out);
                        }
                    }
                    Block::Table(t) => {
                        for (r, row) in t.rows.iter().enumerate() {
                            for (c, cell) in row.cells.iter().enumerate() {
                                at.extend([r as u32, c as u32]);
                                marks::around(cell).for_each(|c| add(c, Site::Cell(Path([&at[..], &[0]].concat())), out));
                                walk(&cell.blocks, at, out);
                                at.truncate(at.len() - 2);
                            }
                        }
                    }
                    Block::Raw { .. } => {}
                }
                at.pop();
            }
        }
        let mut out = Vec::new();
        walk(self.blocks(self.story), &mut Vec::new(), &mut out);
        out
    }

    fn control_with(&self, key: Option<&str>) -> Option<Found> {
        match key {
            Some(key) => self.control_here().filter(|f| f.key == key).or_else(|| self.all_controls().into_iter().find(|f| f.key == key)),
            None => self.control_here(),
        }
    }

    fn control_said(&self, f: &Found) -> ControlInfo {
        let range = self.control_range(f);
        let blocks = self.blocks(self.story);
        let mut text = String::new();
        for path in pos::paras_between(blocks, &range.anchor.path, &range.focus.path) {
            let Some(p) = pos::para(blocks, &path) else { continue };
            let from = if path == range.anchor.path { range.anchor.offset } else { 0 };
            let to = if path == range.focus.path { range.focus.offset } else { text::len(p) };
            if path != range.anchor.path {
                text.push('\n');
            }
            for i in text::slice(p, from, to) {
                if let Inline::Text(r) = i {
                    if r.tracked.deleted.is_none() {
                        text.push_str(&r.text);
                    }
                }
            }
        }
        let setting = |name: &str| f.control.path(ns::W, &["sdtPr", name]).and_then(val).unwrap_or("").to_string();
        let kind = ControlKind::of(&f.control);
        let date = own(&f.control, &["date"]);
        let of_date = |name: &str| date.and_then(|d| d.child(ns::W, name)).and_then(val).unwrap_or("").to_string();
        let empty = prompts(&f.control);
        ControlInfo {
            key: f.key.clone(),
            kind,
            title: setting("alias"),
            placeholder: self.prompt_of(&f.control),
            empty,
            text: if empty { String::new() } else { text },
            checked: is_checked(&f.control),
            choices: choices(&f.control),
            date: date.and_then(|d| d.attr_ns(ns::W, "fullDate")).and_then(|d| d.get(..10)).filter(|_| !empty).unwrap_or("").into(),
            format: of_date("dateFormat"),
            lang: of_date("lid"),
            no_delete: no_delete(&f.control),
            no_edit: no_edit(&f.control),
            path: range.anchor.path.0,
        }
    }

    pub(super) fn control_info(&self) -> Option<ControlInfo> {
        Some(self.control_said(&self.control_here()?))
    }

    pub(super) fn controls_said(&self) -> Vec<ControlInfo> {
        self.all_controls().iter().map(|f| self.control_said(f)).collect()
    }

    /// Does what `draft` says. Answers whether something could be done.
    pub(super) fn change_control(&mut self, draft: &ControlDraft) -> bool {
        self.history.seal();
        if draft.r#do == "insert" {
            return self.insert_control(draft);
        }
        let Some(f) = self.control_with(draft.key.as_deref()) else { return false };
        match &*draft.r#do {
            "remove" | "change" if self.refused_here() => return false,
            "remove" => return self.remove_control(&f),
            "change" => return self.set_control(&f, &draft.set),
            _ => {}
        }
        // Filling it in, which a lock can keep it from.
        if self.shut(&f) {
            self.refused += 1;
            return false;
        }
        let kind = ControlKind::of(&f.control);
        let mut to = f.control.clone();
        let content = match &*draft.r#do {
            "clear" if kind == ControlKind::CheckBox => {
                return self.change_control(&ControlDraft { r#do: "check".into(), on: false, ..draft.clone() })
            }
            "clear" if !matches!(kind, ControlKind::Picture | ControlKind::Other) => {
                empty_out(&mut to);
                self.know_prompts();
                self.prompt_run(&to)
            }
            "check" if kind == ControlKind::CheckBox => {
                let (glyph, font) = box_of(&f.control, draft.on);
                set_checked(&mut to, draft.on);
                let props = RunProps { font_east_asian: Some(font.clone()), font: Some(font), ..self.control_props(&f) };
                Inline::Text(Run { text: glyph, props, ..Default::default() })
            }
            "choose" | "date" | "text" => {
                let fits = match &*draft.r#do {
                    "choose" => choices(&f.control).contains(&draft.text),
                    "date" => kind == ControlKind::Date && draft.date.len() == 10,
                    _ => matches!(kind, ControlKind::Text | ControlKind::ComboBox),
                };
                if !fits || draft.text.is_empty() {
                    return false;
                }
                if let Some(d) = own_mut(&mut to, &["date"]) {
                    d.set_attr(ns::W, "fullDate", format!("{}T00:00:00Z", draft.date));
                }
                set_prompts(&mut to, false);
                Inline::Text(Run { text: draft.text.clone(), props: self.control_props(&f), ..Default::default() })
            }
            _ => return false,
        };
        self.put_in_control(&f, vec![content], to);
        true
    }

    fn put_in_control(&mut self, f: &Found, content: Vec<Inline>, to: Element) {
        self.filling = true;
        let e = self.fill_control(f, content, to);
        self.record(e.splices, e.selection, None);
        self.filling = false;
        self.select_prompt();
    }

    /// Puts the controls right that accepting or rejecting changes left with nothing in them, among the blocks `after`
    /// that were `before`. One in a line whose text's deletion was accepted goes with it. Any other asks for something
    /// again. A box is checked if it looks so.
    pub(super) fn settle_reviewed(&self, before: &[Block], after: &mut [Block], accept: bool) {
        fn empty(blocks: &[Block], out: &mut Vec<String>) {
            let mut add = |c: &Element| out.extend(marks::key(c).map(str::to_string));
            for b in blocks {
                if let Block::Paragraph(p) = b {
                    super::control_edit::lines(p).into_iter().filter(|&(_, from, to)| blank(p, from, to)).for_each(|(c, ..)| add(c));
                    if blank(p, 0, text::len(p)) {
                        marks::held(b).for_each(&mut add);
                    }
                }
            }
            for c in blocks
                .iter()
                .filter_map(|b| if let Block::Table(t) = b { Some(t) } else { None })
                .flat_map(|t| &t.rows)
                .flat_map(|r| &r.cells)
            {
                if matches!(&c.blocks[..], [Block::Paragraph(p)] if blank(p, 0, text::len(p))) {
                    out.extend(marks::around(c).filter_map(marks::key).map(str::to_string));
                }
                empty(&c.blocks, out);
            }
        }
        if !accept {
            // The day in a date that was rejected isn't the one it says now. (Which that is, it doesn't say.) What's
            // deleted counts too, as another day can look the same.
            let says = |blocks: &[Block], deleted: bool| {
                let mut out = Vec::new();
                super::control_edit::said(blocks, &mut Vec::new(), &mut out, deleted);
                out.into_iter().filter_map(|(c, says)| Some((marks::key(c)?.to_string(), says))).collect::<Vec<_>>()
            };
            let [was, now] = [before, after].map(|blocks| [says(blocks, false), says(blocks, true)]);
            super::control_edit::change_all(after, &|c| {
                let one = |all: &Vec<(String, String)>| all.iter().find(|(k, _)| marks::key(c) == Some(k)).map(|(_, says)| says.clone());
                let of = |both: &[Vec<(String, String)>; 2]| [one(&both[0]), one(&both[1])];
                let changed = ControlKind::of(c) == ControlKind::Date && of(&was) != of(&now);
                changed && own_mut(c, &["date"]).and_then(|d| d.remove_attr(ns::W, "fullDate")).is_some()
            });
        }
        let mut was = Vec::new();
        empty(before, &mut was);
        self.settle_empty(&was, after, accept);
    }

    fn settle_empty(&self, was: &[String], after: &mut [Block], accept: bool) {
        let known = |c: &Element| marks::key(c).is_some_and(|k| was.iter().any(|w| w == k));
        for i in 0..after.len() {
            let beside = [i.checked_sub(1), Some(i + 1)].map(|i| i.and_then(|i| after.get(i)));
            // Around this paragraph alone.
            let held = marks::held(&after[i]).last().filter(|c| !known(c));
            let alone = held.filter(|c| !beside.iter().flatten().any(|b| marks::held(b).any(|o| marks::key(o) == marks::key(c)))).cloned();
            match &mut after[i] {
                Block::Paragraph(p) => {
                    // From the last, so that the places of those before still hold.
                    for n in (0..super::control_edit::lines(p).len()).rev() {
                        let Some(&(control, from, to)) = super::control_edit::lines(p).get(n) else { continue };
                        let (control, key) = (control.clone(), marks::key(control).unwrap_or("").to_string());
                        let own = |i: &Inline| marks::starts(i).and_then(marks::key).or(marks::ends(i)) == Some(&key);
                        if known(&control) {
                            continue;
                        }
                        if accept && blank(p, from, to) && !no_delete(&control) {
                            p.content.retain(|i| !own(i));
                        } else if let Some(now) = self.as_it_looks(&control, p, from, to) {
                            p.content
                                .iter_mut()
                                .filter(|i| marks::starts(i).is_some() && own(i))
                                .for_each(|i| *i = Inline::Raw { xml: now.clone() });
                        }
                    }
                    let Some(now) = alone.and_then(|c| self.as_it_looks(&c, p, 0, text::len(p))) else { continue };
                    let held =
                        marks::held(&after[i]).map(|c| if marks::key(c) == marks::key(&now) { now.clone() } else { c.clone() }).collect();
                    marks::hold(&mut after[i], held);
                }
                Block::Table(t) => {
                    for c in t.rows.iter_mut().flat_map(|r| &mut r.cells) {
                        self.settle_empty(was, &mut c.blocks, accept);
                        let around = marks::around(c).last().filter(|a| !known(a)).cloned();
                        let (Some(around), [Block::Paragraph(p)]) = (around, &mut c.blocks[..]) else { continue };
                        let Some(now) = self.as_it_looks(&around, p, 0, text::len(p)) else { continue };
                        let all =
                            marks::around(c).map(|a| if marks::key(a) == marks::key(&now) { now.clone() } else { a.clone() }).collect();
                        marks::put_around(c, all);
                    }
                }
                Block::Raw { .. } => {}
            }
        }
    }

    /// The control around some of a paragraph, as what's in it looks now, if that's not what it says. One that's
    /// empty gets its placeholder.
    fn as_it_looks(&self, control: &Element, p: &mut Paragraph, from: u32, to: u32) -> Option<Element> {
        let kind = ControlKind::of(control);
        let mut now = control.clone();
        if kind == ControlKind::CheckBox {
            let text: String =
                text::slice(p, from, to).iter().filter_map(|i| if let Inline::Text(r) = i { Some(&*r.text) } else { None }).collect();
            let on = text == box_of(control, true).0;
            if on == is_checked(control) || !on && text != box_of(control, false).0 {
                return None;
            }
            set_checked(&mut now, on);
            return Some(now);
        }
        if !blank(p, from, to) || matches!(kind, ControlKind::Picture | ControlKind::Other) {
            return None;
        }
        empty_out(&mut now);
        text::insert_inline(p, from, self.prompt_run(&now));
        Some(now)
    }

    /// Puts a picture in a picture control, as wide as the one there.
    pub(super) fn fill_picture(&mut self, key: Option<&str>, bytes: Vec<u8>, kind: &str, (w, h): (f64, f64)) -> bool {
        let Some(f) = self.control_with(key).filter(|f| ControlKind::of(&f.control) == ControlKind::Picture && w > 0.0) else {
            return false;
        };
        if self.shut(&f) {
            self.refused += 1;
            return false;
        }
        let range = self.control_range(&f);
        let there = pos::para(self.blocks(self.story), &range.anchor.path).and_then(|p| {
            p.content.iter().zip(text::flat(p).spans).find_map(|(i, (at, _))| match i {
                Inline::Image(i) if (range.anchor.offset..range.focus.offset).contains(&at) => Some(i.clone()),
                _ => None,
            })
        });
        let width = there.as_ref().map_or_else(|| Emu::from_pixels(w.min(300.0)), |i| i.width);
        let media = self.add_media(kind, bytes);
        let height = Emu((width.0 as f64 * h / w).round() as i64);
        let name = there.map_or_else(|| "Picture".into(), |i| i.name);
        let image = Image { media, width, height, name, description: None, decorative: false, origin: Origin::default() };
        let mut to = f.control.clone();
        set_prompts(&mut to, false);
        self.put_in_control(&f, vec![Inline::Image(image)], to);
        true
    }

    /// Has the style placeholders are in, in every copy.
    fn know_prompts(&mut self) {
        if crate::ensure_style(&mut self.doc, PROMPT_STYLE) {
            self.shared_extra(serde_json::json!({ "style": PROMPT_STYLE }));
            self.styles_changed();
        }
    }

    fn remove_control(&mut self, f: &Found) -> bool {
        if no_delete(&f.control) || self.locked_in(f) {
            self.refused += 1;
            return false;
        }
        self.filling = true;
        let mut splices = Vec::new();
        let mut caret = None;
        // A placeholder goes with it.
        if prompts(&f.control) && ControlKind::of(&f.control) != ControlKind::Picture {
            let e = self.fill_control(f, Vec::new(), f.control.clone());
            (splices, caret) = (e.splices, e.selection);
        }
        for s in self.put_control(f, None) {
            edit::push(&mut splices, s);
        }
        let mark = if let Site::Line(..) = f.site { text::OBJECT.len_utf8() as u32 } else { 0 };
        let mut sel = caret.unwrap_or_else(|| self.sel.clone());
        for end in [&mut sel.anchor, &mut sel.focus] {
            end.offset = end.offset.saturating_sub(mark);
        }
        let sel = self.clamp(sel);
        self.record(splices, Some(sel), None);
        self.filling = false;
        true
    }

    fn set_control(&mut self, f: &Found, set: &ControlSettings) -> bool {
        let mut to = f.control.clone();
        let pr = to.child_or_insert(ns::W, "sdtPr");
        if let Some(title) = set.title.as_deref().map(str::trim) {
            pr.remove_children(ns::W, "alias");
            if !title.is_empty() {
                pr.place(w("alias", title), SDT_PR);
            }
        }
        if set.no_delete.is_some() || set.no_edit.is_some() {
            let lock = match (set.no_delete.unwrap_or(no_delete(&f.control)), set.no_edit.unwrap_or(no_edit(&f.control))) {
                (true, true) => Some("sdtContentLocked"),
                (true, false) => Some("sdtLocked"),
                (false, true) => Some("contentLocked"),
                (false, false) => None,
            };
            pr.remove_children(ns::W, "lock");
            lock.into_iter().for_each(|l| pr.place(w("lock", l), SDT_PR));
        }
        if let (Some(format), Some(date)) = (&set.format, own_mut(&mut to, &["date"])) {
            date.remove_children(ns::W, "dateFormat");
            date.children.insert(0, Node::Element(w("dateFormat", format)));
        }
        if let (Some(texts), Some(list)) = (&set.choices, own_mut(&mut to, LISTS)) {
            let was: Vec<Element> = list.children_named(ns::W, "listItem").cloned().collect();
            list.remove_children(ns::W, "listItem");
            let mut done: Vec<&str> = Vec::new();
            for t in texts.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
                // (Word takes a list with the same choice twice for damaged.)
                if !done.contains(&t) {
                    done.push(t);
                    let new = || Element::new(ns::W, "listItem").with_attr(ns::W, "displayText", t).with_attr(ns::W, "value", t);
                    list.push(was.iter().find(|i| choice(i) == t).cloned().unwrap_or_else(new));
                }
            }
        }
        let mut content = None;
        if let Some(prompt) = set.placeholder.as_deref().map(str::trim).filter(|p| !p.is_empty() && *p != self.prompt_of(&f.control)) {
            say_prompt(&mut to, prompt);
            if prompts(&f.control) && ControlKind::of(&f.control) != ControlKind::Picture {
                if self.locked_in(f) {
                    self.refused += 1;
                    return false;
                }
                self.know_prompts();
                content = Some(self.prompt_run(&to));
            }
        }
        if to.same_content(&f.control) {
            return false;
        }
        match content {
            Some(run) => self.put_in_control(f, vec![run], to),
            None => {
                self.filling = true;
                let splices = self.put_control(f, Some(&to));
                self.record(splices, None, None);
                self.filling = false;
            }
        }
        true
    }

    /// Puts a new control in at the caret, or around the selected text for one with text.
    fn insert_control(&mut self, draft: &ControlDraft) -> bool {
        let Some(kind) = draft.kind.filter(|k| *k != ControlKind::Other) else { return false };
        // Not in one that can have only text, or only what's picked.
        let whole = |f: &Found| ControlKind::of(&f.control).picked() || self.line_ends() == Some(false);
        if let Some(f) = self.control_here().filter(whole) {
            let mut end = self.control_range(&f).focus;
            if let Site::Line(..) = f.site {
                end.offset += text::OBJECT.len_utf8() as u32;
            }
            self.set_selection(Selection::caret(end));
        }
        let (from, to) = self.sel.ordered();
        if self.controls_at(&from).iter().chain(&self.controls_at(&to)).any(|f| no_edit(&f.control)) {
            self.refused += 1;
            return false;
        }
        self.know_prompts();
        let key = self.new_control_key();
        let mut control = Element::new(ns::W, "sdt");
        marks::set_key(&mut control, &key);
        let id = self.new_control_id(&key);
        let mut pr = Element::new(ns::W, "sdtPr").with_child(w("id", &id.to_string()));
        match kind {
            ControlKind::CheckBox => {
                let state = |name: &str, code: &str| {
                    Element::new(ns::W14, name).with_attr(ns::W14, "val", code).with_attr(ns::W14, "font", BOX_FONT)
                };
                let checkbox = Element::new(ns::W14, "checkbox")
                    .with_child(Element::new(ns::W14, "checked").with_attr(ns::W14, "val", "0"))
                    .with_child(state("checkedState", "2612"))
                    .with_child(state("uncheckedState", "2610"));
                pr.push(checkbox);
            }
            ControlKind::DropDown => drop(pr.push(Element::new(ns::W, "dropDownList"))),
            ControlKind::ComboBox => drop(pr.push(Element::new(ns::W, "comboBox"))),
            ControlKind::Date => {
                let format = draft.set.format.as_deref().unwrap_or("yyyy-MM-dd");
                let date = Element::new(ns::W, "date")
                    .with_child(w("dateFormat", format))
                    .with_child(w("lid", if draft.text.is_empty() { "en-US" } else { &draft.text }))
                    .with_child(w("storeMappedDataAs", "dateTime"))
                    .with_child(w("calendar", "gregorian"));
                pr.push(date);
            }
            ControlKind::Picture => drop(pr.push(Element::new(ns::W, "picture"))),
            ControlKind::Text | ControlKind::Other => {}
        }
        control.push(pr);
        let (from, to) = self.sel.ordered();
        let around = kind == ControlKind::Text && from != to;
        if around && from.path != to.path {
            return self.hold_blocks(control, &from.path, &to.path);
        }
        // Not around part of another.
        let keys = |at: &Pos| self.controls_at(at).into_iter().map(|f| f.key).collect::<Vec<_>>();
        if around && keys(&from) != keys(&to) {
            return false;
        }
        let content = match kind {
            _ if around => Vec::new(),
            ControlKind::CheckBox => {
                let props = pos::para(self.blocks(self.story), &to.path).map(|p| text::typing_props(p, to.offset)).unwrap_or_default();
                let font = Some(BOX_FONT.to_string());
                vec![Inline::Text(Run {
                    text: "\u{2610}".into(),
                    props: RunProps { font: font.clone(), font_east_asian: font, ..props },
                    ..Default::default()
                })]
            }
            // (Its picture is put in next.)
            ControlKind::Picture => Vec::new(),
            _ => {
                let prompt = self.prompt_of(&control);
                say_prompt(&mut control, &prompt);
                set_prompts(&mut control, true);
                vec![self.prompt_run(&control)]
            }
        };
        let start = if around { from.offset } else { to.offset };
        let inside = start + text::OBJECT.len_utf8() as u32;
        let root = self.blocks_mut(self.story);
        let splice = edit::change_para(root, &to.path, |p| {
            let [open, close] = marks::marks(control);
            let mut at = to.offset;
            for i in std::iter::once(close).chain(content.into_iter().rev()) {
                text::insert_inline(p, at, i);
                at = to.offset;
            }
            text::insert_inline(p, start, open);
        });
        self.filling = true;
        self.record(splice.into_iter().collect(), Some(Selection::caret(Pos::new(to.path, inside))), None);
        self.filling = false;
        self.select_prompt();
        true
    }

    /// An id no control in the story being edited has, a number of 32 bits as Word's are.
    fn new_control_id(&self, key: &str) -> i32 {
        use std::hash::{Hash, Hasher};
        let taken: Vec<String> =
            self.all_controls().iter().filter_map(|f| f.control.path(ns::W, &["sdtPr", "id"]).and_then(val).map(str::to_string)).collect();
        let id = |n: u32| {
            let mut h = super::Fnv::default();
            (key, n).hash(&mut h);
            h.finish() as i32
        };
        (0..).map(id).find(|id| !taken.contains(&id.to_string())).unwrap()
    }

    /// Puts a control around whole paragraphs, and any tables between them.
    fn hold_blocks(&mut self, control: Element, from: &Path, to: &Path) -> bool {
        // As deep as the two have a list of blocks in common.
        let same = from.0.iter().zip(&to.0).take_while(|(a, b)| a == b).count() / 3 * 3;
        let (container, first, last) = (&from.0[..same], from.0[same], to.0[same]);
        let root = self.blocks_mut(self.story);
        let Some(list) = pos::blocks_at(root, container).filter(|l| (last as usize) < l.len()) else { return false };
        let mut now = list[first as usize..=last as usize].to_vec();
        // Inside the controls that all of them are in, and around those that only some are.
        let deep = super::control_edit::shared(now.iter()).len();
        let ends = [first.checked_sub(1), Some(last + 1)].map(|i| i.and_then(|i| list.get(i as usize)));
        let cut = |outer: Option<&Block>, inner: &Block| {
            outer.is_some_and(|o| marks::held(o).skip(deep).zip(marks::held(inner).skip(deep)).any(|(a, b)| marks::key(a) == marks::key(b)))
        };
        if cut(ends[0], &now[0]) || cut(ends[1], &now[now.len() - 1]) {
            return false;
        }
        for b in &mut now {
            let mut held: Vec<Element> = marks::held(b).cloned().collect();
            held.insert(deep, control.clone());
            marks::hold(b, held);
        }
        let splices = super::control_edit::one_by_one(root, container, first, now);
        self.filling = true;
        self.record(splices, None, None);
        self.filling = false;
        true
    }
}

/// Gives a control a placeholder of its own.
fn say_prompt(control: &mut Element, prompt: &str) {
    set_own_prompt(control, prompt);
    let pr = control.child_or_insert(ns::W, "sdtPr");
    pr.remove_children(ns::W, "placeholder");
    pr.place(Element::new(ns::W, "placeholder").with_child(w("docPart", &glossary::name_of(prompt))), SDT_PR);
}
