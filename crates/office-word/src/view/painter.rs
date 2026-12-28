//! The format painter: how the text at the selection looks, and other text made to look like it.
//!
//! What's copied is markup, the run's whole `w:rPr` and the paragraph's whole `w:pPr`, so a property
//! goes along whether or not the model reads it. As in Word, a selection within a paragraph copies
//! how its text looks, and a caret or a whole paragraph the paragraph's formatting and style too.

use office_core::formats::docx::{patch_para_props, patch_run_props, read_para_props, read_run_props, val, PPR, RPR};
use office_core::model::{Block, Origin, ParaProps, Paragraph, Run, RunProps};
use office_core::units::parse_bool;
use office_core::xml::{ns, Element, XmlDoc};
use office_engine::edit;
use office_engine::painter::{drop_parts, keep, read, settle, whole_cells, Kind, ShapeLook};
use office_engine::para;
use office_engine::pos::{self, Pos};
use office_engine::text;
use serde_json::{json, Value};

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

fn on(e: &Element) -> bool {
    val(e).and_then(parse_bool).unwrap_or(true)
}

/// A font for each kind of letter, by name or as one of the theme's.
const FONTS: [[&str; 2]; 4] = [["ascii", "asciiTheme"], ["hAnsi", "hAnsiTheme"], ["eastAsia", "eastAsiaTheme"], ["cs", "cstheme"]];

/// The fonts one `w:rPr` says that `takes` picks, put in another: from what's said there and here.
fn give_fonts(to: &mut Element, from: &Element, takes: &dyn Fn([&str; 2], &Element) -> bool) {
    let Some(from) = from.child(ns::W, "rFonts") else { return };
    let mut fonts = to.child(ns::W, "rFonts").cloned().unwrap_or_else(|| Element::new(ns::W, "rFonts"));
    for pair in FONTS {
        if !says(from, pair) || !takes(pair, &fonts) {
            continue;
        }
        for name in pair {
            fonts.remove_attr(ns::W, name);
            if let Some(v) = from.attr_ns(ns::W, name) {
                fonts.set_attr(ns::W, name, v);
            }
        }
    }
    if !fonts.attrs.is_empty() {
        to.place(fonts, RPR);
    }
}

fn says(fonts: &Element, pair: [&str; 2]) -> bool {
    pair.iter().any(|name| fonts.attr_ns(ns::W, name).is_some())
}

