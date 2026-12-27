//! A slide owns its chart edits. Patch only the edited fields of the original Office part.
//! The embedded sheet and the chart's cached points must agree when PowerPoint refreshes it.
use crate::formats::{
    common::{name_by_bytes, Out},
    xlsx,
};
use crate::model::{parse_ref, Body, CellRef, ChartEdit, ChartField, Frame, FrameContent, Value};
use crate::opc::{
    content_types::types,
    names,
    rels::{Relationship, Relationships},
    Package,
};
use crate::xml::{
    ns::{self, A, C, CX},
    Element, Node, XmlDoc,
};
use crate::{Error, Result};
use std::sync::Arc;

pub fn edited(pkg: &Package, target: &str, edits: &[ChartEdit]) -> Option<Arc<XmlDoc>> {
    let mut xml = pkg.xml_shared(target).ok()?;
    if !edits.is_empty() {
        patch(&mut Arc::make_mut(&mut xml).root, edits)?;
    }
    Some(xml)
}

struct CellChange {
    sheet: String,
    at: CellRef,
    value: Value,
}

fn cell(f: &str, i: usize, value: Value, horizontal: Option<bool>) -> Option<CellChange> {
    let (mut sheet, range) = parse_ref(f)?;
    if let Some((_, name)) = sheet.rsplit_once(']') {
        sheet = name.to_owned();
    }
    let mut at = range.start;
    // The first cached level holds leaf labels. In a rectangular reference these
    // occupy the last column, or the last row when the values run across.
    if range.start.row != range.end.row && range.start.col != range.end.col {
        if horizontal? {
            at.row = range.end.row;
        } else {
            at.col = range.end.col;
        }
    }
    if at.row == range.end.row {
        at.col = at.col.checked_add(i.try_into().ok()?)?;
    } else {
        at.row = at.row.checked_add(i.try_into().ok()?)?;
    }
    range.contains(at).then_some(CellChange { sheet, at, value })
}

fn title(chart: &mut Element, ns: &str, text: &str) {
    let order: &[&[&str]] = &[&["title"], &["autoTitleDeleted"], &["pivotFmts", "view3D", "floor", "sideWall", "backWall", "plotArea"]];
    if text.is_empty() {
        chart.remove_children(ns, "title");
    } else {
        let mut title = chart.child(ns, "title").cloned().unwrap_or_else(|| Element::new(ns, "title"));
        let mut p = Element::new(A, "p");
        let mut run = Element::new(A, "r");
        if let Some(first) = title.descendant(A, "p") {
            if let Some(pr) = first.child(A, "pPr") {
                p.push(pr.clone());
            }
            if let Some(pr) = first.descendant(A, "rPr") {
                run.push(pr.clone());
            }
        }
        run.push(Element::new(A, "t").with_text(text));
        p.push(run);
        let rich = Element::new(ns, "rich").with_child(Element::new(A, "bodyPr")).with_child(Element::new(A, "lstStyle")).with_child(p);
        title.place(Element::new(ns, "tx").with_child(rich), &[&["tx"], &["layout", "overlay", "spPr", "txPr", "extLst"]]);
        chart.place(title, order);
    }
    if ns == C {
        chart.place(Element::new(C, "autoTitleDeleted").with_attr("", "val", if text.is_empty() { "1" } else { "0" }), order);
    }
}

const SERIES: &[&[&str]] = &[
    &["idx", "order"],
    &["tx"],
    &["spPr"],
    &["valueColors", "valueColorPositions", "invertIfNegative", "pictureOptions", "marker", "explosion"],
    &["dPt", "dataPt"],
    &["dLbls", "dataLabels", "trendline", "errBars"],
    &["cat", "xVal"],
    &["val", "yVal", "dataId", "layoutPr", "bubbleSize", "smooth", "shape", "extLst"],
];

