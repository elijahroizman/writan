//! Slicers and timelines, as shapes: a caption over a button for each item, or over a bar of dates. The
//! file has no picture of them, only what they're made of, in parts of their own: how one looks
//! (`xl/slicers`, `xl/timelines`), and its items and which are picked (`xl/slicerCaches`,
//! `xl/timelineCaches`). `edit` uses and changes them. Where each is, is in its sheet's markup
//! (`office_core::formats::xlsx::frames`).

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

use office_core::drawing::Color;
use office_core::formats::xlsx::{drawings, frames, read_color};
use office_core::model::{Body, Document, Sheet, Value};
use office_core::opc::Package;
use office_core::units::parse_bool;
use office_core::xml::{ns, Element, XmlDoc};
use office_engine::para::Ctx;

mod ask;
mod edit;
mod make;
pub(super) use ask::{answer, iso, Ask};
pub(super) use edit::{Held, X15};
pub(crate) use make::order_in_book;

use super::controls::{bar, body, group, Font, Parts, BUTTON};
use super::filter;
use super::table_look::tinted;
use crate::dates::{self, DateSystem, DateTime};
use crate::pivots::parsed;
use crate::styles::{read_dxf, Dxf};
use crate::{numfmt, tables};

const EMU_PX: f64 = 9525.0;
/// The room around the buttons, between them, and the height of the caption with the line under it.
const PAD: f64 = 8.0;
const GAP: f64 = 3.0;
const CAPTION: f64 = 34.0;
/// The most buttons, and the most of a timeline's periods, that are drawn: more than a screen has room for.
const MAX_BUTTONS: usize = 1000;
const MAX_PERIODS: f64 = 200.0;
/// The most labels kept from a workbook's pivot caches, and how much of each.
const MAX_LABELS: usize = 200_000;
const MAX_LABEL: usize = 500;

/// What the slicers of pivot tables list, read from the workbook's pivot caches the first time one is drawn.
/// Those can be big, so only the labels of the fields that have a slicer stay, until something changes.
#[derive(Default)]
pub struct Labels(Option<Vec<PivotLabels>>);

struct PivotLabels {
    /// The slicers' own id for the cache, or else the workbook's.
    id: Option<String>,
    fields: Vec<(String, Vec<String>)>,
}

/// Puts the slicers and timelines among a group's shapes in place of the frames that name them.
pub(super) fn draw_in(doc: &Document, ctx: &mut Ctx, labels: &mut Labels, sheet: usize, el: &mut Element) {
    for e in el.elements_mut() {
        // Beside what older versions of Excel show instead, or by itself.
        let inside = if e.is(ns::MC, "AlternateContent") { drawings::understood(e) } else { None };
        let frame = inside.into_iter().flat_map(Element::elements).chain([&*e]).find(|e| drawings::slicer_of(e).is_some()).cloned();
        if let Some(frame) = frame {
            let Some(xfrm) = frame.child(ns::P, "xfrm") else { continue };
            let px = |of: &str, k: &str| xfrm.child(ns::A, of).and_then(|e| e.attr(k)?.parse::<f64>().ok()).unwrap_or(0.0) / EMU_PX;
            let (off, size) = ((px("off", "x"), px("off", "y")), (px("ext", "cx"), px("ext", "cy")));
            let Some(mut drawn) = shape(doc, ctx, labels, sheet, &frame, size) else { continue };
            // One that's hidden stays hidden.
            let named = frame.child(ns::P, "nvGraphicFramePr").and_then(|n| n.child(ns::P, "cNvPr"));
            if let Some(hidden) = named.and_then(|n| n.attr("hidden")) {
                if let Some(e) = drawn.child_mut(ns::P, "nvGrpSpPr").and_then(|n| n.child_mut(ns::P, "cNvPr")) {
                    e.set_attr("", "hidden", hidden);
                }
            }
            if let Some(xfrm) = drawn.child_mut(ns::P, "grpSpPr").and_then(|p| p.child_mut(ns::A, "xfrm")) {
                let point = |local: &str, names: [&str; 2], at: (f64, f64)| {
                    let emu = |v: f64| ((v * EMU_PX).round() as i64).to_string();
                    Element::new(ns::A, local).with_attr("", names[0], emu(at.0)).with_attr("", names[1], emu(at.1))
                };
                let children = std::mem::take(&mut xfrm.children);
                xfrm.push(point("off", ["x", "y"], off));
                xfrm.push(point("ext", ["cx", "cy"], size));
                xfrm.children.extend(children);
            }
            *e = drawn;
        } else {
            draw_in(doc, ctx, labels, sheet, e);
        }
    }
}

/// The slicer or timeline in `frame`, on sheet `sheet`, as a slide's group `w` by `h` pixels.
pub(super) fn shape(
    doc: &Document,
    ctx: &mut Ctx,
    labels: &mut Labels,
    sheet: usize,
    frame: &Element,
    (w, h): (f64, f64),
) -> Option<Element> {
    let named = drawings::slicer_of(frame)?;
    self::named(doc, ctx, labels, sheet, named.attr("name")?, named.local == "timeslicer", None, (w, h))
}

/// A sheet's slicers and timelines, back to front.
pub(super) fn frames_of(s: &Sheet) -> Vec<frames::Frame> {
    s.origin.get().map(frames::all).unwrap_or_default()
}

