//! Changing how a list numbers its levels: what each number looks like, where it stands, and the style whose
//! paragraphs it's for. Like `style_make`, the code loads on demand.
//!
//! A list (`w:num`) uses a definition (`w:abstractNum`), which can be several lists'. It's the definition
//! that changes, as Word does it, so every paragraph in the list follows, wherever it is and whoever makes
//! it. Its markup before and after is a step as a style's is ([`StyleStep`](super::style_edit::StyleStep)).

use office_core::drawing::Theme;
use office_core::formats::docx::{read_run_props, val, PPR, RPR};
use office_core::model::Origin;
use office_core::sort::sort_by;
use office_core::units::Emu;
use office_core::xml::{ns, Element, Node};
use office_engine::pos::{self, Path};
use serde::{Deserialize, Serialize};

use super::resolve::{put_color, say_color, INK};
use super::{StoryId, WordView};
use crate::numbering::{definition, read_level, FORMATS};
use crate::styles::{DEFINITION, LEVEL, OVERRIDE};
use crate::{list_step_id, style_markup, word, ListKind, StyleKind};

/// The list the caret is in.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListLook {
    /// The caret's level, from 0.
    pub level: u8,
    /// The number the caret's paragraph has at its level.
    pub number: u32,
    pub levels: Vec<LevelDraft>,
    /// The list style that has these levels, by its id, and its name.
    pub style: Option<(String, String)>,
    /// The document's pictures for bullets: each one's id, and the picture's.
    pub pictures: Vec<(String, String)>,
}

/// A list style, for a menu to show.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListStyle {
    pub id: String,
    pub name: String,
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
    /// The list style to put the selected paragraphs in, by id, instead.
    pub style: Option<String>,
    /// What to call the levels as a list style, which makes one if they aren't, or `""` for them not to be one.
    pub name: Option<String>,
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
    /// How the number looks, where that isn't as its paragraph's text. An empty font or color is the text's.
    pub font: Option<String>,
    /// Half-points, or 0 for the text's.
    pub size: Option<u32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    /// `RRGGBB`.
    pub color: Option<String>,
    /// The picture that's the bullet, by its id, or `""` for none.
    pub picture: Option<String>,
}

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
    // As it's written: a symbol font's bullet isn't the character it shows.
    let raw = lvl.child(ns::W, "lvlText").and_then(val).unwrap_or_default().to_string();
    let bullet = set.format.as_deref().unwrap_or(&was.format) == "bullet";
    if let Some(format) = set.format.as_deref().filter(|f| FORMATS.contains(f)) {
        // Newer Words' own formats are in here.
        lvl.children.retain(|n| !matches!(n, Node::Element(e) if e.local == "AlternateContent"));
        lvl.place(w("numFmt", format), LEVEL);
        // Digits whatever the format, which would hide the one picked.
        if !matches!(format, "decimal" | "decimalZero") {
            lvl.clear(ns::W, &["isLgl"]);
        }
    }
    // A bullet, no number and a number each have a label of their own.
    let kind = |f: &str| [f == "bullet", f == "none"];
    let level = lvl.attr_ns(ns::W, "ilvl").and_then(|v| v.parse::<u8>().ok()).unwrap_or(0);
    let text = set.text.clone().or_else(|| match set.format.as_deref().filter(|f| kind(f) != kind(&was.format))? {
        "bullet" => Some("•".into()),
        "none" => Some(String::new()),
        _ => Some(format!("%{}.", level.min(8) + 1)),
    });
    if let Some(text) = &text {
        lvl.place(w("lvlText", &text.chars().filter(|c| !c.is_control()).take(100).collect::<String>()), LEVEL);
    }
    // A bullet's font is for its own character, and not for a number after it.
    if bullet != (was.format == "bullet") || bullet && text.as_ref().is_some_and(|t| *t != raw) {
        lvl.clear(ns::W, &["lvlPicBulletId"]);
        let mut rpr = lvl.child(ns::W, "rPr").cloned().unwrap_or_else(|| Element::new(ns::W, "rPr"));
        rpr.clear(ns::W, &["rFonts"]);
        if bullet {
            rpr.place(fonts("Calibri"), RPR);
        }
        if rpr.elements().next().is_some() {
            lvl.place(rpr, LEVEL);
        } else {
            lvl.clear(ns::W, &["rPr"]);
        }
    }
    if let Some(picture) = &set.picture {
        lvl.clear(ns::W, &["lvlPicBulletId"]);
        if !picture.is_empty() {
            // With the bullet Word puts under a picture, for what doesn't show one.
            lvl.place(w("numFmt", "bullet"), LEVEL);
            lvl.place(w("lvlText", "\u{F0B7}"), LEVEL);
            lvl.place(w("lvlPicBulletId", picture), LEVEL);
            let mut rpr = lvl.child(ns::W, "rPr").cloned().unwrap_or_else(|| Element::new(ns::W, "rPr"));
            rpr.place(fonts("Symbol"), RPR);
            lvl.place(rpr, LEVEL);
        }
    }
    dress(lvl, set);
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
    let placed = |set: Option<i64>, now: i64| set.map_or(now, |v| v.clamp(0, FARTHEST));
    let to = (placed(set.number_at, number), placed(set.text_at, text));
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

