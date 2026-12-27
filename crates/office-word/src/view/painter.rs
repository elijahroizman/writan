//! The format painter: how the text at the selection looks, and other text made to look like it.
//!
//! What's copied is markup, the run's whole `w:rPr` and the paragraph's whole `w:pPr`, so a property
//! goes along whether or not the model reads it. As in Word, a selection within a paragraph copies
//! how its text looks, and a caret or a whole paragraph the paragraph's formatting and style too.

use std::collections::HashMap;

use office_core::formats::docx::{patch_para_props, patch_run_props, read_para_props, read_run_props, val, PPR, RPR};
use office_core::model::{Block, Origin, ParaProps, Paragraph, Run, RunProps};
use office_core::units::parse_bool;
use office_core::xml::{ns, Element, XmlDoc};
use office_engine::edit;
use office_engine::painter::{keep, read, settle, Kind};
use office_engine::para;
use office_engine::pos::{self, Pos};
use office_engine::text;
use serde::{Deserialize, Serialize};

use super::WordView;
use crate::styles::StyleKind;
use crate::word;

/// Properties styles toggle: set by a paragraph's style and by a run's, they're off.
const TOGGLES: [&str; 13] =
    ["b", "bCs", "i", "iCs", "caps", "smallCaps", "strike", "dstrike", "outline", "shadow", "emboss", "imprint", "vanish"];

/// What a run keeps: its language, its tracked change, and what has to do with where it is.
const RUN_KEEPS: &[&str] = &["ins", "del", "moveFrom", "moveTo", "lang", "fitText", "webHidden", "specVanish", "oMath", "rPrChange"];
/// What makes a link look like one.
const LINK_KEEPS: &[&str] = &["rStyle", "color", "u"];
/// What a paragraph keeps: its mark, the section it ends, its frame, and its tracked change.
const PARA_KEEPS: &[&str] = &["rPr", "sectPr", "framePr", "cnfStyle", "divId", "pPrChange"];

const RUN: Kind = Kind { order: RPR, off_attr: |_| None, off_child: off };

/// What turns off a property a style has.
fn off(name: &str) -> Option<Element> {
    let v = match name {
        "rFonts" | "lang" | "rStyle" => return None,
        // Black, in the theme's name for it: the automatic color reads as none, which the style's is under.
        "color" => return Some(Element::new(ns::W, "color").with_attr(ns::W, "val", "000000").with_attr(ns::W, "themeColor", "text1")),
        "shd" => {
            let shd = Element::new(ns::W, "shd").with_attr(ns::W, "val", "clear").with_attr(ns::W, "color", "auto");
            return Some(shd.with_attr(ns::W, "fill", "auto"));
        }
        "u" | "highlight" | "em" | "effect" => "none",
        "bdr" => "nil",
        "vertAlign" => "baseline",
        "w" => "100",
        // Word's own size for text nothing gives one.
        "sz" | "szCs" => "20",
        _ => "0",
    };
    Some(Element::new(ns::W, name).with_attr(ns::W, "val", v))
}

/// A copied format, as the page keeps it.
#[derive(Serialize, Deserialize)]
struct Look {
    /// The run's `w:rPr`.
    run: String,
    /// What that adds to: everything the text inherits, in one `w:rPr`.
    under: String,
    /// The paragraph's `w:pPr`, when its formatting goes along.
    para: Option<String>,
    /// How the paragraph shows, for a document that doesn't have its style.
    shown: ParaProps,
}

fn on(e: &Element) -> bool {
    val(e).and_then(parse_bool).unwrap_or(true)
}

/// The `w:rPr` of each style in a style sheet.
struct Sheet<'a> {
    defaults: Option<&'a Element>,
    styles: HashMap<&'a str, &'a Element>,
}