/// What a slicer is made of: how it looks, and its cache, each with the part it's in.
#[derive(Clone)]
pub(super) struct Made {
    views: Arc<XmlDoc>,
    view_part: String,
    /// Its place in `views`.
    at: usize,
    pub cache: Arc<XmlDoc>,
    pub cache_part: String,
}

impl Made {
    pub fn find(doc: &Document, sheet: usize, name: &str, timeline: bool) -> Option<Made> {
        let kind = if timeline { "timeline" } else { "slicer" };
        let pkg = doc.package.as_ref()?;
        let Body::Workbook { sheets } = &doc.body else { return None };
        let is = |e: &Element, name: &str| e.attr("name").is_some_and(|n| n.to_lowercase() == name.to_lowercase());
        let (view_part, views) = find(pkg, sheets.get(sheet)?.part.as_deref()?, kind, |root| root.elements().any(|e| is(e, name)))?;
        let (at, view) = views.root.elements().enumerate().find(|(_, e)| is(e, name))?;
        let own = view.attr("cache")?.to_string();
        let (cache_part, cache) = find(pkg, &pkg.main_part().ok()?, &format!("{kind}Cache"), |root| is(root, &own))?;
        Some(Made { views, view_part, at, cache, cache_part })
    }

    fn view(&self) -> &Element {
        self.views.root.elements().nth(self.at).expect("found there")
    }
}

/// The slicer or timeline called `name` on sheet `sheet`, as a slide's group `w` by `h` pixels, scrolled to
/// `from` if someone did.
#[allow(clippy::too_many_arguments)]
pub(super) fn named(
    doc: &Document,
    ctx: &mut Ctx,
    labels: &mut Labels,
    sheet: usize,
    name: &str,
    timeline: bool,
    from: Option<u32>,
    (w, h): (f64, f64),
) -> Option<Element> {
    let made = Made::find(doc, sheet, name, timeline)?;
    let (view, cache) = (made.view(), &made.cache);
    let pkg = doc.package.as_ref()?;
    let kind = if timeline { "timeline" } else { "slicer" };
    let looks = Looks::read(doc, kind, view.attr("style"));
    let mut parts = Parts(Vec::new());
    let d = &mut Drawer { doc, ctx, parts: &mut parts, looks };
    if w > 2.0 * PAD && h > 2.0 * PAD {
        if kind == "slicer" {
            d.slicer(view, items(doc, pkg, labels, &cache.root, view).unwrap_or_default(), from, (w, h));
        } else {
            d.timeline(view, &cache.root, from, (w, h));
        }
    }
    Some(group(parts, (w, h)))
}

/// The first of a part's related parts of one kind that `is` it.
fn find(pkg: &Package, source: &str, kind: &str, is: impl Fn(&Element) -> bool) -> Option<(String, Arc<XmlDoc>)> {
    let parts = pkg.related(source, kind).ok()?;
    parts.into_iter().find_map(|(_, part)| pkg.xml_shared(&part).ok().filter(|xml| is(&xml.root)).map(|xml| (part, xml)))
}

/// The first element called `local`, in any namespace, in `el`.
fn within<'a>(el: &'a Element, local: &str) -> Option<&'a Element> {
    el.elements().find_map(|e| if e.local == local { Some(e) } else { within(e, local) })
}

fn on(el: &Element, k: &str, or: bool) -> bool {
    el.attr(k).and_then(parse_bool).unwrap_or(or)
}

// ---- items ----

/// One of a slicer's buttons.
struct Item<'a> {
    label: Cow<'a, str>,
    /// What tells it from the others: its label in a table, and its place in a pivot cache.
    key: Cow<'a, str>,
    picked: bool,
    /// Whether anything has it in what the other slicers and filters leave.
    data: bool,
}

/// A slicer's items, as they're listed.
fn items<'a>(doc: &Document, pkg: &Package, labels: &'a mut Labels, cache: &'a Element, view: &Element) -> Option<Vec<Item<'a>>> {
    let (mut out, says) = if let Some(of) = within(cache, "tableSlicerCache") {
        (table_items(doc, pkg, of)?, of)
    } else if let Some(tabular) = within(cache, "tabular") {
        (pivot_items(labels.of(doc, pkg, tabular.attr("pivotCacheId")?, cache.attr("sourceName")?)?, tabular)?, tabular)
    } else {
        olap_items(within(cache, "olap")?, parsed::<u32>(view, "level"))?
    };
    if within(cache, "slicerCacheHideItemsWithNoData").is_some() {
        out.retain(|i| i.data);
    }
    match says.attr("crossFilter") {
        Some("none") => out.iter_mut().for_each(|i| i.data = true),
        Some("showItemsWithNoData") => {}
        // Those with data go first.
        _ => out.sort_by_key(|i| !i.data),
    }
    for i in out.iter_mut().filter(|i| i.label.is_empty()) {
        i.label = "(blank)".into();
    }
    Some(out)
}

