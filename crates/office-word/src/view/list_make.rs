//! Changing how a list numbers its levels: what each number looks like, where it stands, and the style whose
//! paragraphs it's for. Like `style_make`, the code loads on demand.
//!
//! A list (`w:num`) uses a definition (`w:abstractNum`), which can be several lists'. It's the definition
//! that changes, as Word does it, so every paragraph in the list follows, wherever it is and whoever makes
//! it. Its markup before and after is a step as a style's is ([`StyleStep`](super::style_edit::StyleStep)).

use office_core::formats::docx::{val, PPR, RPR};
use office_core::model::Origin;
use office_core::units::Emu;
use office_core::xml::{ns, Element, Node};
use office_engine::pos;
use serde::{Deserialize, Serialize};

use super::{StoryId, WordView};
use crate::numbering::{definition, read_level, FORMATS};
use crate::{list_step_id, style_markup, word, ListKind};

/// The list the caret is in.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListLook {
    /// The caret's level, from 0.
    pub level: u8,
    pub levels: Vec<LevelDraft>,
}

/// What to make of the list the caret is in, or a new one for the selected paragraphs.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ListDraft {
    /// Makes a new one though the caret is in a list.
    pub new: bool,
    /// Its levels from the first. What a level leaves out stays as it is.
    pub levels: Vec<LevelDraft>,
}

/// One level of a list, or what to change of it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LevelDraft {
    /// Word's name for the numbers: `decimal`, `lowerLetter`, `upperRoman`… or `bullet` or `none`.
    pub format: Option<String>,
    /// The label, with `%1` for the first level's number: `%1.%2.`, or the bullet.
    pub text: Option<String>,
    pub start: Option<u32>,
    /// Where the number is and where the text starts, in twentieths of a point from the margin.
    pub number_at: Option<i64>,
    pub text_at: Option<i64>,
    /// Which side of the number is there: `left`, `center` or `right`.
    pub align: Option<String>,
    /// `tab`, `space` or `nothing` between the two.
    pub after: Option<String>,
    /// Levels above count in digits here whatever their own numbers are.
    pub legal: Option<bool>,
    /// Starts again after a level above.
    pub restart: Option<bool>,
    /// The style whose paragraphs are at this level, or `""` for none.
    pub style: Option<String>,
}

const LEVEL: &[&[&str]] = &[
    &["start"],
    &["numFmt"],
    &["lvlRestart"],
    &["pStyle"],
    &["isLgl"],
    &["suff"],
    &["lvlText"],
    &["lvlPicBulletId"],
    &["legacy"],
    &["lvlJc"],
    &["pPr"],
    &["rPr"],
];
/// As far as Word lets a number be from the margin, 22 inches.
const FARTHEST: i64 = 31_680;

fn w(name: &str, v: &str) -> Element {
    Element::new(ns::W, name).with_attr(ns::W, "val", v)
}

/// Where a level's number is and where its text starts.
fn places(lvl: &Element) -> (i64, i64) {
    let ind = lvl.path(ns::W, &["pPr", "ind"]);
    let tw = |k: &str| ind.and_then(|i| i.attr_ns(ns::W, k)).and_then(|v| Emu::parse(v, Emu::PER_TWIP)).map(|e| e.0 / Emu::PER_TWIP);
    let text = tw("start").or_else(|| tw("left")).unwrap_or(0);
    let first = tw("hanging").map(|h| -h).or_else(|| tw("firstLine")).unwrap_or(0);
    (text + first, text)
}

