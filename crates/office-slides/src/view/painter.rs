//! The format painter: how the selected shape or text looks, and others made to look like it.
//!
//! What's copied is markup, so a property goes along whether or not the model reads it: a shape's
//! `p:spPr` without its place and outline, its `p:style`, and its text's `a:rPr` and `a:pPr`. As in
//! Word (`office-word/src/view/painter.rs`), part of a paragraph copies how its text looks, and a
//! caret or whole paragraphs the paragraph's formatting too.

use office_core::drawing::shape::SP_PR;
use office_core::drawing::{Color, ShapeProps};
use office_core::formats::common::names_parts;
use office_core::formats::dml::{patch_para_props, patch_run_props, read_para_props, read_run_props, PPR, RPR};
use office_core::formats::pptx::TC_PR;
use office_core::model::{Block, Cell, Frame, FrameContent, Origin, Paragraph, Row, Run, Slide, Table};
use office_core::units::parse_bool;
use office_core::xml::{ns, Element, Node};
use office_engine::painter::{keep, read, settle, Kind};
use office_engine::para;
use office_engine::pos::{self, Path, Pos};
use office_engine::text as run_text;
use serde_json::{json, Value};

use super::commands::{frame_blocks, with_frame_blocks};
use super::placeholder::merged;
use super::table_style;
use super::text::{self, Paint, LVL_NAMES};
use super::SlidesView;

/// What a run keeps: its links, its language and what a spelling checker left.
const RUN_KEEPS: &[&str] = &["hlinkClick", "hlinkMouseOver", "extLst"];
const RUN_ATTRS: &[&str] = &["lang", "altLang", "dirty", "err", "noProof", "normalizeH", "kumimoji", "smtClean", "smtId", "bmk"];
/// What makes a paragraph part of a list, which the text of a whole shape keeps.
const LIST: &[&str] =
    &["buClrTx", "buClr", "buSzTx", "buSzPct", "buSzPts", "buFontTx", "buFont", "buNone", "buAutoNum", "buChar", "buBlip"];
const LIST_ATTRS: &[&str] = &["lvl", "marL", "indent"];
/// A shape's place and outline are its own.
const SHAPE_KEEPS: &[&str] = &["xfrm", "custGeom", "prstGeom", "extLst"];
/// What a line or a picture has of a shape's look.
const OUTLINE: &[&str] = &["ln", "effectLst", "effectDag"];
const SHAPE: &[&[&str]] = &[&["nvSpPr", "nvCxnSpPr", "nvPicPr"], &["blipFill"], &["spPr"], &["style"], &["txBody"], &["extLst"]];

const RUN: Kind = Kind {
    order: RPR,
    off_attr: |name| {
        Some(match name {
            "b" | "i" | "baseline" | "spc" | "kern" => "0",
            "u" | "cap" => "none",
            "strike" => "noStrike",
            "sz" => "1800",
            _ => return None,
        })
    },
    off_child: |name| {
        let el = |name: &str| Element::new(ns::A, name);
        let font = |name: &str, theme: &str| el(name).with_attr("", "typeface", theme);
        Some(match name {
            "ln" => el("ln").with_child(el("noFill")),
            "effectLst" | "effectDag" => el("effectLst"),
            "latin" => font("latin", "+mn-lt"),
            "ea" => font("ea", "+mn-ea"),
            "cs" => font("cs", "+mn-cs"),
            "noFill" | "solidFill" | "gradFill" | "blipFill" | "pattFill" | "grpFill" => plain_ink(),
            _ => return None,
        })
    },
};

const PARA: Kind = Kind {
    order: PPR,
    off_attr: |name| {
        Some(match name {
            "marL" | "marR" | "indent" | "rtl" => "0",
            "algn" => "l",
            _ => return None,
        })
    },
    off_child: |name| {
        let el = |name: &str| Element::new(ns::A, name);
        let with = |name: &str, unit: &str, v: &str| el(name).with_child(el(unit).with_attr("", "val", v));
        Some(match name {
            "lnSpc" => with("lnSpc", "spcPct", "100000"),
            "spcBef" | "spcAft" => with(name, "spcPts", "0"),
            "buClr" => el("buClrTx"),
            "buSzPct" | "buSzPts" => el("buSzTx"),
            "buFont" => el("buFontTx"),
            "buAutoNum" | "buChar" | "buBlip" => el("buNone"),
            "tabLst" => el("tabLst"),
            _ => return None,
        })
    },
};