impl<'a> Sheet<'a> {
    fn of(doc: &'a XmlDoc) -> Sheet<'a> {
        let styles = doc.root.children_named(ns::W, "style");
        Sheet {
            defaults: doc.root.path(ns::W, &["docDefaults", "rPrDefault", "rPr"]),
            styles: styles.filter_map(|s| Some((s.attr_ns(ns::W, "styleId")?, s.child(ns::W, "rPr")?))).collect(),
        }
    }
}

/// Lays `over` on `under`. `how` says whether a toggle is on, from what it is under and over.
fn lay(under: &mut Element, over: &Element, how: fn(bool, bool) -> bool) {
    let mut fonts = read_run_props(under);
    let set = read_run_props(over);
    fonts.overlay(&RunProps { font: set.font, font_east_asian: set.font_east_asian, font_complex: set.font_complex, ..Default::default() });
    for e in over.elements().filter(|e| e.in_ns(ns::W) && !e.is(ns::W, "rFonts")) {
        let name = e.local.as_str();
        if TOGGLES.contains(&name) {
            let v = how(under.child(ns::W, name).is_some_and(on), on(e));
            under.place(Element::new(ns::W, name).with_attr(ns::W, "val", if v { "1" } else { "0" }), RPR);
        } else {
            under.place(e.clone(), RPR);
        }
    }
    // A font can be the theme's or have a name, whichever is said last.
    let fonts =
        RunProps { font: fonts.font, font_east_asian: fonts.font_east_asian, font_complex: fonts.font_complex, ..Default::default() };
    under.clear(ns::W, &["rFonts"]);
    let mut said = Element::new(ns::W, "rPr");
    patch_run_props(&fonts, &mut said, &office_core::drawing::Theme::office());
    if let Some(f) = said.child(ns::W, "rFonts") {
        under.place(f.clone(), RPR);
    }
}

/// `own` with each font it doesn't name itself, where what it inherits here and there isn't the same.
fn settle_fonts(rpr: &mut Element, here: &Element, there: &Element) {
    let (mut own, here, there) = (read_run_props(rpr), read_run_props(here), read_run_props(there));
    let settled = |own: &mut Option<String>, here: Option<String>, there: Option<String>| {
        if own.is_none() && here != there {
            *own = here;
        }
    };
    settled(&mut own.font, here.font, there.font);
    settled(&mut own.font_east_asian, here.font_east_asian, there.font_east_asian);
    settled(&mut own.font_complex, here.font_complex, there.font_complex);
    patch_run_props(&own, rpr, &office_core::drawing::Theme::office());
}

impl WordView {
    /// Where the selection starts and ends, without a paragraph it only touches the start of, and
    /// whether it's a caret.
    fn reach(&self) -> (Pos, Pos, bool) {
        let blocks = self.blocks(self.story);
        let (from, mut to) = self.sel.ordered();
        // A selection that ends where a paragraph starts has none of that one.
        if from.path != to.path && to.offset == 0 {
            if let Some(path) = pos::prev_para(blocks, &to.path) {
                let end = pos::para(blocks, &path).map_or(0, text::len);
                to = Pos::new(path, end);
            }
        }
        (from, to, self.sel.is_collapsed())
    }

    /// The `w:rPr` a paragraph and a run get from their styles and the document's defaults.
    fn inherited(&self, sheet: &Sheet, para: Option<&str>, run: Option<&str>) -> Element {
        let mut out = sheet.defaults.cloned().unwrap_or_else(|| Element::new(ns::W, "rPr"));
        let Some(w) = word(&self.doc) else { return out };
        let para = para.or_else(|| w.styles.default_of(StyleKind::Paragraph).map(|s| s.id.as_str()));
        for id in [para, run].into_iter().flatten() {
            let mut own = Element::new(ns::W, "rPr");
            for s in w.styles.chain(id) {
                if let Some(rpr) = sheet.styles.get(s.id.as_str()) {
                    // As `Styles::resolve_run` has it: between a style and the one it's based on, on
                    // over on is off too.
                    lay(&mut own, rpr, |was, v| v && !was);
                }
            }
            lay(&mut out, &own, |was, v| was ^ v);
        }
        for name in TOGGLES {
            if !out.child(ns::W, name).is_some_and(on) {
                out.clear(ns::W, &[name]);
            }
        }
        out
    }

    fn theme(&self) -> office_core::drawing::Theme {
        self.doc.theme.clone().unwrap_or_else(office_core::drawing::Theme::office)
    }