fn fill(props: &mut Element, hex: &str) {
    let solid = Element::new(A, "solidFill").with_child(Element::new(A, "srgbClr").with_attr("", "val", hex));
    props.place(
        solid,
        &[
            &["noFill", "solidFill", "gradFill", "pattFill", "blipFill", "grpFill"],
            &["ln", "prstDash", "custDash", "round", "bevel", "miter", "effectLst", "effectDag", "scene3d", "sp3d", "extLst"],
        ],
    );
}

fn color(s: &mut Element, ns: &str, edit: &ChartEdit, line: bool) -> Option<()> {
    let hex = edit.value.trim_start_matches('#');
    if hex.len() != 6 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let point = edit.field == ChartField::PointColor;
    let series_hidden = point && s.child(C, "spPr").is_some_and(|p| p.path(A, &["ln", "noFill"]).is_some());
    let target = if point {
        let tag = if ns == C { "dPt" } else { "dataPt" };
        let index = edit.point.to_string();
        let matches = |el: &Element| el.is(ns, tag) && el.attr("idx").or_else(|| el.child(C, "idx")?.attr("val")) == Some(index.as_str());
        if !s.elements().any(matches) {
            let p = if ns == C {
                Element::new(C, tag).with_child(Element::new(C, "idx").with_attr("", "val", &index))
            } else {
                Element::new(CX, tag).with_attr("", "idx", &index)
            };
            let pos = s
                .children
                .iter()
                .position(|n| matches!(n,Node::Element(e) if SERIES[5..].iter().any(|slot|slot.contains(&e.local.as_str()))))
                .unwrap_or(s.children.len());
            s.children.insert(pos, Node::Element(p));
        }
        s.elements_mut().find(|e| matches(e))?
    } else {
        s
    };
    let order: &[&[&str]] = if point {
        &[&["idx", "invertIfNegative"], &["marker"], &["bubble3D", "explosion"], &["spPr"], &["pictureOptions", "extLst"]]
    } else {
        SERIES
    };
    if target.child(ns, "spPr").is_none() {
        target.place(Element::new(ns, "spPr"), order);
    }
    let props = target.child_mut(ns, "spPr")?;
    if line {
        let hidden = props.child(A, "ln").map_or(series_hidden, |ln| ln.child(A, "noFill").is_some());
        if !hidden {
            if props.child(A, "ln").is_none() {
                props.place(Element::new(A, "ln"), &[&["ln"], &["effectLst", "effectDag", "scene3d", "sp3d", "extLst"]]);
            }
            fill(props.child_mut(A, "ln")?, hex);
        }
        if props.child(A, "solidFill").is_some() {
            fill(props, hex);
        }
        if hidden && target.child(C, "marker").is_none() {
            target.place(Element::new(C, "marker"), order);
        }
        if let Some(marker) = target.child_mut(C, "marker") {
            if marker.child(C, "spPr").is_none() {
                marker.place(Element::new(C, "spPr"), &[&["symbol", "size"], &["spPr"], &["extLst"]]);
            }
            let props = marker.child_mut(C, "spPr")?;
            fill(props, hex);
            if props.path(A, &["ln", "noFill"]).is_none() {
                fill(props.child_or_insert(A, "ln"), hex);
            }
        }
    } else {
        fill(props, hex);
    }
    Some(())
}

fn point(cache: &mut Element, ns: &str, index: usize, value: &str) -> Option<()> {
    let count = if ns == C { cache.child(C, "ptCount").and_then(|e| e.attr("val")) } else { cache.attr("ptCount") };
    if count.and_then(|n| n.parse::<usize>().ok()).is_some_and(|n| index >= n) {
        return None;
    }
    let idx = index.to_string();
    let mut point = Element::new(ns, "pt").with_attr("", "idx", &idx);
    // Office can store sparse points in any order.
    let pos = if let Some(pos) =
        cache.children.iter().position(|node| matches!(node,Node::Element(e) if e.is(ns,"pt")&&e.attr("idx")==Some(&idx)))
    {
        if let Node::Element(old) = cache.children.remove(pos) {
            point = old;
            point.children.clear();
        }
        pos
    } else {
        cache.children.iter().position(|node|matches!(node,Node::Element(e) if e.is(ns,"extLst")||(e.is(ns,"pt")&&e.attr("idx").and_then(|v|v.parse::<usize>().ok()).is_some_and(|i|i>index)))).unwrap_or(cache.children.len())
    };
    if !value.is_empty() {
        let p = point;
        cache
            .children
            .insert(pos, Node::Element(if ns == C { p.with_child(Element::new(C, "v").with_text(value)) } else { p.with_text(value) }));
    }
    Some(())
}