/// What a cell keeps.
const CELL_KEEPS: &[&str] = &["headers", "extLst"];

const CELL: Kind = Kind {
    order: TC_PR,
    off_attr: |_| None,
    off_child: |name| {
        let none = Element::new(ns::A, "noFill");
        Some(match name {
            "cell3D" => return None,
            ln if ln.starts_with("ln") => Element::new(ns::A, ln).with_child(none),
            _ => none,
        })
    },
};

fn plain_ink() -> Element {
    Element::new(ns::A, "solidFill").with_child(Color::scheme("tx1").to_drawingml())
}

/// How text looks: the run's `a:rPr`, one with everything it inherits, and when the paragraph's
/// formatting goes along, its `a:pPr` and one with what that inherits.
struct Ink {
    run: Element,
    under: Element,
    para: Option<(Element, Element)>,
}

/// How far a look goes in a paragraph.
#[derive(Copy, Clone, PartialEq)]
enum Reach {
    /// The text between two offsets.
    Text(u32, u32),
    /// That and the paragraph.
    Para(u32, u32),
    /// A paragraph of a whole shape, which stays in its list.
    Shape,
}

fn drop_attrs(el: &mut Element, names: &[&str]) {
    for name in names {
        el.remove_attr("", name);
    }
}

/// `el` with the attributes `names` as `from` has them.
fn keep_attrs(el: &mut Element, from: &Element, names: &[&str]) {
    drop_attrs(el, names);
    for name in names {
        if let Some(v) = from.attr(name) {
            el.set_attr("", name, v);
        }
    }
}

/// Takes away the children that name pictures or other parts, which another deck doesn't have.
fn drop_parts(el: &mut Element) {
    el.children.retain(|n| !matches!(n, Node::Element(e) if names_parts(e)));
}

fn is_fill(e: &Element) -> bool {
    SP_PR[2].contains(&e.local.as_str())
}

impl SlidesView {
    /// What text in a frame gets from what's around it: the `a:rPr` and `a:pPr` of its layout, its
    /// master, its shape's style, or its table's.
    fn under(&self, slide: &Slide, f: &Frame, p: &Paragraph, cell: Option<(u32, u32)>) -> (Element, Element) {
        let name = LVL_NAMES[usize::from(p.props.level.unwrap_or(0)).min(8)];
        let c = text::cascade(&self.doc, &self.art, slide, f);
        let table = match &f.content {
            FrameContent::Table { table } => Some(table),
            _ => None,
        };
        let own_style = f.origin.get().and_then(|o| o.child(ns::P, "style"));
        let ink = own_style.or(c.styles.last().copied()).and_then(|s| s.child(ns::A, "fontRef")).and_then(Color::in_drawingml);
        let default = self.doc.origin.get().and_then(|o| o.child(ns::P, "defaultTextStyle"));
        let lists: Vec<&Element> = if table.is_some() { default.into_iter().collect() } else { c.lists };
        let mut para = Element::new(ns::A, "pPr");
        for (i, list) in lists.iter().enumerate() {
            para = merged("pPr", [Some(&para), list.child(ns::A, name)].into_iter().flatten(), PPR);
            // As `crate::resolve_with_templates` has it: a shape's style is nearer than the deck's default.
            if let (0, true, None, Some(run)) = (i, ink.is_some(), &f.placeholder, para.child_mut(ns::A, "defRPr")) {
                run.clear(ns::A, RPR[1]);
            }
        }
        let own = p.origin.get().and_then(|o| o.path(ns::A, &["pPr", "defRPr"]));
        let mut run = merged("rPr", para.child(ns::A, "defRPr").into_iter().chain(own), RPR);
        para.clear(ns::A, &["defRPr", "extLst"]);
        drop_attrs(&mut para, &["lvl"]);
        if let (Some(table), Some((row, col))) = (table, cell) {
            let style = table_style::style_for(&self.tables, table);
            let part = table_style::text_for(table, style, row as usize, col as usize);
            if let Some(b) = part.bold {
                run.set_attr("", "b", if b { "1" } else { "0" });
            }
            if let Some(c) = part.color {
                run.place(Element::new(ns::A, "solidFill").with_child(c.to_drawingml()), RPR);
            }
        }
        if !run.elements().any(is_fill) {
            let ink = ink.map(|c| Element::new(ns::A, "solidFill").with_child(c.to_drawingml()));
            run.place(ink.unwrap_or_else(plain_ink), RPR);
        }
        if run.attr("sz").is_none() {
            run.set_attr("", "sz", "1800");
        }
        run.clear(ns::A, RUN_KEEPS);
        drop_attrs(&mut run, RUN_ATTRS);
        (run, para)
    }

