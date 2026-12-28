//! Table styles: how one has each part of a table look, making and changing them, and putting tables in them.
//! Like `style_make`, the code loads on demand, and a style's change is the same step ([`StyleStep`](super::style_edit::StyleStep)).

use std::collections::BTreeMap;

use office_core::drawing::Theme;
use office_core::formats::docx::{patch_para_props, read_para_props, read_run_props, val, RPR};
use office_core::model::{Block, Origin, ParaProps, Table};
use office_core::xml::{ns, Element, Node};
use office_engine::edit;
use office_engine::pos::Path;
use serde::{Deserialize, Serialize};

use super::commands::align_from;
use super::extras::valign;
use super::para_make::{color_side, fill, side_color, Side};
use super::resolve::{put_color, say_color, table_flags, FILL, INK};
use super::style_make::new_id;
use super::table_looks::{id_of, is_table, names, style as words_own};
use super::WordView;
use crate::styles::{place, plain, CELL, CELL_SIDES, PART, STYLE, TABLE, TABLE_SIDES};
use crate::{style_markup, word, StyleKind};

/// The parts of a table a style has a look for, from the whole of it to its corners, over each other in turn.
const PARTS: [&str; 13] = [
    "wholeTable",
    "band1Vert",
    "band2Vert",
    "band1Horz",
    "band2Horz",
    "firstCol",
    "lastCol",
    "firstRow",
    "lastRow",
    "nwCell",
    "neCell",
    "swCell",
    "seCell",
];
const SIDES: [&str; 6] = ["top", "left", "bottom", "right", "insideH", "insideV"];

/// How a part of a table looks, or what to change of it. `None` is what the style doesn't say.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PartDraft {
    /// `RRGGBB`, or `""` for none.
    pub fill: Option<String>,
    /// The sides with a line, or the sides to change: `insideH` and `insideV` too.
    pub borders: Option<Vec<Side>>,
    pub font: Option<String>,
    /// Half-points.
    pub size: Option<u32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    /// `RRGGBB`, or `""` for the text's own.
    pub color: Option<String>,
    pub align: Option<String>,
    /// 0, 1 or 2 from the top.
    pub valign: Option<u8>,
}

/// What to make of a table style: the one called `id`, or a new one that starts from the caret's table.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TableStyleDraft {
    pub id: Option<String>,
    pub name: Option<String>,
    pub parts: BTreeMap<String, PartDraft>,
    pub delete: bool,
}

/// A table style as a dialog and a menu show it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableStyleInfo {
    pub id: String,
    pub name: String,
    /// Made by someone, so it can be renamed and deleted.
    pub custom: bool,
    /// Whether it's in the document, or one of Word's that isn't yet.
    pub used: bool,
    pub parts: BTreeMap<String, PartDraft>,
}

fn w(name: &str, v: &str) -> Element {
    Element::new(ns::W, name).with_attr(ns::W, "val", v)
}

/// A border by its side, which the strict format calls the start and end.
fn side<'a>(all: &'a Element, name: &str) -> Option<&'a Element> {
    let strict = match name {
        "left" => "start",
        "right" => "end",
        name => name,
    };
    all.child(ns::W, name).or_else(|| all.child(ns::W, strict))
}

/// The borders in a `w:tblBorders` or `w:tcBorders`, over the ones in `under`.
fn lay_borders(under: &mut Option<Vec<Side>>, el: Option<&Element>) {
    let Some(el) = el else { return };
    let sides = under.get_or_insert_default();
    for name in SIDES {
        let Some(b) = side(el, name) else { continue };
        sides.retain(|s| s.side != name);
        let line = val(b).unwrap_or("single");
        let size = b.attr_ns(ns::W, "sz").and_then(|v| v.parse().ok()).unwrap_or(4);
        let color = side_color(b);
        // A side a part turns off is said too, as the whole table may have it.
        let line = if line == "nil" { "none" } else { line };
        sides.push(Side { side: name.into(), line: line.into(), size, color, space: None });
    }
}