    /// How the text at the selection looks (JSON), for [`WordView::paint_format`]. `None` where a
    /// drawing is selected.
    pub fn copy_format(&self) -> Option<String> {
        if self.picked.is_some() {
            return None;
        }
        let (from, to, caret) = self.reach();
        let p = pos::para(self.blocks(self.story), &from.path)?;
        // The first selected letter, or the one before the caret.
        let at = if from == to { from.offset } else { from.offset + 1 };
        let theme = self.theme();
        let mut run = match text::run_at(p, at) {
            Some(r) => run_markup(r, &theme),
            None => mark_markup(p, &theme),
        };
        if let Some(pending) = &self.pending {
            patch_run_props(pending, &mut run, &theme);
        }
        keep(&mut run, None, RUN_KEEPS, RPR);
        let sheet = crate::style_sheet(&self.doc);
        let char_style = run.child(ns::W, "rStyle").and_then(val).map(str::to_string);
        let under = self.inherited(&Sheet::of(&sheet), p.props.style.as_deref(), char_style.as_deref());
        let whole = caret || (from.offset == 0 && (from.path != to.path || to.offset == text::len(p)));
        let para = whole.then(|| {
            let mut ppr = para_markup(p);
            keep(&mut ppr, None, PARA_KEEPS, PPR);
            ppr.to_xml_string()
        });
        let shown = crate::resolved_para(&self.doc, p);
        let look = Look { run: run.to_xml_string(), under: under.to_xml_string(), para, shown };
        serde_json::to_string(&look).ok()
    }

    /// Makes the selected text, or the word at the caret, look as copied, as one change. A whole
    /// paragraph, and the one the caret is in, takes the copied paragraph's formatting too, if it was
    /// copied. `elsewhere`: from another document, whose lists aren't here and styles may not be.
    pub fn paint_format(&mut self, look: &str, elsewhere: bool) -> bool {
        let Ok(look) = serde_json::from_str::<Look>(look) else { return false };
        let (Some(own), Some(under)) = (read(&look.run), read(&look.under)) else { return false };
        if self.picked.is_some() {
            return false;
        }
        let (from, to, caret) = self.reach();
        // Part of a paragraph takes only the text's look.
        let whole =
            |path: &pos::Path, len: u32| caret || ((*path != from.path || from.offset == 0) && (*path != to.path || to.offset == len));
        let blocks = self.blocks(self.story);
        let paths = pos::paras_between(blocks, &from.path, &to.path);
        let any = paths.iter().any(|path| pos::para(blocks, path).is_some_and(|p| whole(path, text::len(p))));
        let ppr = look.para.as_deref().filter(|_| any).and_then(read);
        let mut styled = true;
        let ppr = ppr.map(|mut ppr| {
            if elsewhere {
                ppr.clear(ns::W, &["numPr"]);
                if let Some(id) = ppr.child(ns::W, "pStyle").and_then(val).map(str::to_string) {
                    self.add_style(&id);
                    styled = word(&self.doc).is_some_and(|w| w.styles.get(&id).is_some());
                }
                if !styled {
                    patch_para_props(&ParaProps { style: None, level: None, ..look.shown.clone() }, &mut ppr);
                }
            }
            ppr
        });

        let theme = self.theme();
        let has_style = |id: &str| word(&self.doc).is_some_and(|w| w.styles.get(id).is_some());
        let mut own = own;
        if !own.child(ns::W, "rStyle").and_then(val).is_some_and(has_style) {
            own.clear(ns::W, &["rStyle"]);
        }
        let char_style = own.child(ns::W, "rStyle").and_then(val).map(str::to_string);
        let sheet = crate::style_sheet(&self.doc);
        let sheet = Sheet::of(&sheet);
        // What a run says in a paragraph of a style.
        let mut looks: HashMap<Option<String>, Element> = HashMap::new();
        let mut look_in = |style: Option<&str>| {
            looks
                .entry(style.map(str::to_string))
                .or_insert_with(|| {
                    let there = self.inherited(&sheet, style, char_style.as_deref());
                    let mut rpr = settle(&own, &under, &there, &RUN);
                    settle_fonts(&mut rpr, &under, &there);
                    rpr
                })
                .clone()
        };

        let blocks = self.blocks(self.story);
        let mut changed: Vec<(pos::Path, Paragraph, Paragraph)> = Vec::new();
        for path in paths {
            let Some(before) = pos::para(blocks, &path) else { continue };
            let len = text::len(before);
            let (mut a, mut b) = (if path == from.path { from.offset } else { 0 }, if path == to.path { to.offset } else { len });
            if caret {
                (a, b) = para::word_at(&text::flat(before).text, from.offset);
            }
            let whole = whole(&path, len);
            let mut p = before.clone();
            if let Some(ppr) = ppr.as_ref().filter(|_| whole) {
                let mut new = ppr.clone();
                keep(&mut new, before.origin.get().and_then(|o| o.child(ns::W, "pPr")), PARA_KEEPS, PPR);
                if !new.same_content(&para_markup(before)) {
                    p.props = read_para_props(&new);
                    put_properties(&mut p, new);
                }
            }
            let rpr = look_in(p.props.style.as_deref());
            text::change_runs(&mut p, a, b, &|r| paint_run(r, &rpr, &theme));
            // The mark goes with a paragraph's end, and is all an empty paragraph shows. A change to
            // it can't be tracked where there's text.
            if len == 0 || (!caret && whole && !self.tracking()) {
                let was = mark_markup(before, &theme);
                let mut new = rpr.clone();
                keep(&mut new, Some(&was), RUN_KEEPS, RPR);
                if !new.same_content(&was) {
                    p.mark = Some(Box::new(read_run_props(&new)));
                    let mut ppr = para_markup(&p);
                    ppr.place(new, PPR);
                    put_properties(&mut p, ppr);
                }
            }
            if !super::commands::same_block(&Block::Paragraph(before.clone()), &Block::Paragraph(p.clone())) {
                changed.push((path, before.clone(), p));
            }
        }
        // A caret with no word at it: what's typed there looks so.
        if caret {
            if let Some(p) = pos::para(blocks, &from.path) {
                let (a, b) = para::word_at(&text::flat(p).text, from.offset);
                if a == b && text::len(p) > 0 {
                    let style = ppr.as_ref().map_or(p.props.style.clone(), |p| read_para_props(p).style);
                    self.pending = Some(read_run_props(&look_in(style.as_deref())));
                }
            }
        }
        let mut splices = Vec::new();
        for (path, before, mut p) in changed {
            if self.tracking() {
                if !same_para(&before, &p) {
                    self.mark_paragraph(&before, &mut p);
                }
                let mut ids = self.change_ids();
                super::track::format_in_para(&before, &mut p, &mut ids, &theme);
                self.ids_used(ids);
            }
            let root = self.blocks_mut(self.story);
            splices.push(edit::replace(root, path.container(), path.block(), 1, vec![Block::Paragraph(p)]));
        }
        if !splices.is_empty() {
            let pending = self.pending.take();
            self.record(splices, None, None);
            self.pending = pending;
        }
        true
    }
}

/// A run's `w:rPr` with what the model says in it.
fn run_markup(r: &Run, theme: &office_core::drawing::Theme) -> Element {
    let mut rpr = r.origin.get().and_then(|o| o.child(ns::W, "rPr")).cloned().unwrap_or_else(|| Element::new(ns::W, "rPr"));
    patch_run_props(&r.props, &mut rpr, theme);
    rpr
}

/// A paragraph mark's `w:rPr`, the same way.
fn mark_markup(p: &Paragraph, theme: &office_core::drawing::Theme) -> Element {
    let own = p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "rPr"]));
    let mut rpr = own.cloned().unwrap_or_else(|| Element::new(ns::W, "rPr"));
    patch_run_props(p.mark.as_deref().unwrap_or(&RunProps::default()), &mut rpr, theme);
    rpr
}