    /// Where the selection in the text being edited starts and ends, without a paragraph it only
    /// touches the start of.
    fn text_reach(&self, blocks: &[Block]) -> Option<(Pos, Pos)> {
        let (from, mut to) = self.sel.editing.as_ref()?.sel.ordered();
        if from.path != to.path && to.offset == 0 {
            if let Some(path) = pos::prev_para(blocks, &to.path) {
                let end = pos::para(blocks, &path).map_or(0, run_text::len);
                to = Pos::new(path, end);
            }
        }
        Some((from, to))
    }

    /// A cell's own `a:tcPr`, and what it gets from its table's style.
    fn cell_look(&self, paint: &Paint, table: &Table, r: usize, c: usize) -> Option<Value> {
        let mut own = table_style::cell_markup(table.rows.get(r)?.cells.get(c)?);
        own.clear(ns::A, CELL_KEEPS);
        let under = table_style::inherited(paint, table, table_style::style_for(&self.tables, table), r, c);
        Some(json!({ "own": own.to_xml_string(), "under": under.to_xml_string() }))
    }

    /// How a whole table looks: its style, and each cell and the start of its text.
    fn table_look(&self, slide: &Slide, f: &Frame, table: &Table) -> Value {
        let paint = Paint::new(&self.doc, slide);
        let mut looks: Vec<Value> = Vec::new();
        let mut cells: Vec<Vec<usize>> = Vec::new();
        for (r, row) in table.rows.iter().enumerate() {
            cells.push(Vec::new());
            for (c, cell) in row.cells.iter().enumerate() {
                let Some(Block::Paragraph(p)) = cell.blocks.first() else { continue };
                let text = self.text_look(slide, f, p, 0, Some((r as u32, c as u32)), true);
                let look = json!({ "cell": self.cell_look(&paint, table, r, c), "text": text });
                let at = looks.iter().position(|l| *l == look).unwrap_or_else(|| {
                    looks.push(look);
                    looks.len() - 1
                });
                cells[r].push(at);
            }
        }
        let pr = table.origin.get().and_then(|o| o.child(ns::A, "tblPr")).map(Element::to_xml_string);
        json!({ "style": table.style, "props": pr, "looks": looks, "cells": cells })
    }

    /// How the selected shape, or the text being edited, looks (JSON), for
    /// [`SlidesView::paint_format`]. `None` when nothing's selected that has a look to copy.
    pub fn copy_format(&self) -> Option<String> {
        let active = self.sel.active;
        let slide = self.slide(active)?;
        let id = self.sel.editing.as_ref().map(|e| e.frame).or(self.sel.frames.first().copied())?;
        // What a placeholder inherits is written out in a copy of it.
        let mut top = self.copies(active, &[id]).pop()?;
        self.name_pictures_by_media(slide, &mut top);
        let f = first_look(&top)?;
        let look = if self.sel.editing.is_some() {
            let blocks = frame_blocks(f);
            let (from, to) = self.text_reach(&blocks)?;
            let caret = self.sel.editing.as_ref()?.sel.is_collapsed();
            let at = if from == to { from.offset } else { from.offset + 1 };
            let p = pos::para(&blocks, &from.path)?;
            let paras = caret || (from.offset == 0 && (from.path != to.path || to.offset == run_text::len(p)));
            let cell = match (&f.content, cell_of(&from.path)) {
                (FrameContent::Table { table }, Some((r, c))) if caret || whole_cells(&blocks, &from, &to) => {
                    self.cell_look(&Paint::new(&self.doc, slide), table, r as usize, c as usize)
                }
                _ => None,
            };
            json!({ "text": self.text_look(slide, f, p, at, cell_of(&from.path), paras), "cell": cell })
        } else {
            let first = match &f.content {
                FrameContent::Shape { text: Some(b), .. } => b.paragraphs.first().map(|p| (p, None)),
                FrameContent::Table { table } => table.rows.first().and_then(|r| r.cells.first()).and_then(|c| match c.blocks.first() {
                    Some(Block::Paragraph(p)) => Some((p, Some((0, 0)))),
                    _ => None,
                }),
                _ => None,
            };
            let text = first.map(|(p, cell)| self.text_look(slide, f, p, 0, cell, true));
            let shape = shape_look(f);
            if shape.is_none() && text.is_none() {
                return None;
            }
            let table = match &f.content {
                FrameContent::Table { table } => Some(self.table_look(slide, f, table)),
                _ => None,
            };
            let cell = table.as_ref().map(|t| t["looks"][0]["cell"].clone());
            json!({ "shape": shape, "text": text, "table": table, "cell": cell })
        };
        Some(look.to_string())
    }