/// The values in a table's column, picked by the table's filter.
fn table_items(doc: &Document, pkg: &Package, of: &Element) -> Option<Vec<Item<'static>>> {
    let Body::Workbook { sheets } = &doc.body else { return None };
    let desc = of.attr("sortOrder") == Some("descending");
    let values = sheets.iter().find_map(|s| {
        tables::parts(pkg, s).into_iter().find_map(|(_, part)| {
            let xml = pkg.xml_shared(&part).ok().filter(|x| x.root.attr("id") == of.attr("tableId"))?;
            let mut columns = xml.root.child(ns::X, "tableColumns")?.children_named(ns::X, "tableColumn");
            let index = columns.position(|c| c.attr("id") == of.attr("column"))?;
            filter::column_values(doc, s, &xml.root, index as u32, desc)
        })
    })?;
    Some(values.into_iter().map(|v| Item { key: v.label.clone().into(), label: v.label.into(), picked: v.on, data: v.left }).collect())
}

/// The items of a pivot table's field. The slicer has them in order, each by its place in the pivot cache.
fn pivot_items<'a>(labels: &'a [String], tabular: &Element) -> Option<Vec<Item<'a>>> {
    let items = tabular.elements().find(|e| e.local == "items")?.elements();
    let one = |i: &Element| {
        let label = Cow::Borrowed(labels.get(parsed::<u32>(i, "x")? as usize)?.as_str());
        Some(Item { key: i.attr("x")?.to_string().into(), label, picked: on(i, "s", false), data: !on(i, "nd", false) })
    };
    Some(items.filter_map(one).collect())
}

impl Labels {
    /// What the items of `field` in the pivot cache `id` show.
    fn of(&mut self, doc: &Document, pkg: &Package, id: &str, field: &str) -> Option<&[String]> {
        let all = self.0.get_or_insert_with(|| read_labels(doc, pkg).unwrap_or_default());
        let mut fields = all.iter().filter(|c| c.id.as_deref() == Some(id)).flat_map(|c| &c.fields);
        fields.find(|(name, _)| name == field).map(|(_, labels)| labels.as_slice())
    }
}

fn read_labels(doc: &Document, pkg: &Package) -> Option<Vec<PivotLabels>> {
    let main = pkg.main_part().ok()?;
    let slicers = pkg.related(&main, "slicerCache").ok()?;
    let slicers = slicers.iter().filter_map(|(_, part)| Some(pkg.xml_shared(part).ok()?.root.attr("sourceName")?.to_string()));
    let sliced: HashSet<String> = slicers.collect();
    let styles = crate::excel(doc).map(|x| &x.styles);
    let mut room = MAX_LABELS;
    let mut out = Vec::new();
    for (rel, part) in pkg.related(&main, "pivotCacheDefinition").ok()? {
        let Ok(xml) = pkg.xml(&part) else { continue };
        let book = || {
            let caches = doc.origin.get()?.child(ns::X, "pivotCaches")?;
            caches.elements().find(|c| c.attr_ns(ns::R, "id") == Some(&*rel.id))?.attr("cacheId")
        };
        // Excel 2010 gives a cache another id for its slicers.
        let own = xml.root.child(ns::X, "extLst").and_then(|l| within(l, "pivotCacheDefinition")).and_then(|e| e.attr("pivotCacheId"));
        let mut fields = Vec::new();
        for field in xml.root.child(ns::X, "cacheFields").into_iter().flat_map(Element::elements) {
            let Some(name) = field.attr("name").filter(|n| sliced.contains(*n)) else { continue };
            let grouped = field.child(ns::X, "fieldGroup").and_then(|g| g.child(ns::X, "groupItems"));
            let Some(shared) = grouped.or_else(|| field.child(ns::X, "sharedItems")) else { continue };
            let code = parsed::<u32>(field, "numFmtId").filter(|n| *n != 0).and_then(|n| Some(styles?.number_format(n)));
            let labels: Vec<String> =
                shared.elements().take(room).map(|e| shared_text(e, code).chars().take(MAX_LABEL).collect()).collect();
            room -= labels.len();
            fields.push((name.to_string(), labels));
        }
        out.push(PivotLabels { id: own.or_else(book).map(str::to_string), fields });
    }
    Some(out)
}

/// What an item of a pivot cache shows.
fn shared_text(e: &Element, code: Option<&str>) -> String {
    let v = e.attr("c").or_else(|| e.attr("v")).unwrap_or_default();
    let show = |n: f64, code: &str| numfmt::format(&Value::Number(n), code, DateSystem::From1900).text;
    match e.local.as_str() {
        "n" => v.parse().map_or_else(|_| v.to_string(), |n| show(n, code.unwrap_or("General"))),
        "d" => date(v).map_or_else(
            || v.to_string(),
            |d| show(dates::to_serial(d, DateSystem::From1900), code.filter(|c| numfmt::is_date_format(c)).unwrap_or("m/d/yyyy")),
        ),
        "b" => if parse_bool(v) == Some(true) { "TRUE" } else { "FALSE" }.into(),
        _ => v.to_string(),
    }
}