/// Lays what `el`, a style or one of its parts, says over what's under it.
fn lay(under: &mut PartDraft, el: &Element, theme: &Theme) {
    if let Some(run) = el.child(ns::W, "rPr").map(read_run_props) {
        under.font = run.font.or(under.font.take());
        under.size = run.size.map(|s| s.half_points()).or(under.size);
        under.bold = run.bold.or(under.bold);
        under.italic = run.italic.or(under.italic);
        under.color = run.color.map(|c| say_color(Some(theme), &c)).or(under.color.take());
    }
    if let Some(align) = el.child(ns::W, "pPr").map(read_para_props).and_then(|p| p.align) {
        use office_core::model::Align::*;
        let name = match align {
            Center => "center",
            Right => "right",
            Justify | Distribute => "justify",
            _ => "left",
        };
        under.align = Some(name.into());
    }
    let (tbl, tc) = (el.child(ns::W, "tblPr"), el.child(ns::W, "tcPr"));
    lay_borders(&mut under.borders, tbl.and_then(|t| t.child(ns::W, "tblBorders")));
    lay_borders(&mut under.borders, tc.and_then(|t| t.child(ns::W, "tcBorders")));
    for shd in [tbl, tc].into_iter().flatten().filter_map(|p| p.child(ns::W, "shd")) {
        under.fill = Some(fill(shd, Some(theme)));
    }
    under.valign = valign(tc).or(under.valign);
}