/// A paragraph's `w:pPr`, the same way.
fn para_markup(p: &Paragraph) -> Element {
    let mut ppr = p.origin.get().and_then(|o| o.child(ns::W, "pPr")).cloned().unwrap_or_else(|| Element::new(ns::W, "pPr"));
    patch_para_props(&p.props, &mut ppr);
    ppr
}

fn put_properties(p: &mut Paragraph, ppr: Element) {
    let mut o = p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p"));
    o.clear(ns::W, &["pPr"]);
    o.children.insert(0, office_core::xml::Node::Element(ppr));
    p.origin = Origin::new(o);
}

fn same_para(a: &Paragraph, b: &Paragraph) -> bool {
    let of = |p: &Paragraph| {
        let mut ppr = para_markup(p);
        keep(&mut ppr, None, PARA_KEEPS, PPR);
        ppr
    };
    of(a).same_content(&of(b))
}

fn paint_run(r: &mut Run, look: &Element, theme: &office_core::drawing::Theme) {
    let was = run_markup(r, theme);
    let mut rpr = look.clone();
    keep(&mut rpr, Some(&was), RUN_KEEPS, RPR);
    if r.link.is_some() {
        keep(&mut rpr, Some(&was), LINK_KEEPS, RPR);
    }
    if rpr.same_content(&was) {
        return;
    }
    let mut o = r.origin.get().filter(|o| o.is(ns::W, "r")).cloned().unwrap_or_else(|| Element::new(ns::W, "r"));
    r.props = read_run_props(&rpr);
    o.clear(ns::W, &["rPr"]);
    o.children.insert(0, office_core::xml::Node::Element(rpr));
    r.origin = Origin::new(o);
}