/// The items of one level of a data model's field, and that level.
fn olap_items(olap: &Element, level: Option<u32>) -> Option<(Vec<Item<'_>>, &Element)> {
    let levels: Vec<&Element> = olap.elements().find(|e| e.local == "levels")?.elements().collect();
    let level = level.and_then(|n| levels.get(n as usize)).or_else(|| levels.iter().find(|l| within(l, "i").is_some()))?;
    let picked: HashSet<&str> =
        olap.elements().filter(|e| e.local == "selections").flat_map(Element::elements).filter_map(|s| s.attr("n")).collect();
    let items = || {
        level.elements().filter(|e| e.local == "ranges").flat_map(Element::elements).flat_map(Element::elements).filter(|e| e.local == "i")
    };
    let chosen = |i: &Element| i.attr("n").is_some_and(|n| picked.contains(n));
    // Everything is picked as the one member they're all in, which has a name and no key (`[Date].[Year].[All]`).
    let all = picked.iter().all(|n| !n.contains("&[")) && !items().any(chosen);
    let items = items().map(|i| Item {
        key: i.attr("n").unwrap_or_default().into(),
        label: i.attr("c").unwrap_or_default().into(),
        picked: all || chosen(i),
        data: !on(i, "nd", false),
    });
    Some((items.collect(), level))
}

// ---- looks ----

/// How a part of one looks.
#[derive(Clone)]
struct Look {
    font: Font,
    fill: Option<String>,
    line: Option<String>,
}

/// A style's parts by name (`selectedItemWithData`), over the whole's.
struct Looks {
    whole: Look,
    parts: Vec<(String, Look)>,
}

impl Looks {
    /// The style called `name`, one of the workbook's own or of Excel's, or else the usual one.
    fn read(doc: &Document, kind: &str, name: Option<&str>) -> Looks {
        let theme = doc.theme.as_ref();
        let hex = |c: &Color| c.resolve(&|n| theme?.scheme_color(n)).rgb.hex();
        let styles = crate::excel(doc).map(|x| &x.styles);
        let normal = styles.and_then(|s| s.normal_font());
        let plain = Look {
            font: Font {
                face: normal.and_then(|f| f.name.clone()).unwrap_or_else(|| super::DEFAULT_FONT.into()),
                size: normal.and_then(|f| f.size).unwrap_or(super::DEFAULT_PT),
                color: hex(&Color::scheme("dk1")),
                bold: false,
                italic: false,
            },
            fill: None,
            line: None,
        };
        // A fill and a line are a part's own. Its font is the whole's where it doesn't say.
        let over = |under: &Look, (dxf, el): &(Dxf, Option<&Element>)| {
            let font = el.and_then(|e| e.elements().find(|c| c.local == "font"));
            let says = |local: &str| font.and_then(|f| f.elements().find(|c| c.local == local)).and_then(|e| e.attr("val"));
            let gradient = el.and_then(|e| within(e, "stop")).and_then(|s| s.elements().next()).and_then(read_color);
            let sides = [&dxf.border.bottom, &dxf.border.left, &dxf.border.top, &dxf.border.right];
            let line = sides.into_iter().find(|s| s.style.is_some());
            let base = &under.font;
            Look {
                font: Font {
                    face: says("name").map_or_else(|| base.face.clone(), str::to_string),
                    size: says("sz").and_then(|v| v.parse().ok()).filter(|v| (1.0..=409.0).contains(v)).unwrap_or(base.size),
                    color: dxf.color.as_ref().map_or_else(|| base.color.clone(), hex),
                    bold: dxf.bold.unwrap_or(base.bold),
                    italic: dxf.italic.unwrap_or(base.italic),
                },
                fill: dxf.fill.as_ref().or(gradient.as_ref()).map(hex),
                line: line.map(|s| s.color.as_ref().map_or_else(|| "000000".into(), hex)),
            }
        };
        let root = styles.map(|s| s.root());
        let lists = root.and_then(|r| within(r.child(ns::X, "extLst")?, &format!("{kind}Styles")));
        let usual = lists.and_then(|l| l.attr(if kind == "slicer" { "defaultSlicerStyle" } else { "defaultTimelineStyle" }));
        let name = name.or(usual).unwrap_or_default();
        let own = root.map(|r| own_parts(r, lists, kind, name)).unwrap_or_default();
        let parts = if own.is_empty() {
            built_in(kind, name).into_iter().map(|(part, dxf)| (part.to_string(), (dxf, None))).collect()
        } else {
            own.into_iter().map(|(part, el)| (part.to_string(), (read_dxf(el), Some(el)))).collect::<Vec<_>>()
        };
        let whole = parts.iter().find(|p| p.0 == "wholeTable").map_or_else(|| plain.clone(), |p| over(&plain, &p.1));
        let parts = parts.iter().map(|(part, says)| (part.clone(), over(&whole, says))).collect();
        Looks { whole, parts }
    }

    fn get(&self, part: &str) -> Look {
        let own = self.parts.iter().find(|p| p.0 == part).map(|p| p.1.clone());
        own.unwrap_or_else(|| Look { fill: None, line: None, ..self.whole.clone() })
    }
}