fn datum(el: &mut Element, edit: &ChartEdit, cells: &mut Vec<CellChange>, horizontal: Option<bool>) -> Option<()> {
    let cx = el.in_ns(CX);
    let source = if cx {
        el
    } else {
        el.elements_mut()
            .find(|e| e.in_ns(C) && matches!(e.local.as_str(), "strRef" | "numRef" | "strLit" | "numLit" | "multiLvlStrRef"))?
    };
    let numeric = source.local.starts_with("num");
    let value = if edit.value.is_empty() {
        Value::Empty
    } else if numeric {
        Value::Number(edit.value.parse::<f64>().ok().filter(|v| v.is_finite())?)
    } else {
        Value::Text(edit.value.as_str().into())
    };
    let ns = if cx { CX } else { C };
    if let Some(f) = source.child(ns, "f").map(Element::text) {
        if let Some(change) = cell(&f, edit.point, value, horizontal) {
            cells.push(change);
        }
    }
    let cache = match source.local.as_str() {
        "strRef" => source.child_mut(C, "strCache")?,
        "numRef" => source.child_mut(C, "numCache")?,
        "multiLvlStrRef" => source.child_mut(C, "multiLvlStrCache")?.child_mut(C, "lvl")?,
        "strDim" | "numDim" => source.child_mut(CX, "lvl")?,
        _ => source,
    };
    point(cache, ns, edit.point, &edit.value)
}

/// The value dimension depends on the ChartEx layout.
pub fn dimension(d: &Element, category: bool) -> bool {
    if category {
        d.is(CX, "strDim") && d.attr("type") == Some("cat")
    } else {
        d.is(CX, "numDim") && matches!(d.attr("type"), Some("val" | "size" | "colorVal"))
    }
}

fn horizontal(formula: Option<&Element>) -> Option<bool> {
    let (_, r) = parse_ref(&formula?.text())?;
    (r.start != r.end).then_some(r.start.row == r.end.row)
}