fn fonts(name: &str) -> Element {
    ["ascii", "hAnsi", "cs"].iter().fold(Element::new(ns::W, "rFonts"), |el, k| el.with_attr(ns::W, k, name))
}

/// Changes how a level's number looks.
fn dress(lvl: &mut Element, set: &LevelDraft) {
    let mut rpr = lvl.child(ns::W, "rPr").cloned().unwrap_or_else(|| Element::new(ns::W, "rPr"));
    if let Some(font) = &set.font {
        rpr.clear(ns::W, &["rFonts"]);
        if !font.is_empty() {
            rpr.place(fonts(font), RPR);
        }
    }
    for (names, on) in [(["b", "bCs"], set.bold), (["i", "iCs"], set.italic)] {
        for name in names.iter().filter(|_| on.is_some()) {
            // Off is said too: the paragraph's text may be bold.
            rpr.place(if on == Some(true) { Element::new(ns::W, name) } else { w(name, "0") }, RPR);
        }
    }
    if let Some(size) = set.size {
        rpr.clear(ns::W, &["sz", "szCs"]);
        for name in ["sz", "szCs"].iter().filter(|_| size > 0) {
            rpr.place(w(name, &size.clamp(2, 3276).to_string()), RPR);
        }
    }
    if let Some(color) = &set.color {
        rpr.clear(ns::W, &["color"]);
        if !color.is_empty() {
            let mut el = Element::new(ns::W, "color");
            put_color(&mut el, "val", INK, color);
            rpr.place(el, RPR);
        }
    }
    if rpr.elements().next().is_some() {
        lvl.place(rpr, LEVEL);
    } else {
        lvl.clear(ns::W, &["rPr"]);
    }
}

/// Takes styles off the levels in a definition, or in a list that has some of its own. Says whether any had one.
fn unlink(el: &mut Element, ids: &[&str]) -> bool {
    let mut any = false;
    for c in el.elements_mut() {
        if c.is(ns::W, "lvlOverride") {
            any |= unlink(c, ids);
        } else if c.child(ns::W, "pStyle").and_then(val).is_some_and(|s| ids.contains(&s)) {
            c.clear(ns::W, &["pStyle"]);
            any = true;
        }
    }
    any
}