/// The parts of a style the workbook has itself, each with its `dxf`. Those a table's style has too are listed
/// with those, and the rest with the slicers', which have formats of their own.
fn own_parts<'a>(root: &'a Element, lists: Option<&'a Element>, kind: &str, name: &str) -> Vec<(&'a str, &'a Element)> {
    let named = |list: Option<&'a Element>, local: &str| {
        let style = list?.elements().find(|e| e.local == local && e.attr("name") == Some(name))?;
        Some(style)
    };
    let pick = |style: Option<&'a Element>, local: String, dxfs: Option<&'a Element>| {
        let formats: Vec<&Element> = dxfs.into_iter().flat_map(Element::elements).collect();
        let mut out = Vec::new();
        fn visit<'a>(el: &'a Element, local: &str, formats: &[&'a Element], out: &mut Vec<(&'a str, &'a Element)>) {
            for e in el.elements() {
                if e.local != local {
                    visit(e, local, formats, out);
                } else if let Some(part) = e.attr("type").zip(parsed::<u32>(e, "dxfId").and_then(|i| formats.get(i as usize).copied())) {
                    out.push(part);
                }
            }
        }
        if let Some(style) = style {
            visit(style, &local, &formats, &mut out);
        }
        out
    };
    let mut out = pick(named(root.child(ns::X, "tableStyles"), "tableStyle"), "tableStyleElement".into(), root.child(ns::X, "dxfs"));
    let space = lists.and_then(|l| l.ns.clone());
    let dxfs = root.child(ns::X, "extLst").into_iter().flat_map(Element::elements).flat_map(Element::elements);
    let dxfs = dxfs.into_iter().find(|e| e.local == "dxfs" && e.ns == space);
    out.extend(pick(named(lists, &format!("{kind}Style")), format!("{kind}StyleElement"), dxfs));
    out
}

/// One of Excel's styles, which it names and doesn't store: `SlicerStyleLight1` to `6`, `Dark1` to `6` and
/// `Other1` and `2`. A timeline's are named alike, and drawn in the same colors.
fn built_in(kind: &str, name: &str) -> Vec<(&'static str, Dxf)> {
    let rgb = |hex: &str| Color::rgb(office_core::drawing::Rgb::parse(hex).unwrap());
    let digit = name.chars().last().and_then(|c| c.to_digit(10)).filter(|n| (1..=6).contains(n)).unwrap_or(1);
    let (dark, other) = (name.contains("Dark"), name.contains("Other"));
    let (text, paper) = (Color::scheme("dk1"), Color::scheme("lt1"));
    let accent = Color::scheme(&format!("accent{digit}"));
    let part = |ink: &Color, fill: Option<Color>, line: Option<Color>| {
        let mut dxf = Dxf { color: Some(ink.clone()), fill, ..Default::default() };
        if let Some(color) = line {
            dxf.border.bottom = crate::BorderSide { style: Some("thin".into()), color: Some(color) };
        }
        dxf
    };
    let edge = match (other, digit) {
        (true, 1) => tinted(&paper, -50),
        (true, _) => rgb("4F81BD"),
        _ => accent.clone(),
    };
    let whole = ("wholeTable", part(&text, None, Some(edge.clone())));
    let header = Dxf { bold: Some(true), ..part(&text, None, Some(if other && digit == 1 { tinted(&paper, -35) } else { edge.clone() })) };
    let header = ("headerRow", header);
    if kind == "timeline" {
        let gray = rgb("7F7F7F");
        return vec![
            whole,
            header,
            ("selectionLabel", part(&text, None, None)),
            ("timeLevel", part(&gray, None, None)),
            ("periodLabel1", part(&gray, None, None)),
            ("periodLabel2", part(&gray, None, None)),
            ("selectedTimeBlock", part(&text, Some(edge), None)),
            ("unselectedTimeBlock", part(&text, Some(rgb("D9D9D9")), None)),
        ];
    }
    let (black, faint, line) = (rgb("000000"), rgb("828282"), |hex: &str| Some(rgb(hex)));
    let [picked, picked_faint, left, left_faint] = if dark {
        let (soft, gray, pale) = (tinted(&accent, 60), rgb("C0C0C0"), rgb("DFDFDF"));
        [
            part(&paper, Some(accent.clone()), Some(accent.clone())),
            part(&tinted(&accent, -25), Some(soft.clone()), Some(soft)),
            part(&black, Some(gray.clone()), Some(gray)),
            part(&rgb("959595"), Some(pale.clone()), Some(pale)),
        ]
    } else {
        let fills = match (other, digit) {
            (true, 1) => [tinted(&paper, -25), tinted(&paper, -15), paper.clone(), paper.clone()],
            // The middle of a gradient that hardly changes.
            (true, _) => [rgb("B7CDEB"), rgb("DDE9F8"), rgb("F0F2F4"), rgb("F8F9FA")],
            _ => [tinted(&accent, 60), tinted(&accent, 80), rgb("FFFFFF"), rgb("FFFFFF")],
        };
        let [a, b, c, d] = fills.map(Some);
        [part(&black, a, line("999999")), part(&faint, b, line("CCCCCC")), part(&black, c, line("CCCCCC")), part(&faint, d, line("E0E0E0"))]
    };
    vec![
        whole,
        header,
        ("selectedItemWithData", picked),
        ("selectedItemWithNoData", picked_faint),
        ("unselectedItemWithData", left),
        ("unselectedItemWithNoData", left_faint),
    ]
}

// ---- drawing ----

struct Drawer<'a, 'c> {
    doc: &'a Document,
    ctx: &'a mut Ctx<'c>,
    parts: &'a mut Parts,
    looks: Looks,
}