/// Changes a style, or one of its parts, as `set` says. The whole table's borders are the table's, and a part's its cells'.
fn change(el: &mut Element, set: &PartDraft, whole: bool) {
    let own = |el: &Element, name: &str| el.child(ns::W, name).cloned().unwrap_or_else(|| Element::new(ns::W, name));
    let mut rpr = own(el, "rPr");
    if let Some(font) = &set.font {
        rpr.clear(ns::W, &["rFonts"]);
        if !font.is_empty() {
            rpr.place(["ascii", "hAnsi", "cs"].iter().fold(Element::new(ns::W, "rFonts"), |f, k| f.with_attr(ns::W, k, font)), RPR);
        }
    }
    if let Some(size) = set.size {
        rpr.clear(ns::W, &["sz", "szCs"]);
        for name in ["sz", "szCs"].iter().filter(|_| size > 0) {
            rpr.place(w(name, &size.clamp(2, 3276).to_string()), RPR);
        }
    }
    for (names, on) in [(["b", "bCs"], set.bold), (["i", "iCs"], set.italic)] {
        for name in names.iter().filter(|_| on.is_some()) {
            rpr.place(if on == Some(true) { Element::new(ns::W, name) } else { w(name, "0") }, RPR);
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
    let mut ppr = own(el, "pPr");
    if let Some(align) = &set.align {
        let mut props: ParaProps = read_para_props(&ppr);
        props.align = Some(align_from(align, false));
        patch_para_props(&props, &mut ppr);
    }
    let (mut tbl, mut tc) = (own(el, "tblPr"), own(el, "tcPr"));
    if let Some(sides) = &set.borders {
        let (holder, name, order, own_order) =
            if whole { (&mut tbl, "tblBorders", TABLE_SIDES, TABLE) } else { (&mut tc, "tcBorders", CELL_SIDES, CELL) };
        let mut all = holder.child(ns::W, name).cloned().unwrap_or_else(|| Element::new(ns::W, name));
        for s in sides.iter().filter(|s| SIDES.contains(&s.side.as_str())) {
            let was = side(&all, &s.side).cloned();
            all.clear(ns::W, &[s.side.as_str()]);
            match s.side.as_str() {
                "left" => all.clear(ns::W, &["start"]),
                "right" => all.clear(ns::W, &["end"]),
                _ => {}
            }
            let off = matches!(s.line.as_str(), "none" | "nil");
            // One that isn't said at all is as the whole table has it.
            if s.line.is_empty() {
                continue;
            }
            let mut line = w(&s.side, if off { "nil" } else { &s.line });
            if !off {
                line = line.with_attr(ns::W, "sz", s.size.clamp(2, 96).to_string()).with_attr(ns::W, "space", "0");
                color_side(&mut line, &s.color, was.as_ref());
            }
            all.place(line, order);
        }
        if all.elements().next().is_some() {
            holder.place(all, own_order);
        } else {
            holder.clear(ns::W, &[name]);
        }
    }
    if let Some(color) = &set.fill {
        tbl.clear(ns::W, &["shd"]);
        tc.clear(ns::W, &["shd"]);
        // None is said too, as what's under it may have one.
        let color = if color.is_empty() { "auto" } else { color };
        let mut shd = w("shd", "clear").with_attr(ns::W, "color", "auto");
        put_color(&mut shd, "fill", FILL, color);
        tc.place(shd, CELL);
    }
    if let Some(v) = set.valign {
        tc.place(w("vAlign", ["top", "center", "bottom"][v.min(2) as usize]), CELL);
    }
    for (child, always) in [(ppr, false), (rpr, false), (tbl, el.child(ns::W, "tblPr").is_some()), (tc, el.child(ns::W, "tcPr").is_some())]
    {
        if child.elements().next().is_some() || always {
            if whole {
                el.place(child, STYLE);
            } else {
                el.place(child, PART);
            }
        } else {
            el.clear(ns::W, &[child.local.as_str()]);
        }
    }
}

impl WordView {
    /// A table style's markup: the document's, or one of Word's own that isn't in it yet.
    fn table_style_markup(&self, id: &str) -> Option<Element> {
        let own = || {
            let base = word(&self.doc)?.styles.default_of(StyleKind::Table).map(|s| s.id.as_str());
            let name = names().into_iter().find(|n| id_of(n) == id)?;
            words_own(&name, &self.theme(), base)
        };
        style_markup(&self.doc, id)
            .map(|(_, el)| el)
            .filter(is_table)
            .or_else(own)
            .or_else(|| crate::styles::builtin(id).map(plain).filter(is_table))
    }

    /// A style, and the ones it's based on in turn.
    fn table_chain(&self, el: &Element) -> Vec<Element> {
        let mut chain = vec![el.clone()];
        while let Some(base) = chain.last().and_then(|e| super::style_edit::base_of(e)).filter(|_| chain.len() < 20) {
            let Some((_, base)) = style_markup(&self.doc, base) else { break };
            chain.push(base);
        }
        chain
    }

    fn info_of(&self, el: &Element, used: bool) -> Option<TableStyleInfo> {
        let theme = self.theme();
        let mut parts: BTreeMap<String, PartDraft> = BTreeMap::new();
        for s in self.table_chain(el).iter().rev() {
            lay(parts.entry("wholeTable".into()).or_default(), s, &theme);
            for part in s.children_named(ns::W, "tblStylePr") {
                let Some(kind) = part.attr_ns(ns::W, "type").filter(|k| PARTS.contains(k)) else { continue };
                lay(parts.entry(kind.into()).or_default(), part, &theme);
            }
        }
        let name = el.child(ns::W, "name").and_then(val).unwrap_or_default();
        Some(TableStyleInfo {
            id: el.attr_ns(ns::W, "styleId")?.to_string(),
            name: super::state::display_name(name),
            custom: el.attr_ns(ns::W, "customStyle").is_some(),
            used,
            parts,
        })
    }

    /// The document's table styles, then Word's others.
    pub fn table_styles(&self) -> Vec<TableStyleInfo> {
        let Some(w) = word(&self.doc) else { return Vec::new() };
        let own = w.styles.styles.iter().filter(|s| s.kind == StyleKind::Table && !s.default && !s.hidden);
        let mut out: Vec<TableStyleInfo> = own.filter_map(|s| self.info_of(&style_markup(&self.doc, &s.id)?.1, true)).collect();
        let base = w.styles.default_of(StyleKind::Table).map(|s| s.id.as_str());
        let theme = self.theme();
        let grid = crate::styles::builtin("TableGrid").map(plain).into_iter();
        for el in grid.chain(names().iter().filter_map(|n| words_own(n, &theme, base))) {
            let there = |i: &TableStyleInfo| el.attr_ns(ns::W, "styleId") == Some(&i.id);
            if !out.iter().any(there) {
                out.extend(self.info_of(&el, false));
            }
        }
        out
    }

    /// The style `draft` makes.
    fn drafted_table(&self, draft: &TableStyleDraft) -> Option<Element> {
        let mut el = match &draft.id {
            Some(id) => self.table_style_markup(id)?,
            None => {
                let styles = &word(&self.doc)?.styles;
                let table = self.table_at_caret().map(|(_, _, _, t)| t);
                let base = table.and_then(|t| t.style.as_deref()).filter(|id| styles.get(id).is_some());
                let base = base.or_else(|| styles.default_of(StyleKind::Table).map(|s| s.id.as_str()));
                let mut el = Element::new(ns::W, "style").with_attr(ns::W, "type", "table").with_attr(ns::W, "customStyle", "1");
                el.set_attr(ns::W, "styleId", new_id(styles, draft.name.as_deref().unwrap_or("Table")));
                if let Some(base) = base {
                    place(&mut el, w("basedOn", base));
                }
                place(&mut el, w("uiPriority", "99"));
                let sizes =
                    Element::new(ns::W, "tblPr").with_child(w("tblStyleRowBandSize", "1")).with_child(w("tblStyleColBandSize", "1"));
                place(&mut el, sizes);
                // The table's own borders and shading are the style's now.
                let mut own = PartDraft::default();
                if let Some(t) = table.and_then(|t| t.origin.get()).and_then(|o| o.child(ns::W, "tblPr")) {
                    lay(&mut own, &Element::new(ns::W, "style").with_child(t.clone()), &self.theme());
                }
                change(&mut el, &own, true);
                el
            }
        };
        if let Some(name) = draft.name.as_ref().filter(|_| el.attr_ns(ns::W, "customStyle").is_some()) {
            place(&mut el, w("name", name.trim()));
        }
        for (kind, set) in draft.parts.iter().filter(|(k, _)| PARTS.contains(&k.as_str())) {
            let is = |n: &Node| matches!(n, Node::Element(e) if e.is(ns::W, "tblStylePr") && e.attr_ns(ns::W, "type") == Some(kind));
            let there = el.children.iter().position(is);
            if kind == "wholeTable" {
                change(&mut el, set, true);
                // Some files say the same again as a part, which goes over it, from the styles it's based on too.
                if there.is_none() && !self.table_chain(&el).iter().any(|s| s.children.iter().any(is)) {
                    continue;
                }
            }
            let at = there.unwrap_or_else(|| {
                el.push(Element::new(ns::W, "tblStylePr").with_attr(ns::W, "type", kind));
                el.children.len() - 1
            });
            if let Node::Element(part) = &mut el.children[at] {
                change(part, set, false);
            }
        }
        Some(el)
    }

    /// What the style `draft` makes would be like, or with neither an id nor a table, a new one.
    pub fn table_style_info(&self, draft: &TableStyleDraft) -> Option<TableStyleInfo> {
        self.info_of(&self.drafted_table(draft)?, true)
    }

    /// Makes, changes or deletes a table style. A new one goes on the caret's table. Returns its id, or why not:
    /// `name`, when it can't be called that, or `missing`.
    pub fn save_table_style(&mut self, draft: &TableStyleDraft) -> Result<String, &'static str> {
        if let Some(id) = draft.id.as_ref().filter(|_| draft.delete) {
            return self.delete_table_style(id).map(|()| id.clone());
        }
        let custom = draft.id.as_ref().is_none_or(|id| word(&self.doc).and_then(|w| w.styles.get(id)).is_some_and(|s| s.custom));
        if custom
            && (draft.id.is_none() || draft.name.is_some())
            && !self.can_be_called(draft.name.as_deref().unwrap_or(""), draft.id.as_deref())
        {
            return Err("name");
        }
        let el = self.drafted_table(draft).ok_or("missing")?;
        let id = el.attr_ns(ns::W, "styleId").ok_or("missing")?.to_string();
        self.begin_group();
        self.change_style(&id, Some(el));
        if draft.id.is_none() {
            self.set_table_style(&id);
        }
        self.end_group();
        Ok(id)
    }

    /// Tables in the style go in the one it's based on, and the styles based on it are based on that.
    fn delete_table_style(&mut self, id: &str) -> Result<(), &'static str> {
        let styles = word(&self.doc).map(|w| w.styles.clone()).ok_or("missing")?;
        let style = styles.get(id).filter(|s| s.custom && s.kind == StyleKind::Table).ok_or("missing")?;
        let base = style.based_on.clone();
        fn retarget(b: &mut Block, id: &str, base: &Option<String>) {
            let Block::Table(t) = b else { return };
            if t.style.as_deref() == Some(id) {
                t.style.clone_from(base);
            }
            t.rows.iter_mut().flat_map(|r| &mut r.cells).flat_map(|c| &mut c.blocks).for_each(|b| retarget(b, id, base));
        }
        self.begin_group();
        for story in self.stories().collect::<Vec<_>>() {
            let mut splices = Vec::new();
            for i in 0..self.blocks(story).len() {
                let was = &self.blocks(story)[i];
                if super::style_edit::uses(std::slice::from_ref(was), id) == 0 {
                    continue;
                }
                let mut to = was.clone();
                retarget(&mut to, id, &base);
                splices.push(edit::replace(self.blocks_mut(story), &[], i as u32, 1, vec![to]));
            }
            if !splices.is_empty() {
                let here = (self.story, self.sel.clone());
                self.record_as(story, splices, here, None);
            }
        }
        for s in styles.styles.iter().filter(|s| s.based_on.as_deref() == Some(id)) {
            let Some((_, mut el)) = style_markup(&self.doc, &s.id) else { continue };
            el.clear(ns::W, &["basedOn"]);
            if let Some(base) = &base {
                place(&mut el, w("basedOn", base));
            }
            self.change_style(&s.id, Some(el));
        }
        self.change_style(id, None);
        self.end_group();
        Ok(())
    }

    /// Puts the caret's table in a style, which its own borders and shading make way for.
    pub fn set_table_style(&mut self, id: &str) -> bool {
        let Some((path, row, col, t)) = self.table_at_caret() else { return false };
        let mut to = t.clone();
        let there = word(&self.doc).is_some_and(|w| w.styles.get(id).is_some());
        let made = if there { None } else { self.table_style_markup(id) };
        if !there && made.is_none() {
            return false;
        }
        to.style = Some(id.to_string());
        let mut root = to.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "tbl"));
        root.child_or_insert(ns::W, "tblPr").clear(ns::W, &["tblBorders", "shd"]);
        to.origin = Origin::new(root);
        for cell in to.rows.iter_mut().flat_map(|r| &mut r.cells) {
            cell.fill = None;
            if let Some(mut own) = cell.origin.get().cloned() {
                if let Some(tc) = own.child_mut(ns::W, "tcPr") {
                    tc.clear(ns::W, &["tcBorders", "shd"]);
                }
                cell.origin = Origin::new(own);
            }
        }
        self.begin_group();
        if made.is_some() {
            self.change_style(id, made);
        }
        self.put_dressed(path, to, (row as usize, col as usize));
        self.end_group();
        true
    }

    /// Turns the look of one part of the caret's table on or off: `firstRow`, `lastRow`, `firstColumn`, `lastColumn`,
    /// `bandedRows` or `bandedColumns`.
    pub fn set_table_flag(&mut self, name: &str, on: bool) -> bool {
        let Some((path, row, col, t)) = self.table_at_caret() else { return false };
        let mut flags = table_flags(t);
        let Some(flag) = flags.iter_mut().find(|(n, _)| *n == name) else { return false };
        flag.1 = on;
        let mut to = t.clone();
        let mut root = to.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "tbl"));
        // As Word writes it, once as one number and once by name. The bands are said the other way round.
        let bits = [0x20u32, 0x40, 0x80, 0x100, 0x200, 0x400];
        let said = |i: usize, on: bool| if i < 4 { on } else { !on };
        let sum: u32 = flags.iter().enumerate().filter(|(i, f)| said(*i, f.1)).map(|(i, _)| bits[i]).sum();
        let mut look = w("tblLook", &format!("{sum:04X}"));
        for (i, attr) in ["firstRow", "lastRow", "firstColumn", "lastColumn", "noHBand", "noVBand"].iter().enumerate() {
            look.set_attr(ns::W, attr, if said(i, flags[i].1) { "1" } else { "0" });
        }
        root.child_or_insert(ns::W, "tblPr").place(look, TABLE);
        to.origin = Origin::new(root);
        self.put_dressed(path, to, (row as usize, col as usize));
        true
    }

    /// Puts a table with another look in place of the one at `path`, marked as changed when changes are tracked.
    fn put_dressed(&mut self, path: Path, mut t: Table, caret: (usize, usize)) {
        let was = self.table_at_caret().map(|(_, _, _, t)| t.clone());
        if let Some(was) = was.filter(|_| self.tracking()) {
            self.mark_table(&was, &mut t);
        }
        self.replace_table(path, t, caret, true);
    }
}
