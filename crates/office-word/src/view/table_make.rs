//! Table styles: how one has each part of a table look, and putting tables in them.
//! Like `style_make`, the code loads on demand, and a style's change is the same step ([`StyleStep`](super::style_edit::StyleStep)).

use std::collections::BTreeMap;

use office_core::drawing::Theme;
use office_core::formats::docx::{read_para_props, read_run_props, val};
use office_core::model::{Origin, Table};
use office_core::xml::{ns, Element};
use office_engine::pos::Path;
use serde::{Deserialize, Serialize};

use super::extras::valign;
use super::para_make::{fill, side_color, Side};
use super::resolve::{say_color, table_flags};
use super::table_looks::{id_of, is_table, names, style as words_own};
use super::WordView;
use crate::styles::{plain, TABLE};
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

/// How a part of a table looks. `None` is what the style doesn't say.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PartDraft {
    /// `RRGGBB`, or `""` for none.
    pub fill: Option<String>,
    /// The sides with a line: `insideH` and `insideV` too.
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

/// A table style as the inspector shows it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableStyleInfo {
    pub id: String,
    pub name: String,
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
        Some(TableStyleInfo { id: el.attr_ns(ns::W, "styleId")?.to_string(), name: super::state::display_name(name), used, parts })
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