impl Drawer<'_, '_> {
    /// The box, and the caption at the top of it. Gives where the caption ends.
    fn frame(&mut self, view: &Element, shows: bool, line: bool, (w, h): (f64, f64)) -> f64 {
        let whole = self.looks.whole.clone();
        self.parts.preset((0.5, 0.5, w - 1.0, h - 1.0), "rect", Some(whole.fill.as_deref().unwrap_or("FFFFFF")), whole.line.as_deref());
        if !shows {
            return PAD;
        }
        let look = self.looks.get("headerRow");
        if look.fill.is_some() {
            self.parts.preset((1.0, 1.0, w - 2.0, CAPTION - 6.0), "rect", look.fill.as_deref(), None);
        }
        if let Some(color) = look.line.as_deref().filter(|_| line) {
            self.parts.preset((PAD, CAPTION - 6.0, w - 2.0 * PAD, 1.0), "rect", Some(color), None);
        }
        self.text(view.attr("caption").unwrap_or_default(), &look.font, "l", (PAD - 4.0, 1.0, w - 2.0 * PAD + 4.0, CAPTION - 7.0));
        CAPTION
    }

    /// A line of text in a box, in the middle from top to bottom, cut short where it doesn't fit.
    fn text(&mut self, text: &str, font: &Font, align: &str, at: (f64, f64, f64, f64)) {
        const INSET: f64 = 4.0;
        let mut format = crate::CellFormat::default();
        (format.font.name, format.font.size) = (Some(font.face.clone()), Some(font.size));
        (format.font.bold, format.font.italic) = (font.bold, font.italic);
        let style = super::style_of(self.doc, self.ctx.styles, self.ctx.measure, &format);
        // With a little left over for what a line needs over its letters' width.
        let room = at.2 - INSET - 3.0;
        // More than any button has room for.
        let text: Vec<char> = text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(MAX_LABEL).collect();
        let cut = |n: usize| format!("{}…", text[..n].iter().collect::<String>().trim_end());
        let mut shown: String = text.iter().collect();
        if self.ctx.text_width(style, &shown) > room {
            // The most letters that fit, found by halves.
            let (mut fits, mut over) = (0, text.len());
            while over - fits > 1 {
                let half = (fits + over) / 2;
                if self.ctx.text_width(style, &cut(half)) > room {
                    over = half;
                } else {
                    fits = half;
                }
            }
            shown = cut(fits);
        }
        self.parts.text(at, body(&[vec![(shown, font.clone())]], font, align, "ctr", if align == "l" { INSET } else { 0.0 }));
    }

    fn slicer(&mut self, view: &Element, items: Vec<Item<'_>>, from: Option<u32>, (w, h): (f64, f64)) {
        self.frame(view, on(view, "showCaption", true), true, (w, h));
        let Some(b) = Buttons::of(view, items.len(), from, (w, h)) else { return };
        let looks = ["selectedItemWithData", "selectedItemWithNoData", "unselectedItemWithData", "unselectedItemWithNoData"]
            .map(|part| self.looks.get(part));
        for (i, item) in items.iter().enumerate().skip(b.first * b.columns).take(b.shown.saturating_mul(b.columns).min(MAX_BUTTONS)) {
            let look = &looks[usize::from(!item.picked) * 2 + usize::from(!item.data)];
            let (x, y, wide, row) = b.at(i);
            self.parts.preset((x + 0.5, y + 0.5, wide - 1.0, row - 1.0), "rect", look.fill.as_deref(), look.line.as_deref());
            self.text(&item.label, &look.font, "l", (x, y, wide, row));
        }
        if b.past > 0 {
            let along = b.first as f64 / b.past as f64;
            bar(self.parts, (w - BUTTON - 2.0, b.top, BUTTON - 2.0, h - b.top - PAD), Some(along));
        }
    }

    fn timeline(&mut self, view: &Element, cache: &Element, from: Option<u32>, (w, h): (f64, f64)) {
        let top = self.frame(view, on(view, "showHeader", true), false, (w, h));
        let picked = dates_in(cache, "selection");
        let level = |k: &str| Level::of(parsed::<u32>(view, k).unwrap_or(2));
        let shown = level("level");
        let labels = [("selectionLabel", on(view, "showSelectionLabel", true)), ("timeLevel", on(view, "showTimeLevel", true))];
        if labels[0].1 {
            let look = self.looks.get(labels[0].0);
            let says = picked.map_or_else(|| "All Periods".to_string(), |(a, b)| level("selectionLevel").says(a, b));
            self.text(&says, &look.font, "l", (PAD - 4.0, top, (w - 2.0 * PAD) * 0.65, 18.0));
        }
        if labels[1].1 {
            let look = self.looks.get(labels[1].0);
            self.text(shown.name(), &look.font, "r", (w * 0.6, top, w * 0.4 - PAD - 12.0, 18.0));
            self.parts.pointer((w - PAD - 5.0, top + 9.0), 8.0, 2, &look.font.color);
        }
        let Some(p) = Periods::of(view, cache, from, (w, h)) else { return };
        let (one, two) = (self.looks.get("periodLabel1"), self.looks.get("periodLabel2"));
        let blocks = ["selectedTimeBlock", "unselectedTimeBlock"].map(|part| self.looks.get(part));
        let picked = picked.map(|(a, b)| shown.index(a)..=shown.index(b));
        for i in p.first..(p.first + p.fits).min(p.end) {
            let (x, y, wide, tall) = p.at(i);
            let (over, own) = shown.labels(i, i == p.first);
            // Over the periods in it, so it can be longer than one of them.
            self.text(&over, &one.font, "l", (x - 4.0, p.top, (w - PAD - x).min(WIDE * 2.0), 16.0));
            self.text(&own, &two.font, "l", (x - 4.0, p.top + 15.0, WIDE + 4.0, 16.0));
            let look = &blocks[usize::from(!picked.as_ref().is_some_and(|p| p.contains(&i)))];
            self.parts.preset((x, y, wide, tall), "rect", look.fill.as_deref(), look.line.as_deref());
        }
        let below = p.top + 32.0 + p.tall;
        let more = p.end - p.from - p.fits;
        if on(view, "showHorizontalScrollbar", true) && more > 0 && h - below > BUTTON {
            let along = (p.first - p.from) as f64 / more as f64;
            bar(self.parts, (PAD, h - BUTTON - 2.0, w - 2.0 * PAD, BUTTON - 2.0), Some(along));
        }
    }
}