/// Changes a level's markup, which stays as it was but for what `set` says.
fn change(lvl: &mut Element, set: &LevelDraft) {
    if let Some(n) = set.start {
        lvl.place(w("start", &n.min(32_767).to_string()), LEVEL);
    }
    let was = read_level(lvl, 0);
    let bullet = set.format.as_deref().unwrap_or(&was.format) == "bullet";
    if let Some(format) = set.format.as_deref().filter(|f| matches!(*f, "bullet" | "none") || FORMATS.contains(f)) {
        // Newer Words' own formats are in here.
        lvl.children.retain(|n| !matches!(n, Node::Element(e) if e.local == "AlternateContent"));
        lvl.place(w("numFmt", format), LEVEL);
    }
    if let Some(text) = &set.text {
        lvl.place(w("lvlText", &text.chars().filter(|c| !c.is_control()).take(100).collect::<String>()), LEVEL);
    }
    // A bullet's font is for its own character, and not for a number after it.
    if bullet != (was.format == "bullet") || bullet && set.text.as_ref().is_some_and(|t| *t != was.text) {
        lvl.clear(ns::W, &["lvlPicBulletId"]);
        let mut rpr = lvl.child(ns::W, "rPr").cloned().unwrap_or_else(|| Element::new(ns::W, "rPr"));
        rpr.clear(ns::W, &["rFonts"]);
        if bullet {
            let fonts = Element::new(ns::W, "rFonts").with_attr(ns::W, "ascii", "Calibri").with_attr(ns::W, "hAnsi", "Calibri");
            rpr.place(fonts.with_attr(ns::W, "cs", "Calibri"), RPR);
        }
        if rpr.elements().next().is_some() {
            lvl.place(rpr, LEVEL);
        } else {
            lvl.clear(ns::W, &["rPr"]);
        }
    }
    if let Some(on) = set.restart {
        lvl.clear(ns::W, &["lvlRestart"]);
        if !on {
            lvl.place(w("lvlRestart", "0"), LEVEL);
        }
    }
    if let Some(on) = set.legal {
        lvl.clear(ns::W, &["isLgl"]);
        if on {
            lvl.place(Element::new(ns::W, "isLgl"), LEVEL);
        }
    }
    if let Some(after) = set.after.as_deref().filter(|a| matches!(*a, "tab" | "space" | "nothing")) {
        lvl.clear(ns::W, &["suff"]);
        if after != "tab" {
            lvl.place(w("suff", after), LEVEL);
        }
    }
    if let Some(align) = set.align.as_deref().filter(|a| matches!(*a, "left" | "center" | "right")) {
        lvl.place(w("lvlJc", align), LEVEL);
    }
    if let Some(style) = &set.style {
        lvl.clear(ns::W, &["pStyle"]);
        if !style.is_empty() {
            lvl.place(w("pStyle", style), LEVEL);
        }
    }
    let (number, text) = places(lvl);
    let to = (set.number_at.unwrap_or(number).clamp(0, FARTHEST), set.text_at.unwrap_or(text).clamp(0, FARTHEST));
    if to != (number, text) {
        let mut ppr = lvl.child(ns::W, "pPr").cloned().unwrap_or_else(|| Element::new(ns::W, "pPr"));
        // Older Words' stop where the text started.
        if let Some(tabs) = ppr.child_mut(ns::W, "tabs") {
            tabs.children.retain(|n| !matches!(n, Node::Element(e) if val(e) == Some("num")));
            if tabs.elements().next().is_none() {
                ppr.clear(ns::W, &["tabs"]);
            }
        }
        let mut ind = ppr.child(ns::W, "ind").cloned().unwrap_or_else(|| Element::new(ns::W, "ind"));
        for name in ["start", "left", "hanging", "firstLine"] {
            ind.remove_attr(ns::W, name);
            ind.remove_attr(ns::W, &format!("{name}Chars"));
        }
        ind.set_attr(ns::W, "left", to.1.to_string());
        let (name, by) = if to.0 > to.1 { ("firstLine", to.0 - to.1) } else { ("hanging", to.1 - to.0) };
        ind.set_attr(ns::W, name, by.to_string());
        ppr.place(ind, PPR);
        lvl.place(ppr, LEVEL);
    }
}

fn at_level(e: &Element, i: usize) -> bool {
    e.attr_ns(ns::W, "ilvl").and_then(|v| v.parse().ok()) == Some(i)
}

impl WordView {
    /// The list the caret is in, by its id, and the caret's level.
    fn caret_list(&self) -> Option<(String, u8)> {
        if self.story != StoryId::Body {
            return None;
        }
        let p = pos::para(self.blocks(StoryId::Body), &self.sel.ordered().0.path)?;
        crate::list_of(&self.doc, p).filter(|(n, _)| n != "0" && word(&self.doc).is_some_and(|w| w.numbering.levels(n).is_some()))
    }

    /// A list's own markup, and the definition's it uses.
    fn list_markup(&self, num: &str) -> Option<(Element, Element)> {
        let root = &word(&self.doc)?.numbering_xml.as_ref()?.root;
        let list = root.children_named(ns::W, "num").find(|n| n.attr_ns(ns::W, "numId") == Some(num))?;
        let id = list.child(ns::W, "abstractNumId").and_then(val)?;
        let abs = root.children_named(ns::W, "abstractNum").find(|a| a.attr_ns(ns::W, "abstractNumId") == Some(id))?;
        let markup = |e: &Element| Some(style_markup(&self.doc, &list_step_id(e)?)?.1);
        Some((markup(list)?, markup(definition(root, abs))?))
    }

    /// The list the caret is in, for a dialog to show.
    pub fn list_look(&self) -> Option<ListLook> {
        let (num, level) = self.caret_list()?;
        let (list, abs) = self.list_markup(&num)?;
        let known = word(&self.doc)?.numbering.levels(&num)?;
        let levels = known.iter().enumerate().map(|(i, l)| {
            let own = list.elements().filter(|e| at_level(e, i)).find_map(|o| o.child(ns::W, "lvl"));
            let lvl = own.or_else(|| abs.elements().find(|e| at_level(e, i)));
            let (number, text) = lvl.map_or((0, 0), places);
            LevelDraft {
                format: Some(l.format.clone()),
                text: Some(l.text.clone()),
                start: Some(l.start),
                number_at: Some(number),
                text_at: Some(text),
                align: Some(match lvl.and_then(|l| l.child(ns::W, "lvlJc")).and_then(val) {
                    Some("right" | "end") => "right".into(),
                    Some("center") => "center".into(),
                    _ => "left".into(),
                }),
                after: Some(match l.after {
                    None => "nothing".into(),
                    Some(' ') => "space".into(),
                    _ => "tab".into(),
                }),
                legal: Some(l.legal),
                restart: Some(i == 0 || l.restart.is_some()),
                style: Some(l.paragraph_style.clone().unwrap_or_default()),
            }
        });
        Some(ListLook { level, levels: levels.collect() })
    }