    fn text_look(&self, slide: &Slide, f: &Frame, p: &Paragraph, at: u32, cell: Option<(u32, u32)>, paras: bool) -> Value {
        let mut run = match run_text::run_at(p, at) {
            Some(r) => run_markup(r),
            None => mark_markup(p),
        };
        if let Some(pending) = &self.pending {
            patch_run_props(pending, &mut run);
        }
        run.local = "rPr".into();
        run.clear(ns::A, RUN_KEEPS);
        drop_attrs(&mut run, RUN_ATTRS);
        let (under, para_under) = self.under(slide, f, p, cell);
        let para = paras.then(|| {
            let mut ppr = para_markup(p);
            ppr.clear(ns::A, &["defRPr", "extLst"]);
            ppr.to_xml_string()
        });
        json!({ "run": run.to_xml_string(), "under": under.to_xml_string(), "para": para, "paraUnder": para_under.to_xml_string() })
    }

    /// Makes the selected shapes, or the selected text or the word at the caret, look as copied, as
    /// one change. `elsewhere`: from another deck, whose pictures aren't in this one.
    pub fn paint_format(&mut self, look: &str, elsewhere: bool) -> bool {
        let Ok(look) = serde_json::from_str::<Value>(look) else { return false };
        let read = |xml: &Value| {
            let mut el = read(xml.as_str()?)?;
            if elsewhere {
                el.elements_mut().filter(|e| e.is(ns::A, "ln")).for_each(drop_parts);
                drop_parts(&mut el);
            }
            Some(el)
        };
        let read_ink = |text: &Value| {
            let para = read(&text["para"]).zip(read(&text["paraUnder"]));
            read(&text["run"]).zip(read(&text["under"])).map(|(run, under)| Ink { run, under, para })
        };
        let read_cell = |cell: &Value| read(&cell["own"]).zip(read(&cell["under"]));
        let (ink, cell, shape) = (read_ink(&look["text"]), read_cell(&look["cell"]), &look["shape"]);
        let table = (!look["table"].is_null()).then(|| TableLook {
            style: look["table"]["style"].as_str().map(str::to_string),
            props: read(&look["table"]["props"]).unwrap_or_else(|| Element::new(ns::A, "tblPr")),
            looks: look["table"]["looks"].as_array().into_iter().flatten().map(|l| (read_cell(&l["cell"]), read_ink(&l["text"]))).collect(),
            cells: serde_json::from_value(look["table"]["cells"].clone()).unwrap_or_default(),
        });
        let shape = read(&shape["props"]).map(|props| (props, read(&shape["style"]), shape["outline"] == true));
        let active = self.sel.active;
        let Some(slide) = self.slide(active) else { return false };
        let mut after = slide.clone();

        if let Some(e) = &self.sel.editing {
            let (Some(ink), Some(f)) = (&ink, after.frames.iter_mut().find(|f| f.id == e.frame)) else { return false };
            let was = f.clone();
            let blocks = frame_blocks(&was);
            let Some((from, to)) = self.text_reach(&blocks) else { return false };
            let caret = e.sel.is_collapsed();
            let mut pending = None;
            let in_cells = caret || whole_cells(&blocks, &from, &to);
            if let (Some(look), FrameContent::Table { table }, true) = (&cell, &mut f.content, in_cells) {
                let mut cells: Vec<(u32, u32)> = pos::paras_between(&blocks, &from.path, &to.path).iter().filter_map(cell_of).collect();
                cells.dedup();
                self.paint_cells(slide, table, &cells, look);
            }
            with_frame_blocks(f, |blocks| {
                for path in pos::paras_between(blocks, &from.path, &to.path) {
                    let Some(p) = pos::para_mut(blocks, &path) else { continue };
                    let len = run_text::len(p);
                    let (mut a, mut b) = (if path == from.path { from.offset } else { 0 }, if path == to.path { to.offset } else { len });
                    if caret {
                        (a, b) = para::word_at(&run_text::flat(p).text, from.offset);
                    }
                    let reach = if caret || (a == 0 && b == len) { Reach::Para(a, b) } else { Reach::Text(a, b) };
                    let rpr = self.paint_para(slide, &was, p, cell_of(&path), ink, reach);
                    // No word at the caret: what's typed there looks so.
                    if caret && a == b && len > 0 {
                        pending = Some(read_run_props(&rpr));
                    }
                }
            });
            self.change_slide(active, None, |s| *s = after);
            if pending.is_some() {
                self.pending = pending;
            }
            return true;
        }

        let ids = &self.sel.frames;
        let looks = Looks { shape, ink, cell, table };
        for f in after.frames.iter_mut().filter(|f| ids.contains(&f.id)) {
            self.paint_frame(slide, f, &looks);
        }
        self.change_slide(active, None, |s| *s = after);
        true
    }