// ---- where things are in one ----

/// Where a slicer's buttons are.
struct Buttons {
    top: f64,
    row: f64,
    wide: f64,
    columns: usize,
    /// The rows of them that fit, the first that shows, and how many more there are than fit.
    shown: usize,
    first: usize,
    past: usize,
}

impl Buttons {
    fn of(view: &Element, items: usize, from: Option<u32>, (w, h): (f64, f64)) -> Option<Buttons> {
        let top = if on(view, "showCaption", true) { CAPTION } else { PAD };
        let row = (parsed::<u32>(view, "rowHeight").unwrap_or(241_300) as f64 / EMU_PX).clamp(4.0, 1000.0);
        let columns = parsed::<u32>(view, "columnCount").unwrap_or(1).clamp(1, 1000) as usize;
        let shown = (((h - top - PAD + GAP) / (row + GAP)) as usize).max(1);
        let past = items.div_ceil(columns).saturating_sub(shown);
        let first = from.map_or_else(|| parsed::<u32>(view, "startItem").unwrap_or(0) as usize / columns, |n| n as usize).min(past);
        let right = w - PAD - if past > 0 { BUTTON } else { 0.0 };
        let wide = (right - PAD - GAP * (columns - 1) as f64) / columns as f64;
        (wide >= 4.0).then_some(Buttons { top, row, wide, columns, shown, first, past })
    }

    /// The box of the button for item `i`.
    fn at(&self, i: usize) -> (f64, f64, f64, f64) {
        let line = i / self.columns - self.first;
        let x = PAD + (i % self.columns) as f64 * (self.wide + GAP);
        (x, self.top + line as f64 * (self.row + GAP), self.wide, self.row)
    }
}

/// How wide each of a timeline's periods is.
const WIDE: f64 = 48.0;

/// Where a timeline's periods are.
struct Periods {
    level: Level,
    /// The first there is, and the one after the last.
    from: i64,
    end: i64,
    /// How many fit, and the first that shows.
    fits: i64,
    first: i64,
    /// Where their labels start, and how tall their blocks are.
    top: f64,
    tall: f64,
}

impl Periods {
    fn of(view: &Element, cache: &Element, scrolled: Option<u32>, (w, h): (f64, f64)) -> Option<Periods> {
        let level = Level::of(parsed::<u32>(view, "level").unwrap_or(2));
        let mut top = if on(view, "showHeader", true) { CAPTION } else { PAD };
        if on(view, "showSelectionLabel", true) || on(view, "showTimeLevel", true) {
            top += 22.0;
        }
        let picked = dates_in(cache, "selection");
        let (a, b) = dates_in(cache, "bounds").or(picked)?;
        let (from, end) = (level.index(a), level.index(b));
        // The bounds end where the first period after them starts.
        let end = if level.start(end) == (b.year, b.month, b.day) { end } else { end + 1 }.max(from + 1);
        let fits = ((w - 2.0 * PAD) / WIDE).clamp(1.0, MAX_PERIODS) as i64;
        let saved = || view.attr("scrollPosition").and_then(date).or(picked.map(|p| p.0)).map_or(from, |d| level.index(d));
        let first = scrolled.map_or_else(saved, |n| from + i64::from(n)).min(end - fits).max(from);
        Some(Periods { level, from, end, fits, first, top, tall: (h - top - 32.0 - PAD - BUTTON).clamp(8.0, 24.0) })
    }

    /// The box of a period's block.
    fn at(&self, i: i64) -> (f64, f64, f64, f64) {
        (PAD + (i - self.first) as f64 * WIDE, self.top + 32.0, WIDE - 1.0, self.tall)
    }
}

/// What a slicer's cache says is picked: the places of items in the pivot cache, or the first and last day.
pub(super) enum Picked {
    All,
    Items(Vec<u32>),
    Days(Option<(String, String)>),
}