fn patch(root: &mut Element, edits: &[ChartEdit]) -> Option<Vec<CellChange>> {
    use ChartField::*;
    let ns = if root.in_ns(CX) { CX } else { C };
    let mut cells = Vec::new();
    for edit in edits {
        if edit.point >= 100_000 || edit.series >= 256 || edit.value.len() > 32767 {
            return None;
        }
        if edit.field == TextScale {
            scale_text(root, ns, edit.value.parse().ok().filter(|k: &f64| k.is_finite() && *k > 0.0)?);
            continue;
        }
        let chart = root.child_mut(ns, "chart")?;
        if edit.field == Title {
            title(chart, ns, &edit.value);
            continue;
        }
        let plot = chart.child_mut(ns, "plotArea")?;
        let (line, s) = if ns == C {
            plot.elements_mut()
                .filter(|g| g.in_ns(C) && g.local.ends_with("Chart"))
                .flat_map(|g| {
                    let line = matches!(g.local.as_str(), "lineChart" | "line3DChart" | "scatterChart" | "stockChart")
                        || (g.local == "radarChart" && g.child(C, "radarStyle").and_then(|e| e.attr("val")) != Some("filled"));
                    g.elements_mut().filter(|s| s.is(C, "ser")).map(move |s| (line, s))
                })
                .nth(edit.series)?
        } else {
            (false, plot.child_mut(CX, "plotAreaRegion")?.elements_mut().filter(|s| s.is(CX, "series")).nth(edit.series)?)
        };
        match edit.field {
            Color | PointColor => color(s, ns, edit, line)?,
            Name => {
                if ns == C && s.path(C, &["tx", "strRef", "strCache"]).is_some() {
                    datum(s.child_mut(C, "tx")?, edit, &mut cells, None)?;
                } else {
                    let mut v = Element::new(ns, "v").with_text(&edit.value);
                    if ns == CX {
                        let mut data = Element::new(CX, "txData");
                        if let Some(f) = s.path(CX, &["tx", "txData", "f"]) {
                            if let Some(change) = cell(&f.text(), 0, crate::model::Value::Text(edit.value.as_str().into()), None) {
                                cells.push(change);
                            }
                            data.push(f.clone());
                        }
                        v = data.with_child(v);
                    }
                    s.place(Element::new(ns, "tx").with_child(v), SERIES);
                }
            }
            _ if ns == CX => {
                let id = s.child(CX, "dataId")?.attr("val")?.to_owned();
                let data = root.child_mut(CX, "chartData")?.elements_mut().find(|e| e.is(CX, "data") && e.attr("id") == Some(&id))?;
                let horizontal = horizontal(data.elements().find(|d| dimension(d, false)).and_then(|v| v.child(CX, "f")));
                let dim = data.elements_mut().find(|d| dimension(d, edit.field == Category))?;
                datum(dim, edit, &mut cells, horizontal)?;
            }
            _ => {
                let tag = match edit.field {
                    Category => {
                        if s.child(C, "xVal").is_some() {
                            "xVal"
                        } else {
                            "cat"
                        }
                    }
                    Size => "bubbleSize",
                    _ => {
                        if s.child(C, "yVal").is_some() {
                            "yVal"
                        } else {
                            "val"
                        }
                    }
                };
                let horizontal = horizontal(s.child(C, "val").and_then(|v| v.descendant(C, "f")));
                let el = s.child_mut(C, tag)?;
                let shared = el.descendant(C, "f").map(Element::text);
                datum(el, edit, &mut cells, horizontal)?;
                // Multiple series often share the same category or scatter x range.
                if let Some(f) = shared.filter(|f| !f.is_empty()) {
                    for other in
                        plot.elements_mut().flat_map(|g| g.elements_mut()).filter(|s| s.is(C, "ser")).filter_map(|s| s.child_mut(C, tag))
                    {
                        if other.descendant(C, "f").is_some_and(|e| e.text() == f) {
                            datum(other, edit, &mut Vec::new(), None)?;
                        }
                    }
                }
            }
        }
    }
    Some(cells)
}

/// Makes a chart's text `k` times as big. What sets no size is as big as the whole chart's, which is
/// 10 points when that sets none either.
fn scale_text(root: &mut Element, ns: &str, k: f64) {
    fn scale(el: &mut Element, k: f64) {
        if el.in_ns(A) && matches!(el.local.as_str(), "rPr" | "defRPr" | "endParaRPr") {
            for (name, range) in [("sz", 100.0..=400_000.0), ("spc", -400_000.0..=400_000.0)] {
                if let Some(v) = el.attr(name).and_then(|v| v.parse::<f64>().ok()) {
                    el.set_attr("", name, ((v * k).round().clamp(*range.start(), *range.end()) as i64).to_string());
                }
            }
        }
        el.elements_mut().for_each(|e| scale(e, k));
    }
    scale(root, k);
    let mut text = root.child(ns, "txPr").cloned().unwrap_or_else(|| Element::new(ns, "txPr"));
    for name in ["bodyPr", "lstStyle"] {
        text.place(text.child(A, name).cloned().unwrap_or_else(|| Element::new(A, name)), TEXT);
    }
    let p = text.child_or_insert(A, "p");
    if p.child(A, "pPr").is_none() {
        p.children.insert(0, Node::Element(Element::new(A, "pPr")));
    }
    let def = p.child_mut(A, "pPr").unwrap().child_or_insert(A, "defRPr");
    if def.attr("sz").is_none() {
        def.set_attr("", "sz", ((1000.0 * k).round().clamp(100.0, 400_000.0) as i64).to_string());
    }
    let after: &[&str] = if ns == CX {
        &["clrMapOvr", "fmtOvrs", "printSettings", "extLst"]
    } else {
        &["externalData", "printSettings", "userShapes", "extLst"]
    };
    root.place(text, &[&["chart"], &["spPr"], &["txPr"], after]);
}