/// Lays `over` on `under`. `how` says whether a toggle is on, from what it is under and over.
fn lay(under: &mut Element, over: &Element, how: fn(bool, bool) -> bool) {
    for e in over.elements().filter(|e| e.in_ns(ns::W) && !e.is(ns::W, "rFonts")) {
        let name = e.local.as_str();
        let mut e = e.clone();
        if TOGGLES.contains(&name) {
            let v = how(under.child(ns::W, name).is_some_and(on), on(&e));
            e.set_attr(ns::W, "val", if v { "1" } else { "0" });
        }
        under.place(e, RPR);
    }
    give_fonts(under, over, &|_, _| true);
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

    /// The `w:rPr` a paragraph and a run get from their styles, `table`'s (see [`Self::table_ink`]) and the
    /// document's defaults.
    fn inherited(&self, sheet: &XmlDoc, table: &[Element], para: Option<&str>, run: Option<&str>) -> Element {
        let defaults = sheet.root.path(ns::W, &["docDefaults", "rPrDefault", "rPr"]);
        let mut out = defaults.cloned().unwrap_or_else(|| Element::new(ns::W, "rPr"));
        table.iter().for_each(|rpr| lay(&mut out, rpr, |_, v| v));
        let Some(w) = word(&self.doc) else { return out };
        let para = para.or_else(|| w.styles.default_of(StyleKind::Paragraph).map(|s| s.id.as_str()));
        for id in [para, run].into_iter().flatten() {
            let mut own = Element::new(ns::W, "rPr");
            for s in w.styles.chain(id) {
                let style = sheet.root.elements().find(|e| e.is(ns::W, "style") && e.attr_ns(ns::W, "styleId") == Some(s.id.as_str()));
                if let Some(rpr) = style.and_then(|e| e.child(ns::W, "rPr")) {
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

    /// The theme's colors to pick from, `[[name, "#rrggbb"], …]`.
    pub fn theme_colors(&self) -> Vec<(&'static str, String)> {
        const NAMES: [&str; 10] = ["bg1", "tx1", "bg2", "tx2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6"];
        let theme = self.theme();
        NAMES.map(|name| (name, super::resolve::paint_color(Some(&theme), &office_core::drawing::Color::scheme(name)).css())).into()
    }

    pub(super) fn theme(&self) -> office_core::drawing::Theme {
        self.doc.theme.clone().unwrap_or_else(office_core::drawing::Theme::office)
    }

    /// [`WordView::copy_format`], once its code is here.
    pub(super) fn read_look(&self) -> Option<String> {
        if self.selected_drawing().is_some() || self.selected_image().is_some() {
            let (look, part) = self.copy_shape()?;
            return Some(json!({ "shape": look.to_json(), "part": part }).to_string());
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
        let ink = self.table_ink(&sheet, &from.path);
        let under = self.inherited(&sheet, &ink, p.props.style.as_deref(), char_style.as_deref());
        let whole = caret || (from.offset == 0 && (from.path != to.path || to.offset == text::len(p)));
        let para = whole.then(|| {
            let mut ppr = para_markup(p);
            keep(&mut ppr, None, PARA_KEEPS, PPR);
            ppr.to_xml_string()
        });
        // How the paragraph shows, for a document that doesn't have its style.
        let mut shown = Element::new(ns::W, "pPr");
        patch_para_props(&ParaProps { style: None, level: None, ..crate::resolved_para(&self.doc, p) }, &mut shown);
        let cell = (caret || whole_cells(self.blocks(self.story), &from, &to)).then(|| self.cell_look(&sheet, &from.path)).flatten();
        let cell = cell.map(|(own, under)| [own.to_xml_string(), under.to_xml_string()]);
        Some(
            json!({ "run": run.to_xml_string(), "under": under.to_xml_string(), "para": para, "shown": shown.to_xml_string(), "cell": cell })
                .to_string(),
        )
    }

    /// [`WordView::paint_format`], once its code is here.
    pub(super) fn give_look(&mut self, look: &str, elsewhere: bool) -> bool {
        let Ok(look) = serde_json::from_str::<Value>(look) else { return false };
        if self.selected_drawing().is_some() || !look["shape"].is_null() {
            let same = !elsewhere && self.same_part(look["part"].as_str());
            let shape = ShapeLook::read(&look["shape"], &|xml| {
                let mut el = read(xml.as_str()?)?;
                if !same {
                    drop_parts(&mut el);
                }
                Some(el)
            });
            return shape.is_some_and(|shape| self.paint_shape(&shape));
        }
        let part = |name: &str| look[name].as_str().and_then(read);
        let (Some(mut own), Some(under)) = (part("run"), part("under")) else { return false };
        let (from, to, caret) = self.reach();
        // Part of a paragraph takes only the text's look.
        let whole =
            |path: &pos::Path, len: u32| caret || ((*path != from.path || from.offset == 0) && (*path != to.path || to.offset == len));
        let blocks = self.blocks(self.story);
        let paths = pos::paras_between(blocks, &from.path, &to.path);
        let any = paths.iter().any(|path| pos::para(blocks, path).is_some_and(|p| whole(path, text::len(p))));
        let ppr = if any { part("para") } else { None };
        let ppr = ppr.map(|mut ppr| {
            if elsewhere {
                ppr.clear(ns::W, &["numPr"]);
                if let Some(id) = ppr.child(ns::W, "pStyle").and_then(val).map(str::to_string) {
                    self.add_style(&id);
                    if word(&self.doc).is_none_or(|w| w.styles.get(&id).is_none()) {
                        if let Some(shown) = part("shown") {
                            patch_para_props(&read_para_props(&shown), &mut ppr);
                        }
                    }
                }
            }
            ppr
        });

        let theme = self.theme();
        let has_style = |id: &str| word(&self.doc).is_some_and(|w| w.styles.get(id).is_some());
        if !own.child(ns::W, "rStyle").and_then(val).is_some_and(has_style) {
            own.clear(ns::W, &["rStyle"]);
        }
        let char_style = own.child(ns::W, "rStyle").and_then(val).map(str::to_string);
        let sheet = crate::style_sheet(&self.doc);
        // What a run says in a paragraph of a style.
        let mut last: Option<(Option<String>, Vec<Element>, Element)> = None;
        let mut look_in = |style: Option<&str>, path: &pos::Path| {
            let ink = self.table_ink(&sheet, path);
            if let Some((.., rpr)) = last.as_ref().filter(|(s, i, _)| s.as_deref() == style && *i == ink) {
                return rpr.clone();
            }
            let there = self.inherited(&sheet, &ink, style, char_style.as_deref());
            let mut rpr = settle(&own, &under, &there, &RUN);
            // Each font it doesn't name itself, where the one inherited isn't the same.
            let fonts = there.child(ns::W, "rFonts");
            give_fonts(&mut rpr, &under, &|pair, own| {
                let from = under.child(ns::W, "rFonts");
                !says(own, pair)
                    && pair.iter().any(|name| from.and_then(|f| f.attr_ns(ns::W, name)) != fonts.and_then(|f| f.attr_ns(ns::W, name)))
            });
            last = Some((style.map(str::to_string), ink, rpr.clone()));
            rpr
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
            let rpr = look_in(p.props.style.as_deref(), &path);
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
                    self.pending = Some(read_run_props(&look_in(style.as_deref(), &from.path)));
                }
            }
        }
        let pending = self.pending.take();
        self.begin_group();
        let cell = |i: usize| look["cell"][i].as_str().and_then(read);
        if let Some(cell) = cell(0).zip(cell(1)).filter(|_| caret || whole_cells(self.blocks(self.story), &from, &to)) {
            let all = pos::paras_between(self.blocks(self.story), &from.path, &to.path);
            self.paint_cells(&sheet, &all, &cell);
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
            self.record(splices, None, None);
        }
        self.end_group();
        self.pending = pending;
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