    /// Gives cells of a table the look of one, and what's beside them the same line between them.
    fn paint_cells(&self, slide: &Slide, table: &mut Table, cells: &[(u32, u32)], (own, under): &(Element, Element)) {
        let paint = Paint::new(&self.doc, slide);
        let was = table.clone();
        let style = table_style::style_for(&self.tables, &was);
        for &(r, c) in cells {
            let (r, c) = (r as usize, c as usize);
            let Some(cell) = table.rows.get_mut(r).and_then(|row| row.cells.get_mut(c)).filter(|c| !c.covered) else { continue };
            let there = table_style::inherited(&paint, &was, style, r, c);
            put_cell(cell, settle(own, under, &there, &CELL));
            let (down, across) = (cell.row_span.max(1) as usize, cell.col_span.max(1) as usize);
            let now = table_style::cell_markup(cell);
            let beside = (r..r + down).flat_map(|r| [(r, c.checked_sub(1), "lnL", "lnR"), (r, Some(c + across), "lnR", "lnL")]);
            let above = (c..c + across).flat_map(|c| [(r.wrapping_sub(1), Some(c), "lnT", "lnB"), (r + down, Some(c), "lnB", "lnT")]);
            for (r, c, mine, theirs) in beside.chain(above) {
                let Some(ln) = now.child(ns::A, mine) else { continue };
                let Some(next) = c.and_then(|c| table.rows.get_mut(r)?.cells.get_mut(c)) else { continue };
                let mut pr = table_style::cell_markup(next);
                pr.place(Element { local: theirs.into(), ..ln.clone() }, TC_PR);
                put_cell(next, pr);
            }
        }
    }

    /// Makes a table look like another: its style, and cell for cell what they say themselves. Rows and
    /// columns the other doesn't have take after those it has between its first and last ones.
    fn paint_table(&self, slide: &Slide, f: &mut Frame, look: &TableLook) {
        let FrameContent::Table { table } = &mut f.content else { return };
        let mut origin = table.origin.get().cloned().unwrap_or_else(|| Element::new(ns::A, "tbl"));
        let was = origin.child(ns::A, "tblPr").cloned().unwrap_or_else(|| Element::new(ns::A, "tblPr"));
        let mut props = look.props.clone();
        keep_attrs(&mut props, &was, &["rtl"]);
        props.clear(ns::A, &["tableStyleId", "extLst"]);
        if look.style.as_deref().is_none_or(|id| table_style::known(&self.tables, id)) {
            table.style = look.style.clone();
        }
        if let Some(id) = &table.style {
            props.push(Element::new(ns::A, "tableStyleId").with_text(id));
        }
        props.children.extend(was.child(ns::A, "extLst").cloned().map(Node::Element));
        origin.place(props, &[&["tblPr"], &["tblGrid"], &["tr"]]);
        table.origin = Origin::new(origin);

        let on = |name: &str| usize::from(look.props.attr(name).and_then(parse_bool).unwrap_or(false));
        let (rows, cols) = (table.rows.len(), table.columns.len());
        let there = table.clone();
        let paint = Paint::new(&self.doc, slide);
        let style = table_style::style_for(&self.tables, &there);
        let look_at = |r: usize, c: usize| {
            let row = look.cells.get(like(r, rows, look.cells.len(), on("firstRow"), on("lastRow"))?)?;
            look.looks.get(*row.get(like(c, cols, row.len(), on("firstCol"), on("lastCol"))?)?)
        };
        for (r, row) in table.rows.iter_mut().enumerate() {
            for (c, cell) in row.cells.iter_mut().enumerate() {
                if let Some((Some((own, under)), _)) = look_at(r, c) {
                    put_cell(cell, settle(own, under, &table_style::inherited(&paint, &there, style, r, c), &CELL));
                }
            }
        }
        let was = f.clone();
        let FrameContent::Table { table } = &mut f.content else { return };
        for (r, row) in table.rows.iter_mut().enumerate() {
            for (c, cell) in row.cells.iter_mut().enumerate() {
                let Some((_, Some(ink))) = look_at(r, c) else { continue };
                for b in &mut cell.blocks {
                    if let Block::Paragraph(p) = b {
                        self.paint_para(slide, &was, p, Some((r as u32, c as u32)), ink, Reach::Shape);
                    }
                }
            }
        }
    }