/// How a level's number looks, for a dialog.
fn worn(lvl: Option<&Element>, bullet: bool, theme: &Theme) -> LevelDraft {
    let run = lvl.and_then(|l| l.child(ns::W, "rPr")).map(read_run_props).unwrap_or_default();
    LevelDraft {
        // A bullet's font is part of which bullet it is.
        font: Some(run.font.filter(|_| !bullet).unwrap_or_default()),
        size: Some(run.size.map_or(0, |s| s.half_points())),
        bold: run.bold,
        italic: run.italic,
        color: Some(run.color.map_or_else(String::new, |c| say_color(Some(theme), &c))),
        ..Default::default()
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
        let (num, level) = crate::list_of(&self.doc, p).filter(|(n, _)| n != "0")?;
        word(&self.doc)?.numbering.levels(&num)?;
        Some((num, level.min(8)))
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
        let w = word(&self.doc)?;
        let theme = self.theme();
        let known = w.numbering.levels(&num)?;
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
                picture: Some(l.picture.clone().filter(|p| self.extras.bullets.contains_key(p)).unwrap_or_default()),
                ..worn(lvl, l.format == "bullet", &theme)
            }
        });
        let levels = levels.collect();
        let caret = pos::para(self.blocks(StoryId::Body), &self.sel.ordered().0.path)?;
        let all = crate::paragraphs(&self.doc);
        let places = w.numbering.places(all.iter().map(|p| crate::counted(p, crate::list_of(&self.doc, p))));
        let here = all.iter().position(|p| std::ptr::eq(*p, caret)).and_then(|i| places.into_iter().nth(i)?);
        let number = here.map_or(1, |p| p.counts[level as usize]);
        Some(ListLook { level, number, levels, style: self.list_style_of(&abs), pictures: self.bullet_pictures() })
    }

    /// The list style a definition is, by its id, and its name.
    fn list_style_of(&self, abs: &Element) -> Option<(String, String)> {
        let id = abs.child(ns::W, "styleLink").and_then(val)?;
        word(&self.doc)?.styles.get(id).map(|s| (s.id.clone(), s.name.clone()))
    }

    /// The document's pictures for bullets: each one's id, and the picture's.
    pub fn bullet_pictures(&self) -> Vec<(String, String)> {
        let mut all: Vec<_> = self.extras.bullets.iter().map(|(id, (media, _))| (id.clone(), media.clone())).collect();
        sort_by(&mut all, Ord::cmp);
        all
    }

    /// The document's list styles.
    pub fn list_styles(&self) -> Vec<ListStyle> {
        let Some(w) = word(&self.doc) else { return Vec::new() };
        let of = |s: &crate::Style| {
            let levels = w.numbering.levels(s.num_id.as_ref()?)?.iter();
            let level = |l: &crate::numbering::Level| LevelDraft {
                format: Some(l.format.clone()),
                text: Some(l.text.clone()),
                start: Some(l.start),
                legal: Some(l.legal),
                ..Default::default()
            };
            Some(ListStyle { id: s.id.clone(), name: s.name.clone(), levels: levels.map(level).collect() })
        };
        w.styles.styles.iter().filter(|s| s.kind == StyleKind::Numbering).filter_map(of).collect()
    }

    /// Changes the list the caret is in, or puts the selected paragraphs in a new one, as `draft` says.
    pub fn save_list(&mut self, draft: &ListDraft) -> bool {
        if self.story != StoryId::Body {
            return false;
        }
        if let Some(id) = &draft.style {
            let num =
                word(&self.doc).and_then(|w| w.styles.get(id)).filter(|s| s.kind == StyleKind::Numbering).and_then(|s| s.num_id.clone());
            // Someone may have deleted it by now.
            let there = num.as_deref().and_then(|n| self.list_markup(n)).is_some();
            if there {
                self.put_in_list(num.as_deref());
            }
            return there;
        }
        // Word tells its styles apart by name, so a name it can't have changes nothing.
        let named = draft.name.as_ref().map(|n| n.trim().to_string());
        let there = self.caret_list().filter(|_| !draft.new);
        let own = there.as_ref().filter(|_| named.is_some()).and_then(|(num, _)| self.list_style_of(&self.list_markup(num)?.1));
        if let Some(name) = named.as_ref().filter(|n| !n.is_empty() && own.as_ref().is_none_or(|o| o.1 != **n)) {
            if !self.can_be_called(name, own.as_ref().map(|o| o.0.as_str())) {
                return false;
            }
        }
        self.begin_group();
        let num = match &there {
            Some((num, _)) => num.clone(),
            None => self.new_list(ListKind::Numbers),
        };
        self.change_list(&num, &draft.levels);
        if let Some(name) = named {
            self.name_list(&num, &name, own.map(|o| o.0));
        }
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

    /// Makes a list's levels a list style called `name`, or renames the one they are. With no name, they're none.
    fn name_list(&mut self, num: &str, name: &str, style: Option<String>) {
        let (id, el) = match style.and_then(|id| Some((id.clone(), style_markup(&self.doc, &id)?.1))) {
            Some((id, _)) if name.is_empty() => {
                self.forget_list_style(&id);
                return self.change_style(&id, None);
            }
            Some((id, mut el)) => {
                crate::styles::place(&mut el, w("name", name));
                (id, el)
            }
            None if name.is_empty() => return,
            None => {
                let Some(id) = word(&self.doc).map(|w| super::style_make::new_id(&w.styles, name)) else { return };
                let mut el = Element::new(ns::W, "style").with_attr(ns::W, "type", "numbering").with_attr(ns::W, "customStyle", "1");
                el.set_attr(ns::W, "styleId", &id);
                let numbered = Element::new(ns::W, "pPr").with_child(Element::new(ns::W, "numPr").with_child(w("numId", num)));
                for child in [w("name", name), w("uiPriority", "99"), numbered] {
                    crate::styles::place(&mut el, child);
                }
                (id, el)
            }
        };
        self.change_style(&id, Some(el));
        if let Some((_, mut abs)) = self.list_markup(num) {
            abs.place(w("styleLink", &id), DEFINITION);
            if let Some(step) = list_step_id(&abs) {
                self.change_style(&step, Some(abs));
            }
        }
    }

    /// Gives the lists in a list style that's about to go levels of their own.
    fn forget_list_style(&mut self, id: &str) {
        let Some(xml) = word(&self.doc).and_then(|w| w.numbering_xml.as_ref()) else { return };
        let mut to = Vec::new();
        for a in xml.root.children_named(ns::W, "abstractNum") {
            let links = ["styleLink", "numStyleLink"].map(|l| a.child(ns::W, l).and_then(val) == Some(id));
            let Some(step) = list_step_id(a).filter(|_| links.contains(&true)) else { continue };
            let mut own = a.clone();
            own.clear(ns::W, &["styleLink", "numStyleLink"]);
            if links[1] {
                own.clear(ns::W, &["lvl"]);
                for l in definition(&xml.root, a).children_named(ns::W, "lvl") {
                    own.push(l.clone());
                }
            }
            to.push((step, own));
        }
        for (step, a) in to {
            self.change_style(&step, Some(a));
        }
    }

    /// Starts the list again at the caret, from `at`: its paragraphs from here on are a list of their own, with
    /// the same levels. `None` goes on from the list before instead.
    pub fn restart_list(&mut self, at: Option<u32>) -> bool {
        let Some((num, level)) = self.caret_list() else { return false };
        let caret = self.sel.ordered().0.path.clone();
        let blocks = self.blocks(StoryId::Body);
        let in_list = |path: &Path| {
            let p = pos::para(blocks, path)?;
            crate::list_of(&self.doc, p).filter(|(n, _)| n != "0")
        };
        let mut rest = Vec::new();
        let mut next = Some(caret.clone());
        while let Some(path) = next {
            next = pos::next_para(blocks, &path);
            if let Some((_, level)) = in_list(&path).filter(|(n, _)| *n == num) {
                rest.push((path, level));
            }
        }
        let to = match at {
            Some(at) => {
                let Some((mut list, _)) = self.list_markup(&num) else { return false };
                let Some(xml) = word(&self.doc).and_then(|w| w.numbering_xml.as_ref()) else { return false };
                let id = crate::numbering::free_id(&xml.root, "num", "numId", self.first_id()).to_string();
                list.set_attr(ns::W, "numId", &id);
                let i = level as usize;
                // The levels above go on as they were, though they started somewhere themselves.
                for own in list.elements_mut().filter(|e| (0..i).any(|above| at_level(e, above))) {
                    own.clear(ns::W, &["startOverride"]);
                }
                list.children.retain(|n| !matches!(n, Node::Element(e) if e.is(ns::W, "lvlOverride") && e.elements().next().is_none()));
                if list.elements().all(|e| !at_level(e, i)) {
                    list.push(Element::new(ns::W, "lvlOverride").with_attr(ns::W, "ilvl", i.to_string()));
                }
                if let Some(own) = list.elements_mut().find(|e| at_level(e, i)) {
                    own.place(w("startOverride", &at.min(32_767).to_string()), OVERRIDE);
                }
                self.add_numbering(list);
                id
            }
            None => {
                // The nearest one before it that's numbered the same way, or else that's numbered or not as it is.
                let numbering = word(&self.doc).map(|w| &w.numbering);
                let format = |n: &str| numbering.and_then(|x| x.levels(n)).and_then(|l| l.first()).map(|l| l.format == "bullet");
                let same = |n: &str| numbering.is_some_and(|x| x.nums.get(n).map(|a| &a.0) == x.nums.get(&num).map(|a| &a.0));
                let (mut near, mut before) = (None, pos::prev_para(blocks, &caret));
                while let Some(path) = before {
                    before = pos::prev_para(blocks, &path);
                    let Some((n, _)) = in_list(&path).filter(|(n, _)| *n != num && format(n) == format(&num)) else { continue };
                    if same(&n) {
                        near = Some(n);
                        break;
                    }
                    near = near.or(Some(n));
                }
                let Some(near) = near else { return false };
                near
            }
        };
        self.begin_group();
        for (path, level) in rest {
            self.set_list_at(&path, Some((&to, level)));
        }
        self.end_group();
        self.stale = true;
        true
    }

    /// Adds a list or a picture for bullets, here and in the other copies.
    fn add_numbering(&mut self, el: Element) {
        self.shared_extra(serde_json::json!({ "numbering": el.to_xml_string() }));
        crate::add_numbering(&mut self.doc, el);
        self.reread_extras();
        self.story_cache.clear();
    }

    /// Adds a picture for bullets, and returns its id for [`LevelDraft::picture`].
    pub fn add_bullet_picture(&mut self, bytes: Vec<u8>, kind: &str) -> Option<String> {
        if self.refused_here() {
            return None;
        }
        let ext = office_core::opc::content_types::types::extension_for(kind)?;
        self.doc.package.as_ref()?;
        // The same in every copy that has the picture.
        let name = format!("media/bullet{}.{ext}", office_engine::collab::fingerprint(&serde_json::json!(bytes.as_slice())));
        let part = crate::numbering_part(&self.doc);
        let whole = office_core::opc::names::resolve(&part, &name);
        let there = self.extras.bullets.iter().find(|(_, (media, _))| *media == whole).map(|(id, _)| id.clone());
        if there.is_some() {
            return there;
        }
        let size = super::commands::image_size(&bytes).filter(|s| s.0 > 0 && s.1 > 0).unwrap_or((1, 1));
        self.put_part(&whole, &bytes, kind);
        self.add_media(kind, bytes);
        let root = word(&self.doc).and_then(|w| w.numbering_xml.as_ref()).map(|x| &x.root);
        let none = Element::new(ns::W, "numbering");
        let id = crate::numbering::free_id(root.unwrap_or(&none), "numPicBullet", "numPicBulletId", self.first_id()).to_string();
        let rel = office_core::opc::rels::Relationship {
            id: format!("rIdBullet{id}"),
            rel_type: format!("{}/{}", ns::R, office_core::opc::rels::kind::IMAGE),
            target: name,
            external: false,
        };
        self.share_relation(&part, &rel);
        // 9 points high, as Word makes one. It grows with the text.
        let width = (9.0 * f64::from(size.0) / f64::from(size.1)).clamp(1.0, 180.0).round();
        let shape = Element::new(ns::VML, "shape").with_attr("", "style", format!("width:{width}pt;height:9pt"));
        let shape = shape.with_child(Element::new(ns::VML, "imagedata").with_attr(ns::R, "id", &rel.id));
        self.relate(&part, rel);
        let bullet = Element::new(ns::W, "numPicBullet").with_attr(ns::W, "numPicBulletId", &id);
        self.add_numbering(bullet.with_child(Element::new(ns::W, "pict").with_child(shape)));
        Some(id)
    }

    /// Puts a style in the list its paragraphs were in on their own, or out of one.
    pub(super) fn style_takes_list(&mut self, id: &str, (num, level): (String, u8)) {
        let mut out = LevelDraft::default();
        if num == "0" {
            let base = word(&self.doc).and_then(|w| w.styles.get(id)?.based_on.clone()).unwrap_or_default();
            let inherits =
                word(&self.doc).is_some_and(|w| w.styles.chain(&base).iter().any(|s| s.num_id.as_deref().is_some_and(|n| n != "0")));
            self.unlink_styles(&[id], &[]);
            return self.number_style(id, if inherits { "0" } else { "" }, None);
        }
        let taken = word(&self.doc).and_then(|w| w.numbering.levels(&num)?.get(level as usize)?.paragraph_style.clone());
        if taken.is_some_and(|t| t != id) {
            // The level is another style's, which stays there.
            return self.number_style(id, &num, Some(level as usize));
        }
        out.style = Some(id.to_string());
        let mut levels = vec![LevelDraft::default(); level as usize];
        levels.push(out);
        self.change_list(&num, &levels);
    }

    fn change_list(&mut self, num: &str, levels: &[LevelDraft]) {
        let Some((mut list, mut abs)) = self.list_markup(num) else { return };
        let was = word(&self.doc).and_then(|w| w.numbering.levels(num)).map(<[_]>::to_vec).unwrap_or_default();
        let mut links = Vec::new();
        for (i, set) in levels.iter().enumerate().take(9) {
            if *set == LevelDraft::default() {
                continue;
            }
            let own = list.elements_mut().find(|e| at_level(e, i));
            let mut set = set.clone();
            if let Some(own) = own {
                // A list that starts elsewhere than its definition says so itself.
                let own_start = own.child_mut(ns::W, "startOverride").zip(set.start).map(|(el, n)| {
                    el.set_attr(ns::W, "val", n.min(32_767).to_string());
                });
                if let Some(lvl) = own.child_mut(ns::W, "lvl") {
                    change(lvl, &set);
                    set = LevelDraft { style: set.style, ..LevelDraft::default() };
                } else if own_start.is_some() {
                    set.start = None;
                }
            }
            if abs.elements().all(|e| !at_level(e, i)) {
                // Word starts one that doesn't say at 0.
                let new = Element::new(ns::W, "lvl").with_attr(ns::W, "ilvl", i.to_string());
                let new = new.with_child(w("start", "1")).with_child(w("numFmt", "decimal"));
                abs.push(new.with_child(w("lvlText", &format!("%{}.", i + 1))).with_child(w("lvlJc", "left")));
            }
            // It has levels of its own now, whatever style it named for them.
            abs.clear(ns::W, &["numStyleLink"]);
            // Word shows only the first level of one that says it has no more.
            if let Some(kind) = abs.child_mut(ns::W, "multiLevelType").filter(|k| i > 0 && val(k) == Some("singleLevel")) {
                kind.set_attr(ns::W, "val", "multilevel");
            }
            if let Some(lvl) = abs.elements_mut().find(|e| at_level(e, i)) {
                change(lvl, &set);
            }
            if let Some(style) = set.style {
                links.push((i, was.get(i).and_then(|l| l.paragraph_style.clone()).unwrap_or_default(), style));
            }
        }
        // A style is at one level of one list.
        let linked: Vec<&str> = links.iter().map(|(_, _, to)| to.as_str()).filter(|to| !to.is_empty()).collect();
        for lvl in abs.elements_mut().chain(list.elements_mut().flat_map(Element::elements_mut)) {
            let at = lvl.attr_ns(ns::W, "ilvl").and_then(|v| v.parse::<usize>().ok());
            let style = lvl.child(ns::W, "pStyle").and_then(val).unwrap_or_default();
            if linked.contains(&style) && !links.iter().any(|(i, _, to)| Some(*i) == at && to == style) {
                lvl.clear(ns::W, &["pStyle"]);
            }
        }
        self.unlink_styles(&linked, &[&abs, &list]);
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

    /// Takes styles off the levels they're linked to, in every list and definition but those in `keep`.
    pub(super) fn unlink_styles(&mut self, ids: &[&str], keep: &[&Element]) {
        let Some(xml) = word(&self.doc).and_then(|w| w.numbering_xml.as_ref()) else { return };
        let keep: Vec<_> = keep.iter().map(|e| list_step_id(e)).collect();
        let mut to = Vec::new();
        for el in xml.root.elements().filter(|e| e.is(ns::W, "abstractNum") || e.is(ns::W, "num")) {
            let Some(id) = list_step_id(el).filter(|id| !keep.contains(&Some(id.clone()))) else { continue };
            let mut el = el.clone();
            if unlink(&mut el, ids) {
                to.push((id, el));
            }
        }
        for (id, el) in to {
            self.change_style(&id, Some(el));
        }
    }

    /// Puts the paragraphs of a style in a list, or takes them out of it: with no list, out of any, and with 0,
    /// out of the one the style it's based on has.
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
            None if num == "0" => ppr.place(Element::new(ns::W, "numPr").with_child(w("numId", "0")), PPR),
            None if num.is_empty() || ppr.path(ns::W, &["numPr", "numId"]).and_then(val) == Some(num) => ppr.clear(ns::W, &["numPr"]),
            None => return,
        }
        crate::styles::place(&mut el, ppr);
        self.change_style(id, Some(el));
    }
}