const TEXT: &[&[&str]] = &[&["bodyPr"], &["lstStyle"], &["p"]];

/// Whether a layout or master shows the chart `source`.
fn on_layout(pkg: &Package, source: &str) -> bool {
    let design = |p: &&str| pkg.content_type(p).is_some_and(|t| t == types::PPTX_LAYOUT || t == types::PPTX_MASTER);
    let points = |p: &str| pkg.rels_shared(p).is_ok_and(|rels| rels.0.iter().any(|r| pkg.target(p, r).as_deref() == Some(source)));
    pkg.part_names().filter(design).any(points)
}

fn uses(frames: &[Frame], pkg: &Package, slide: Option<&str>, target: &str) -> usize {
    frames
        .iter()
        .map(|f| match &f.content {
            FrameContent::Group { frames } => uses(frames, pkg, slide, target),
            FrameContent::Raw { xml, chart_part, .. } => usize::from(
                chart_part.clone().or_else(|| super::chart_target(pkg, slide?, xml)).is_some_and(|p| p.eq_ignore_ascii_case(target)),
            ),
            _ => 0,
        })
        .sum()
}

/// A chart's workbook with `cells` changed.
fn changed_book(pkg: &Package, book: &str, cells: Vec<CellChange>) -> Result<Vec<u8>> {
    if cells.is_empty() || !book.to_lowercase().ends_with(".xlsx") && !book.to_lowercase().ends_with(".xlsm") {
        return Ok(pkg.part(book)?.to_vec());
    }
    let mut doc = xlsx::read(Package::read_arc(pkg.part_arc(book)?)?)?;
    if let Body::Workbook { sheets } = &mut doc.body {
        for change in cells {
            if let Some(sheet) = sheets.iter_mut().find(|s| s.name.eq_ignore_ascii_case(&change.sheet)) {
                let c = sheet.cell_mut(change.at);
                c.formula = None;
                c.value = change.value;
            }
        }
    }
    xlsx::write(&doc)?.to_bytes()
}

/// Saves a layout's chart as a part of its own, named by its bytes, so the one it's from stays for undo and
/// everyone's copy has the same.
fn save_beside(out: &mut Out, source: &str, xml: &XmlDoc, mut rels: Relationships, cells: Vec<CellChange>) -> Result<String> {
    let folder = names::folder(source);
    let data =
        xml.root.descendant(C, "externalData").or_else(|| xml.root.descendant(CX, "externalData")).and_then(|e| e.attr_ns(ns::R, "id"));
    let own = |r: &&mut Relationship| Some(r.id.as_str()) == data && r.is("package") && !r.external;
    if let Some(rel) = rels.0.iter_mut().find(own).filter(|_| !cells.is_empty()) {
        let book = names::resolve(source, &rel.target);
        if out.pkg.has(&book) {
            let kind = out.pkg.content_type(&book).unwrap_or_default().to_string();
            let bytes = changed_book(&out.pkg, &book, cells)?;
            let new = name_by_bytes(names::folder(&book), &[&bytes], &names::extension(&book));
            rel.target = names::relative(&format!("{folder}/chart.xml"), &new);
            out.pkg.put(&new, bytes, &kind);
        }
    }
    let new = NewChart::new(&out.pkg, source, xml, rels);
    new.put(&mut out.pkg);
    Ok(new.part)
}