    fn paint_frame(&self, slide: &Slide, f: &mut Frame, looks: &Looks) {
        if let FrameContent::Group { frames } = &mut f.content {
            return frames.iter_mut().for_each(|f| self.paint_frame(slide, f, looks));
        }
        if let Some((props, style, outline)) = &looks.shape {
            paint_shape(f, props, style.as_ref(), *outline);
        }
        if let FrameContent::Table { table } = &mut f.content {
            if let Some(look) = &looks.table {
                return self.paint_table(slide, f, look);
            }
            if let Some(cell) = &looks.cell {
                let all = |(r, row): (usize, &Row)| (0..row.cells.len()).map(move |c| (r as u32, c as u32)).collect::<Vec<_>>();
                let cells: Vec<_> = table.rows.iter().enumerate().flat_map(all).collect();
                self.paint_cells(slide, table, &cells, cell);
            }
        }
        let Some(ink) = &looks.ink else { return };
        let was = f.clone();
        match &mut f.content {
            FrameContent::Shape { text: Some(body), .. } => {
                for p in &mut body.paragraphs {
                    self.paint_para(slide, &was, p, None, ink, Reach::Shape);
                }
            }
            FrameContent::Table { table } => {
                for (r, row) in table.rows.iter_mut().enumerate() {
                    for (c, cell) in row.cells.iter_mut().enumerate() {
                        for b in &mut cell.blocks {
                            if let Block::Paragraph(p) = b {
                                self.paint_para(slide, &was, p, Some((r as u32, c as u32)), ink, Reach::Shape);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Paints a paragraph of `f`, and gives what its runs got.
    fn paint_para(&self, slide: &Slide, f: &Frame, p: &mut Paragraph, cell: Option<(u32, u32)>, ink: &Ink, reach: Reach) -> Element {
        let was = para_markup(p);
        let len = run_text::len(p);
        let (a, b) = match reach {
            Reach::Text(a, b) | Reach::Para(a, b) => (a, b),
            Reach::Shape => (0, len),
        };
        if let Some((own, under)) = ink.para.as_ref().filter(|_| !matches!(reach, Reach::Text(..))) {
            // What it inherits depends on its level, which goes along unless it's a whole shape's.
            if reach != Reach::Shape {
                p.props.level = read_para_props(own).level;
            }
            let (_, there) = self.under(slide, f, p, cell);
            let mut ppr = settle(own, under, &there, &PARA);
            keep(&mut ppr, Some(&was), &["defRPr", "extLst"], PPR);
            if reach == Reach::Shape {
                keep(&mut ppr, Some(&was), LIST, PPR);
                keep_attrs(&mut ppr, &was, LIST_ATTRS);
            }
            p.props = read_para_props(&ppr);
            if !ppr.same_content(&was) {
                put_child(p, ppr, &[&["pPr"], &["endParaRPr"]]);
            }
        }
        let (there, _) = self.under(slide, f, p, cell);
        let rpr = settle(&ink.run, &ink.under, &there, &RUN);
        run_text::change_runs(p, a, b, &|r| paint_run(r, &rpr));
        if len == 0 || reach == Reach::Shape || (matches!(reach, Reach::Para(..)) && a == 0 && b == len) {
            let was = mark_markup(p);
            let mut new = kept(&rpr, &was);
            new.local = "endParaRPr".into();
            if !new.same_content(&was) {
                p.mark = Some(Box::new(read_run_props(&new)));
                put_child(p, new, &[&["pPr"], &["endParaRPr"]]);
            }
        }
        rpr
    }
}

/// What there is to paint on a frame.
struct Looks {
    /// Its `p:spPr`, its style, and whether it's only an outline's.
    shape: Option<(Element, Option<Element>, bool)>,
    ink: Option<Ink>,
    cell: Option<(Element, Element)>,
    table: Option<TableLook>,
}

/// A whole table's look: `looks` are its cells' and their text's, and `cells` says which goes where.
struct TableLook {
    style: Option<String>,
    props: Element,
    looks: Vec<(Option<(Element, Element)>, Option<Ink>)>,
    cells: Vec<Vec<usize>>,
}

/// Which of `n` copied rows or columns the one at `i` of `of` takes after. The first and the last are apart
/// when the style has them so (1, else 0), and those between go over and over.
fn like(i: usize, of: usize, n: usize, first: usize, last: usize) -> Option<usize> {
    if i < first.min(n) {
        return Some(i);
    }
    if last == 1 && i + 1 == of && n > first {
        return Some(n - 1);
    }
    let between = n.checked_sub(first + last).filter(|b| *b > 0);
    between.map(|b| first + (i - first) % b).or(n.checked_sub(1))
}

/// Whether a selection has all of the cells it's in.
fn whole_cells(blocks: &[Block], from: &Pos, to: &Pos) -> bool {
    let (a, b) = (from.path.cell(), to.path.cell());
    let end = |p: &Pos| pos::para(blocks, &p.path).is_some_and(|x| p.offset == run_text::len(x));
    let inside = |other: Option<Path>, p: &Pos| other.is_some_and(|o| o.cell() == p.path.cell());
    a.is_some()
        && (a != b
            || from.offset == 0
                && end(to)
                && !inside(pos::prev_para(blocks, &from.path), from)
                && !inside(pos::next_para(blocks, &to.path), to))
}

/// Gives a cell its `a:tcPr`.
fn put_cell(cell: &mut Cell, mut pr: Element) {
    let was = table_style::cell_markup(cell);
    keep(&mut pr, Some(&was), CELL_KEEPS, TC_PR);
    if pr.same_content(&was) {
        return;
    }
    let mut o = cell.origin.get().cloned().unwrap_or_else(|| Element::new(ns::A, "tc"));
    cell.fill = pr.child(ns::A, "solidFill").and_then(Color::in_drawingml);
    o.place(pr, &[&["txBody"], &["tcPr"], &["extLst"]]);
    cell.origin = Origin::new(o);
}

fn cell_of(path: &Path) -> Option<(u32, u32)> {
    path.cell().map(|(_, r, c)| (r, c))
}

/// The first frame in a group, or the frame itself, that has a look to copy.
fn first_look(f: &Frame) -> Option<&Frame> {
    match &f.content {
        FrameContent::Group { frames } => frames.iter().find_map(first_look),
        FrameContent::Raw { .. } => None,
        _ => Some(f),
    }
}

/// A run's `a:rPr` with what the model says in it.
fn run_markup(r: &Run) -> Element {
    let mut rpr = r.origin.get().and_then(|o| o.child(ns::A, "rPr")).cloned().unwrap_or_else(|| Element::new(ns::A, "rPr"));
    patch_run_props(&r.props, &mut rpr);
    rpr
}

/// A paragraph mark's `a:endParaRPr`, the same way.
fn mark_markup(p: &Paragraph) -> Element {
    let own = p.origin.get().and_then(|o| o.child(ns::A, "endParaRPr"));
    let mut rpr = own.cloned().unwrap_or_else(|| Element::new(ns::A, "endParaRPr"));
    if let Some(mark) = &p.mark {
        patch_run_props(mark, &mut rpr);
    }
    rpr
}

/// A paragraph's `a:pPr`, the same way.
fn para_markup(p: &Paragraph) -> Element {
    let mut ppr = p.origin.get().and_then(|o| o.child(ns::A, "pPr")).cloned().unwrap_or_else(|| Element::new(ns::A, "pPr"));
    patch_para_props(&p.props, &mut ppr);
    ppr
}

/// `look` with what `was` keeps.
fn kept(look: &Element, was: &Element) -> Element {
    let mut rpr = look.clone();
    keep(&mut rpr, Some(was), RUN_KEEPS, RPR);
    keep_attrs(&mut rpr, was, RUN_ATTRS);
    rpr
}

fn paint_run(r: &mut Run, look: &Element) {
    let was = run_markup(r);
    let rpr = kept(look, &was);
    if rpr.same_content(&was) {
        return;
    }
    let mut o = r.origin.get().filter(|o| o.in_ns(ns::A)).cloned().unwrap_or_else(|| Element::new(ns::A, "r"));
    r.props = read_run_props(&rpr);
    o.clear(ns::A, &["rPr"]);
    o.children.insert(0, Node::Element(rpr));
    r.origin = Origin::new(o);
}

fn put_child(p: &mut Paragraph, el: Element, order: &[&[&str]]) {
    let mut o = p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::A, "p"));
    o.place(el, order);
    p.origin = Origin::new(o);
}

/// Whether only an outline and effects make sense for a frame: a line's, or a picture's.
fn outline_only(f: &Frame) -> bool {
    !matches!(f.content, FrameContent::Shape { connector: false, .. })
}

/// A shape's, line's or picture's markup with what the model says in it.
fn shape_markup(f: &Frame) -> Option<Element> {
    let (name, nv, c_nv) = match &f.content {
        FrameContent::Shape { connector: false, .. } => ("sp", "nvSpPr", "cNvSpPr"),
        FrameContent::Shape { .. } => ("cxnSp", "nvCxnSpPr", "cNvCxnSpPr"),
        FrameContent::Picture { .. } => ("pic", "", ""),
        _ => return None,
    };
    let mut el = f.origin.get().filter(|o| o.is(ns::P, name)).cloned().unwrap_or_else(|| {
        let mut el = Element::new(ns::P, name);
        if !nv.is_empty() {
            let children = ["cNvPr", c_nv, "nvPr"].map(|n| Element::new(ns::P, n));
            el.push(children.into_iter().fold(Element::new(ns::P, nv), Element::with_child));
        }
        el
    });
    if el.child(ns::P, "spPr").is_none() {
        el.place(Element::new(ns::P, "spPr"), SHAPE);
    }
    f.shape.patch(el.child_mut(ns::P, "spPr")?);
    Some(el)
}

/// Its `p:spPr`, without [`SHAPE_KEEPS`], and its style. `outline`: it's a line or a picture, which only
/// an outline and effects are copied from.
fn shape_look(f: &Frame) -> Option<Value> {
    let el = shape_markup(f)?;
    let mut props = el.child(ns::P, "spPr")?.clone();
    props.clear(ns::A, SHAPE_KEEPS);
    // How much of a color picture shows (`bwMode`) is about printing.
    props.attrs.clear();
    let style = el.child(ns::P, "style").map(Element::to_xml_string);
    Some(json!({ "props": props.to_xml_string(), "style": style, "outline": outline_only(f) }))
}

fn paint_shape(f: &mut Frame, look: &Element, style: Option<&Element>, outline: bool) {
    let Some(mut el) = shape_markup(f) else { return };
    let was = el.clone();
    let outline = outline || outline_only(f);
    let Some(own) = el.child_mut(ns::P, "spPr") else { return };
    let takes = |e: &Element| !SHAPE_KEEPS.contains(&e.local.as_str()) && (!outline || OUTLINE.contains(&e.local.as_str()));
    own.children.retain(|n| !matches!(n, Node::Element(e) if takes(e)));
    for e in look.elements().filter(|e| takes(e)) {
        own.place(e.clone(), SP_PR);
    }
    // What the shape would have of its own style or its layout, where the copied one has nothing.
    let none = |own: &mut Element, names: &[&str], off: Element| {
        if !own.elements().any(|e| names.contains(&e.local.as_str())) {
            own.place(off, SP_PR);
        }
    };
    let no_fill = || Element::new(ns::A, "noFill");
    if style.is_none() {
        if !outline {
            none(own, SP_PR[2], no_fill());
        }
        none(own, &["ln"], Element::new(ns::A, "ln").with_child(no_fill()));
        none(own, &["effectLst", "effectDag"], Element::new(ns::A, "effectLst"));
    }
    f.shape = ShapeProps::parse(own);
    match style {
        // A line's and a shape's style each say how the other would be filled.
        Some(s) if !outline => el.place(s.clone(), SHAPE),
        Some(s) => {
            let mut mixed = el.child(ns::P, "style").cloned().unwrap_or_else(|| s.clone());
            for name in ["lnRef", "effectRef"] {
                if let Some(e) = s.child(ns::A, name) {
                    mixed.place(e.clone(), &[&["lnRef"], &["fillRef"], &["effectRef"], &["fontRef"]]);
                }
            }
            el.place(mixed, SHAPE);
        }
        None => {}
    }
    if !el.same_content(&was) {
        f.origin = Origin::new(el);
    }
}