    /// Changes the list the caret is in, or puts the selected paragraphs in a new one, as `draft` says.
    pub fn save_list(&mut self, draft: &ListDraft) -> bool {
        if self.story != StoryId::Body {
            return false;
        }
        let there = self.caret_list().filter(|_| !draft.new);
        self.begin_group();
        let num = match &there {
            Some((num, _)) => num.clone(),
            None => self.new_list(ListKind::Numbers),
        };
        self.change_list(&num, &draft.levels);
        if there.is_none() {
            match draft.levels.iter().find_map(|l| l.style.as_deref().filter(|s| !s.is_empty())) {
                // As Word does: the paragraphs are the first heading, unless they're headings already. A list
                // of their own would go before their style's.
                Some(first) => {
                    let mut paras = self.selected_paras();
                    for p in &mut paras {
                        if let Some(mut own) = p.origin.get().filter(|o| o.path(ns::W, &["pPr", "numPr"]).is_some()).cloned() {
                            own.child_or_insert(ns::W, "pPr").clear(ns::W, &["numPr"]);
                            p.origin = Origin::new(own);
                            p.props.level = None;
                        }
                        if crate::list_of(&self.doc, p).is_none_or(|(n, _)| n != num) {
                            p.props.style = Some(first.to_string());
                        }
                    }
                    self.put_selected(paras);
                }
                None => self.put_in_list(Some(&num)),
            }
        }
        self.end_group();
        self.stale = true;
        true
    }

    fn change_list(&mut self, num: &str, levels: &[LevelDraft]) {
        let Some((mut list, mut abs)) = self.list_markup(num) else { return };
        let was = word(&self.doc).and_then(|w| w.numbering.levels(num)).map(<[_]>::to_vec).unwrap_or_default();
        let mut links = Vec::new();
        for (i, set) in levels.iter().enumerate().take(9) {
            let own = list.elements_mut().find(|e| at_level(e, i));
            let mut set = set.clone();
            if let Some(own) = own {
                // A list that starts elsewhere than its definition says so itself.
                if let Some(start) = own.child_mut(ns::W, "startOverride").filter(|_| set.start.is_some()) {
                    start.set_attr(ns::W, "val", set.start.take().unwrap_or(1).to_string());
                }
                if let Some(lvl) = own.child_mut(ns::W, "lvl") {
                    change(lvl, &set);
                    set = LevelDraft { style: set.style, ..LevelDraft::default() };
                }
            }
            if abs.elements().all(|e| !at_level(e, i)) {
                abs.push(Element::new(ns::W, "lvl").with_attr(ns::W, "ilvl", i.to_string()));
            }
            if let Some(lvl) = abs.elements_mut().find(|e| at_level(e, i)) {
                change(lvl, &set);
            }
            if let Some(style) = set.style {
                links.push((i, was.get(i).and_then(|l| l.paragraph_style.clone()).unwrap_or_default(), style));
            }
        }
        // Word shows only the first level of one that says it has no more.
        if let Some(kind) = abs.child_mut(ns::W, "multiLevelType").filter(|k| val(k) == Some("singleLevel")) {
            kind.set_attr(ns::W, "val", "multilevel");
        }
        // The styles first: a level names one that's there.
        for (_, _, to) in links.iter().filter(|(_, _, to)| !to.is_empty()) {
            self.add_style(to);
        }
        for el in [abs, list] {
            if let Some(id) = list_step_id(&el) {
                self.change_style(&id, Some(el));
            }
        }
        // A style says which list it's in, too.
        for (_, was, _) in links.iter().filter(|(_, was, to)| !was.is_empty() && !links.iter().any(|(_, _, l)| l == was) && was != to) {
            self.number_style(was, num, None);
        }
        for (i, _, to) in links.iter().filter(|(_, _, to)| !to.is_empty()) {
            self.number_style(to, num, Some(*i));
        }
    }

    /// Puts the paragraphs of a style in a list, or takes them out of it.
    fn number_style(&mut self, id: &str, num: &str, level: Option<usize>) {
        let Some((_, mut el)) = style_markup(&self.doc, id) else { return };
        let mut ppr = el.child(ns::W, "pPr").cloned().unwrap_or_else(|| Element::new(ns::W, "pPr"));
        match level {
            Some(level) => {
                let mut to = Element::new(ns::W, "numPr");
                if level > 0 {
                    to.push(w("ilvl", &level.to_string()));
                }
                ppr.place(to.with_child(w("numId", num)), PPR);
            }
            None if ppr.path(ns::W, &["numPr", "numId"]).and_then(val) == Some(num) => ppr.clear(ns::W, &["numPr"]),
            None => return,
        }
        crate::styles::place(&mut el, ppr);
        self.change_style(id, Some(el));
    }
}