/// A chart's part named by its bytes, to put in a package.
#[derive(Clone, Debug)]
pub struct NewChart {
    pub part: String,
    bytes: Vec<u8>,
    kind: String,
    rels: Relationships,
}

impl NewChart {
    fn new(pkg: &Package, source: &str, xml: &XmlDoc, rels: Relationships) -> NewChart {
        let bytes = xml.to_bytes();
        let targets: Vec<&str> = rels.0.iter().map(|r| r.target.as_str()).collect();
        let part = name_by_bytes(names::folder(source), &[&bytes, targets.join(" ").as_bytes()], "xml");
        NewChart { part, bytes, kind: pkg.content_type(source).unwrap_or(xlsx::chart::CHART_TYPE).to_string(), rels }
    }

    /// The chart `source` with its text `k` times as big.
    pub fn scaled(pkg: &Package, source: &str, k: f64) -> Option<NewChart> {
        let edit = ChartEdit { field: ChartField::TextScale, series: 0, point: 0, value: k.to_string() };
        Some(NewChart::new(pkg, source, &*edited(pkg, source, &[edit])?, pkg.rels(source).ok()?))
    }

    pub fn put(&self, pkg: &mut Package) {
        if !pkg.has(&self.part) {
            pkg.put(&self.part, self.bytes.clone(), &self.kind);
            pkg.put_rels(&self.part, &self.rels);
        }
    }
}

pub(super) fn save(out: &mut Out, source: &str, edits: &[ChartEdit]) -> Result<String> {
    let pkg = out.doc.package.as_ref().ok_or_else(|| Error::MissingPart(source.into()))?;
    let Body::Slides { slides, .. } = &out.doc.body else { unreachable!() };
    let shared = slides.iter().map(|s| uses(&s.frames, pkg, s.relationship_part(), source)).sum::<usize>() > 1 || on_layout(pkg, source);
    let mut xml = pkg.xml(source)?;
    let cells = patch(&mut xml.root, edits).ok_or_else(|| Error::Invalid("invalid chart edit".into()))?;
    let mut rels = pkg.rels(source)?;
    if out.by_bytes {
        return save_beside(out, source, &xml, rels, cells);
    }
    let target = if shared { out.pkg.unused_name(&format!("{}/chart{{}}.xml", names::folder(source))) } else { source.to_owned() };
    let data =
        xml.root.descendant(C, "externalData").or_else(|| xml.root.descendant(CX, "externalData")).and_then(|e| e.attr_ns(ns::R, "id"));
    if let Some(rel) = rels.0.iter_mut().find(|r| Some(r.id.as_str()) == data && r.is("package") && !r.external) {
        let book = names::resolve(source, &rel.target);
        let copy_book = shared
            || pkg
                .part_names()
                .filter(|&p| p != source && p.ends_with(".xml") && names::folder(p) == names::folder(source))
                .any(|p| pkg.related(p, "package").is_ok_and(|rels| rels.iter().any(|(_, t)| t == &book)));
        if pkg.has(&book) && (copy_book || !cells.is_empty()) {
            let bytes = changed_book(pkg, &book, cells)?;
            if copy_book {
                let ext = book.rsplit_once('.').map_or("xlsx", |(_, ext)| ext);
                let new = out.pkg.unused_name(&format!("ppt/embeddings/chart{{}}.{ext}"));
                out.pkg.put(
                    &new,
                    bytes,
                    pkg.content_type(&book).unwrap_or("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
                );
                rel.target = names::relative(&target, &new);
                if !shared {
                    out.pkg.put_rels(&target, &rels);
                }
            } else {
                out.pkg.replace(&book, bytes)?;
            }
        }
    }
    if shared {
        out.pkg.put_xml(&target, &xml, pkg.content_type(source).unwrap_or(xlsx::chart::CHART_TYPE));
        out.pkg.put_rels(&target, &rels);
    } else {
        out.pkg.replace(source, xml.to_bytes())?;
    }
    Ok(target)
}