pub(super) fn picked(cache: &Element) -> Picked {
    if cache.local == "timelineCacheDefinition" {
        return Picked::Days(dates_in(cache, "selection").map(|(a, b)| (iso(a), iso(b))));
    }
    let items = within(cache, "items").into_iter().flat_map(Element::elements);
    Picked::Items(items.filter(|i| on(i, "s", false)).filter_map(|i| parsed::<u32>(i, "x")).collect())
}

/// The names of the styles there are for slicers or timelines: the workbook's own, then Excel's.
fn style_names(doc: &Document, kind: &str) -> Vec<String> {
    let root = crate::excel(doc).map(|x| x.styles.root());
    let lists = root.and_then(|r| within(r.child(ns::X, "extLst")?, &format!("{kind}Styles")));
    let own = lists.into_iter().flat_map(Element::elements).filter_map(|s| s.attr("name").map(str::to_string));
    let prefix = if kind == "timeline" { "TimeSlicerStyle" } else { "SlicerStyle" };
    let mut out: Vec<String> = own.collect();
    for (shade, count) in [("Light", 6), ("Dark", 6), ("Other", if kind == "timeline" { 0 } else { 2 })] {
        out.extend((1..=count).map(|n| format!("{prefix}{shade}{n}")).filter(|n| !out.contains(n)).collect::<Vec<_>>());
    }
    out
}

/// A timeline's `selection`, or its `bounds`.
fn dates_in(cache: &Element, local: &str) -> Option<(DateTime, DateTime)> {
    let e = within(cache, local)?;
    Some((date(e.attr("startDate")?)?, date(e.attr("endDate")?)?))
}

// ---- dates ----

/// `2026-08-01T00:00:00`.
fn date(text: &str) -> Option<DateTime> {
    let mut parts = text.split('T').next()?.splitn(3, '-').map(|v| v.parse::<u32>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    ((1900..=9999).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)).then(|| DateTime::date(year as i32, month, day))
}

/// How long each of a timeline's periods is.
#[derive(Copy, Clone, PartialEq)]
enum Level {
    Years,
    Quarters,
    Months,
    Days,
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

impl Level {
    fn of(n: u32) -> Level {
        [Level::Years, Level::Quarters, Level::Months, Level::Days].get(n as usize).copied().unwrap_or(Level::Months)
    }

    fn name(self) -> &'static str {
        match self {
            Level::Years => "YEARS",
            Level::Quarters => "QUARTERS",
            Level::Months => "MONTHS",
            Level::Days => "DAYS",
        }
    }

    /// The period a date is in, counted from any fixed one.
    fn index(self, d: DateTime) -> i64 {
        let month = i64::from(d.year) * 12 + i64::from(d.month) - 1;
        match self {
            Level::Years => month / 12,
            Level::Quarters => month / 3,
            Level::Months => month,
            Level::Days => dates::to_serial(d, DateSystem::From1900) as i64,
        }
    }

    /// The year, month and day a period starts.
    fn start(self, i: i64) -> (i32, u32, u32) {
        let month = match self {
            Level::Years => i * 12,
            Level::Quarters => i * 3,
            Level::Months => i,
            Level::Days => {
                let d = dates::from_serial(i as f64, DateSystem::From1900).unwrap_or_else(|| DateTime::date(1900, 1, 1));
                return (d.year, d.month, d.day);
            }
        };
        ((month / 12) as i32, (month % 12) as u32 + 1, 1)
    }

    /// A period's first day and its last.
    fn days(self, i: i64) -> (DateTime, DateTime) {
        let day = |(y, m, d): (i32, u32, u32)| DateTime::date(y, m, d);
        let (first, next) = (day(self.start(i)), day(self.start(i + 1)));
        let last = dates::from_serial(dates::to_serial(next, DateSystem::From1900) - 1.0, DateSystem::From1900);
        (first, last.unwrap_or(first))
    }

    /// What's written over a period: what it's in, where that starts or is the `first` shown, and its own name.
    fn labels(self, i: i64, first: bool) -> (String, String) {
        let (year, month, day) = self.start(i);
        let new = |starts: bool, text: String| if starts || first { text } else { String::new() };
        let name = MONTHS[month as usize - 1].to_uppercase();
        match self {
            Level::Years => (String::new(), year.to_string()),
            Level::Quarters => (new(month == 1, year.to_string()), format!("Q{}", month / 3 + 1)),
            Level::Months => (new(month == 1, year.to_string()), name),
            Level::Days => (new(day == 1, format!("{name} {year}")), day.to_string()),
        }
    }

    /// What a range is called: `Aug - Oct 2026`.
    fn says(self, from: DateTime, to: DateTime) -> String {
        let part = |d: DateTime| match self {
            Level::Years => d.year.to_string(),
            Level::Quarters => format!("Q{}", (d.month - 1) / 3 + 1),
            Level::Months => MONTHS[d.month as usize - 1].to_string(),
            Level::Days => format!("{} {}", MONTHS[d.month as usize - 1], d.day),
        };
        let (a, b) = (part(from), part(to));
        match self {
            Level::Years if a == b => a,
            Level::Years => format!("{a} - {b}"),
            _ if from.year != to.year => format!("{a} {} - {b} {}", from.year, to.year),
            _ if a == b => format!("{a} {}", to.year),
            _ => format!("{a} - {b} {}", to.year),
        }
    }
}
