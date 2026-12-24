use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use super::props::escape;
use crate::drawing::Theme;
use crate::formats::common::{main_type, names_parts, origin_as, put_if_changed, rel_attr, Out, PartCtx};
use crate::model::{format_number, Baseline, Body, CellRef, ChartAnchor, Document, Kind, Range, Run, Sheet, SheetCell, SheetRow, Value};
use crate::opc::content_types::types;
use crate::opc::{rels::kind, Package};
use crate::xml::{ns, stream, Attr, Element, Node, XmlDoc};
use crate::{Error, Result};

/// The children of `worksheet`, in schema order.
const WORKSHEET: &[&[&str]] = &[
    &["sheetPr"],
    &["dimension"],
    &["sheetViews"],
    &["sheetFormatPr"],
    &["cols"],
    &["sheetData"],
    &["sheetCalcPr"],
    &["sheetProtection"],
    &["protectedRanges"],
    &["scenarios"],
    &["autoFilter"],
    &["sortState"],
    &["dataConsolidate"],
    &["customSheetViews"],
    &["mergeCells"],
    &["phoneticPr"],
    &["conditionalFormatting"],
    &["dataValidations"],
    &["hyperlinks"],
    &["printOptions"],
    &["pageMargins"],
    &["pageSetup"],
    &["headerFooter"],
    &["rowBreaks"],
    &["colBreaks"],
    &["customProperties"],
    &["cellWatches"],
    &["ignoredErrors"],
    &["smartTags"],
    &["drawing"],
    &["legacyDrawing"],
    &["legacyDrawingHF"],
    &["drawingHF"],
    &["picture"],
    &["oleObjects"],
    &["controls"],
    &["webPublishItems"],
    &["tableParts"],
    &["extLst"],
];

/// The shared string table being built: each distinct string once, in first-use order.
#[derive(Default)]
struct Strings {
    /// Each string's value: the workbook's own table's, then the new ones.
    values: Vec<Value>,
    plain: HashMap<std::sync::Arc<str>, usize>,
    rich: HashMap<String, usize>,
    uses: usize,
    /// How many strings the workbook's own table had.
    original: usize,
}

/// What makes two strings the same string: their text and, for rich text, each run's formatting.
pub(super) fn string_key(value: &Value) -> String {
    match value {
        Value::Rich(runs) => format!("{:?}", runs.iter().map(|r| (&r.text, &r.props)).collect::<Vec<_>>()),
        v => format!("t:{}", v.display()),
    }
}

impl Strings {
    /// Starts from the table the workbook has, as it is, so strings keep their numbers and
    /// cells that didn't change don't either. Only the values are kept: the table's markup is
    /// copied as written when it's saved.
    fn from_table(values: Vec<Value>) -> Strings {
        let mut s = Strings { plain: HashMap::with_capacity(values.len()), ..Strings::default() };
        for (idx, value) in values.iter().enumerate() {
            match value {
                Value::Text(t) => {
                    s.plain.entry(std::sync::Arc::clone(t)).or_insert(idx);
                }
                v => {
                    s.rich.entry(string_key(v)).or_insert(idx);
                }
            }
        }
        s.original = values.len();
        s.values = values;
        s
    }

    fn add(&mut self, value: &Value) -> usize {
        self.uses += 1;
        if let Value::Text(t) = value {
            if let Some(&i) = self.plain.get(t.as_ref()) {
                return i;
            }
            let idx = self.values.len();
            self.values.push(value.clone());
            self.plain.insert(std::sync::Arc::clone(t), idx);
            return idx;
        }
        let key = string_key(value);
        if let Some(&i) = self.rich.get(&key) {
            return i;
        }
        let idx = self.values.len();
        self.values.push(value.clone());
        self.rich.insert(key, idx);
        idx
    }

    /// The strings this save added, which go after the workbook's own.
    fn added(&self) -> &[Value] {
        &self.values[self.original..]
    }
}

/// `xl/sharedStrings.xml` with the strings this save added. A workbook's own table (`part`) is
/// copied as written, rich text, phonetic runs and all, with only the new entries written after
/// its last `si`; its counts are brought up to date.
fn shared_strings_part(pkg: &Package, part: Option<&str>, strings: &Strings) -> Result<Vec<u8>> {
    let count = strings.uses.max(strings.values.len()).to_string();
    let unique = strings.values.len().to_string();
    let estimate = |copied: usize| copied + strings.added().iter().map(|v| v.display().len() + 24).sum::<usize>();
    let Some(part) = part else {
        let mut sst = Element::new(ns::X, "sst");
        sst.declare(None, ns::X);
        sst.set_attr("", "count", count);
        sst.set_attr("", "uniqueCount", unique);
        let scope = sst.attrs.clone();
        return Ok(splice(XmlDoc::new(sst), estimate(0), |out| write_strings(strings.added(), &scope, out)));
    };
    let bad = |message: String| Error::Xml { part: part.to_string(), message };
    let bytes = pkg.xml_bytes_uncached(part)?;
    let hollow = stream::parse_hollow(&bytes, None).map_err(bad)?;
    let inner = hollow.inner.as_deref().unwrap_or("");
    let at = after_last_si(inner).map_err(bad)?;
    let mut doc = hollow.doc;
    doc.root.set_attr("", "count", count);
    doc.root.set_attr("", "uniqueCount", unique);
    Ok(splice(doc, estimate(inner.len()), |out| {
        out.push_str(&inner[..at]);
        write_strings(strings.added(), &hollow.scope, out);
        out.push_str(&inner[at..]);
    }))
}

/// Where new entries go in a shared string table's content: after its last `si`, before what
/// the schema puts after them (an `extLst`).
fn after_last_si(inner: &str) -> std::result::Result<usize, String> {
    let tail = inner.trim_end();
    if tail.is_empty() || tail.ends_with("</si>") {
        return Ok(inner.len());
    }
    let base = inner.as_ptr() as usize;
    let mut at = 0;
    stream::for_each_element(inner, |el| {
        let name = el[1..].split(|c: char| c.is_whitespace() || matches!(c, '>' | '/')).next().unwrap_or("");
        if name.rsplit(':').next() == Some("si") {
            at = el.as_ptr() as usize - base + el.len();
        }
        Ok(())
    })?;
    Ok(at)
}

/// Shared string entries where `scope`'s declarations are in force. Plain text is written
/// straight out when SpreadsheetML is the default namespace there; rich text as elements.
fn write_strings(values: &[Value], scope: &[Attr], out: &mut String) {
    // As `Element::to_xml_string_in` writes names: in Strict namespaces where any is declared.
    let strict = scope.iter().any(|a| a.is_ns_decl() && ns::canonical(&a.value) != a.value);
    let x = if strict { ns::strict(ns::X) } else { ns::X };
    let direct = scope.iter().rev().find(|a| a.prefix.is_none() && a.local == "xmlns").is_some_and(|a| a.value == x);
    for value in values {
        match value {
            Value::Text(text) if direct => {
                out.push_str("<si><t");
                if text.starts_with(char::is_whitespace) || text.ends_with(char::is_whitespace) {
                    out.push_str(" xml:space=\"preserve\"");
                }
                out.push('>');
                crate::xml::write::escape_text(&escape(text), out);
                out.push_str("</t></si>");
            }
            value => out.push_str(&string_item("si", value).to_xml_string_in(scope)),
        }
    }
}

/// `si` (shared) or `is` (inline): `t` for plain text, `r` runs for rich text.
fn string_item(local: &str, value: &Value) -> Element {
    let t = |text: &str| {
        let mut t = Element::new(ns::X, "t").with_text(escape(text));
        if text.starts_with(char::is_whitespace) || text.ends_with(char::is_whitespace) {
            t.set_attr(ns::XML, "space", "preserve");
        }
        t
    };
    let mut el = Element::new(ns::X, local);
    match value {
        Value::Rich(runs) => {
            for r in runs.iter() {
                let mut run = Element::new(ns::X, "r");
                if let Some(pr) = run_props(r) {
                    run.push(pr);
                }
                el.push(run.with_child(t(&r.text)));
            }
        }
        v => {
            el.push(t(&v.display()));
        }
    }
    el
}

/// A rich-text run's `rPr`, in the order SpreadsheetML's font elements go.
fn run_props(run: &Run) -> Option<Element> {
    let p = &run.props;
    if p.is_empty() {
        return None;
    }
    let val = |local: &str, v: String| Element::new(ns::X, local).with_attr("", "val", v);
    let flag = |local: &str, on: Option<bool>| on.map(|on| if on { Element::new(ns::X, local) } else { val(local, "0".into()) });
    let mut el = Element::new(ns::X, "rPr");
    let children = [
        p.font.as_ref().filter(|f| !f.starts_with('+')).map(|f| val("rFont", f.clone())),
        flag("b", p.bold),
        flag("i", p.italic),
        p.strike.map(|s| if s == crate::model::Strike::None { val("strike", "0".into()) } else { Element::new(ns::X, "strike") }),
        p.color.as_ref().map(color),
        p.size.map(|s| val("sz", format_number(s.points()))),
        // Excel's underlines; Word's others (dotted, wavy…) come out single.
        p.underline.as_ref().map(|u| match u.as_str() {
            "single" => Element::new(ns::X, "u"),
            "double" | "singleAccounting" | "doubleAccounting" | "none" => val("u", u.clone()),
            _ => val("u", "single".into()),
        }),
        p.baseline.map(|b| val("vertAlign", if b == Baseline::Superscript { "superscript" } else { "subscript" }.into())),
    ];
    for c in children.into_iter().flatten() {
        el.push(c);
    }
    Some(el)
}

/// A SpreadsheetML color: Excel's numbered theme colors and tint where it can say the color
/// that way, else the value.
pub fn color(c: &crate::drawing::Color) -> Element {
    use crate::drawing::ColorBase;
    let mut el = Element::new(ns::X, "color");
    let slot = match &c.base {
        ColorBase::Scheme { name } => {
            let name = match name.as_str() {
                "tx1" => "dk1",
                "bg1" => "lt1",
                "tx2" => "dk2",
                "bg2" => "lt2",
                n => n,
            };
            super::props::THEME_INDEX.iter().position(|s| *s == name)
        }
        _ => None,
    };
    let tint = match c.transforms.as_slice() {
        [] => Some(0.0),
        [m] if m.kind == "lumMod" => Some(m.value as f64 / 100_000.0 - 1.0),
        [m, o] if m.kind == "lumMod" && o.kind == "lumOff" => Some(o.value as f64 / 100_000.0),
        _ => None,
    };
    match (slot, tint) {
        (Some(i), Some(t)) => {
            el.set_attr("", "theme", i.to_string());
            if t != 0.0 {
                el.set_attr("", "tint", format_number(t));
            }
        }
        _ => {
            let rgb = c.resolve(&|n| Theme::office().scheme_color(n)).rgb;
            el.set_attr("", "rgb", format!("FF{}", rgb.hex()));
        }
    }
    el
}

pub fn write(doc: &Document) -> Result<Package> {
    let Body::Workbook { sheets } = &doc.body else {
        return Err(Error::Invalid("only a workbook can be saved as .xlsx".into()));
    };
    let same = doc.kind == Kind::Sheets && doc.package.is_some();
    let pkg = if same { doc.package.clone().unwrap() } else { scaffold(doc.theme.as_ref().unwrap_or(&Theme::office()))? };
    let names = sheet_names(sheets, doc.kind != Kind::Sheets)?;
    let mut out = Out::new(doc, pkg, same, "xl/media");
    let main = out.pkg.main_part()?;
    let mut workbook = out.pkg.xml(&main)?;
    if let Some(origin) = origin_as(&doc.origin, ns::X, "workbook").filter(|_| same) {
        workbook.root = origin;
    }
    let mut ctx = PartCtx::load(&out.pkg, &main)?;
    let sst_part = out.pkg.related(&main, kind::SHARED_STRINGS)?.into_iter().next().map(|(_, p)| p).filter(|p| out.pkg.has(p));
    // Sheets nobody touched are left as they are, numbers into the string table and all.
    let untouched: Vec<bool> = sheets.iter().map(|s| same && s.untouched() && s.part.as_deref().is_some_and(|p| out.pkg.has(p))).collect();
    let any_written = untouched.contains(&false);
    // Remove stale calculation dependencies through the context that will write the rels.
    if any_written {
        for rel in ctx.rels.of_kind("calcChain").cloned().collect::<Vec<_>>() {
            if let Some(part) = out.pkg.target(&main, &rel) {
                out.pkg.remove(&part);
            }
            ctx.rels.remove(&rel.id);
        }
    }
    // Loaded lazily only if a sheet actually gets written: when every sheet is untouched, the
    // existing string table stays as it is without parsing it.
    let mut strings: Option<Strings> = None;

    // Sheets that are gone.
    let kept: Vec<&str> = sheets.iter().filter_map(|s| s.part.as_deref()).filter(|_| same).collect();
    for rel in ctx.rels.of_kind(kind::WORKSHEET).cloned().collect::<Vec<_>>() {
        let Some(part) = out.pkg.target(&main, &rel) else { continue };
        if !kept.contains(&part.as_str()) {
            out.pkg.remove(&part);
            ctx.rels.remove(&rel.id);
        }
    }

    let old_list = workbook.root.child(ns::X, "sheets").cloned();
    let old_sheets: Vec<&Element> = old_list.iter().flat_map(|l| l.children_named(ns::X, "sheet")).collect();
    let worksheet_names: HashSet<_> = names.iter().map(|n| n.to_lowercase()).collect();
    for chart in old_sheets.iter().filter(|s| rel_attr(s, "id").and_then(|id| ctx.rels.get(id)).is_some_and(|r| !r.is(kind::WORKSHEET))) {
        if chart.attr("name").is_some_and(|name| worksheet_names.contains(&name.to_lowercase())) {
            return Err(Error::Invalid("worksheet name duplicates a chart sheet".into()));
        }
    }
    let mut used_ids: HashSet<u32> = old_sheets.iter().filter_map(|s| s.attr("sheetId")?.parse().ok()).collect();
    let mut next_id = 1u32;
    let mut written = HashSet::new();
    let mut list = old_list.clone().unwrap_or_else(|| Element::new(ns::X, "sheets"));
    let mut entries = Vec::new();
    for ((sheet, untouched), name) in sheets.iter().zip(untouched).zip(names) {
        let original = sheet.part.as_deref().filter(|p| same && out.pkg.has(p));
        let copy_of = original.filter(|p| written.contains(*p));
        let part = match original.filter(|_| copy_of.is_none()) {
            Some(p) => p.to_string(),
            None => {
                let part = out.pkg.unused_name("xl/worksheets/sheet{}.xml");
                if let Some(source) = copy_of {
                    let source_pkg = doc.package.as_ref().unwrap();
                    out.pkg.put(&part, source_pkg.part(source)?.to_vec(), types::XLSX_SHEET);
                    let rels = source_pkg.rels(source)?;
                    out.pkg.put_rels(&part, &rels);
                }
                part
            }
        };
        // Charts first: a sheet that gains or loses its drawing must say so itself.
        let own = same && copy_of.is_none();
        let controls = if own { super::drawings::move_controls(sheet, &mut out.pkg)? } else { Vec::new() };
        let link = super::chart::write_charts(sheet, &part, sheets, own, &controls, &mut out.pkg)?;
        let shown = origin_as(&sheet.origin, ns::X, "worksheet")
            .filter(|_| same && copy_of.is_none())
            .and_then(|o| o.child(ns::X, "drawing").and_then(|d| rel_attr(d, "id")).map(str::to_string));
        let drawing = match link {
            super::chart::DrawingLink::Same => None,
            super::chart::DrawingLink::Linked(rid) => (shown.as_deref() != Some(rid.as_str())).then_some(Some(rid)),
            super::chart::DrawingLink::Gone => shown.is_some().then_some(None),
        };
        if !untouched || drawing.is_some() || !controls.is_empty() {
            let table = match &mut strings {
                Some(s) => s,
                None => {
                    let loaded = match &sst_part {
                        Some(p) if same => Strings::from_table(super::read::shared_strings_values(&out.pkg, p)?),
                        _ => Strings::default(),
                    };
                    strings.insert(loaded)
                }
            };
            write_sheet(sheet, &part, table, same, drawing, &controls, &mut out)?;
        }
        written.insert(part.clone());
        let rid = ctx.relate(kind::WORKSHEET, &part);
        let existing = old_sheets.iter().find(|s| rel_attr(s, "id") == Some(rid.as_str())).map(|e| (*e).clone());
        let mut el = if let Some(existing) = existing {
            existing
        } else {
            while used_ids.contains(&next_id) {
                next_id = next_id.checked_add(1).ok_or_else(|| Error::Invalid("no worksheet ids remain".into()))?;
            }
            let id = next_id;
            used_ids.insert(id);
            Element::new(ns::X, "sheet").with_attr("", "name", "").with_attr("", "sheetId", id.to_string()).with_attr(
                ns::R,
                "id",
                rid.clone(),
            )
        };
        if el.attr("name") != Some(name.as_str()) {
            el.set_attr("", "name", &name);
        }
        let hidden_now = matches!(el.attr("state"), Some("hidden" | "veryHidden"));
        if hidden_now != sheet.hidden {
            crate::formats::dml::set_opt(&mut el, "state", sheet.hidden.then(|| "hidden".to_string()));
        }
        entries.push(el);
    }
    // Chart sheets aren't in the model; they keep their places, and the worksheets fill the
    // worksheets' places in order (any more go at the end).
    let rids = |list: &Element| list.children_named(ns::X, "sheet").map(|e| rel_attr(e, "id").map(str::to_string)).collect::<Vec<_>>();
    let old_rids = rids(&list);
    let mut entries = entries.into_iter();
    let mut children = Vec::new();
    for n in std::mem::take(&mut list.children) {
        match n {
            Node::Element(e) if e.is(ns::X, "sheet") => {
                let chart = rel_attr(&e, "id").and_then(|id| ctx.rels.get(id)).is_some_and(|r| !r.is(kind::WORKSHEET));
                if chart {
                    children.push(Node::Element(e));
                } else if let Some(w) = entries.next() {
                    children.push(Node::Element(w));
                }
            }
            other => children.push(other),
        }
    }
    children.extend(entries.map(Node::Element));
    list.children = children;
    let new_rids = rids(&list);
    if old_rids != new_rids {
        follow_sheet_positions(&mut workbook.root, &old_rids, &new_rids);
    }
    const WORKBOOK: &[&[&str]] = &[
        &["fileVersion"],
        &["fileSharing"],
        &["workbookPr"],
        &["workbookProtection"],
        &["bookViews"],
        &["sheets"],
        &["functionGroups"],
        &["externalReferences"],
        &["definedNames"],
        &["calcPr"],
        &["oleSize"],
        &["customWorkbookViews"],
        &["pivotCaches"],
        &["smartTagPr"],
        &["smartTagTypes"],
        &["webPublishing"],
        &["fileRecoveryPr"],
        &["webPublishObjects"],
        &["extLst"],
    ];
    workbook.root.place(list, WORKBOOK);

    // The shared strings, if anything uses them or the workbook had a table.
    // Strings are only ever added (the table keeps unused ones, as Excel's does), so a table
    // with nothing new is left alone.
    if let Some(strings) = strings {
        let had_table = sst_part.is_some();
        let sst_part = sst_part.or_else(|| (!strings.values.is_empty()).then(|| "xl/sharedStrings.xml".to_string()));
        if let Some(part) = sst_part.filter(|_| !(had_table && strings.values.len() == strings.original) || !same) {
            // The workbook's own table, which the strings started from, is copied.
            let own = (had_table && same).then_some(part.as_str());
            let xml = shared_strings_part(&out.pkg, own, &strings)?;
            out.pkg.put(&part, xml, types::XLSX_SHARED_STRINGS);
            ctx.relate(kind::SHARED_STRINGS, &part);
        }
    }
    let main_type = main_type(&out.pkg, &main, types::XLSX_MAIN);
    put_if_changed(&mut out.pkg, &main, workbook, &main_type)?;
    ctx.finish(&mut out.pkg);
    doc.properties.write(&mut out.pkg)?;
    Ok(std::mem::take(&mut out.pkg))
}

/// Excel sheet names, either validated or made from generated labels such as CSV filenames.
pub(super) fn sheet_names(sheets: &[Sheet], generated: bool) -> Result<Vec<String>> {
    let mut used = HashSet::new();
    let mut names = Vec::with_capacity(sheets.len());
    for sheet in sheets {
        let mut name = if generated {
            sheet
                .name
                .chars()
                .map(|c| if ":\\/?*[]".contains(c) { '_' } else { c })
                .collect::<String>()
                .trim_matches('\'')
                .chars()
                .take(31)
                .collect::<String>()
                .trim_end_matches('\'')
                .to_string()
        } else {
            sheet.name.clone()
        };
        if generated {
            if name.is_empty() || name.eq_ignore_ascii_case("History") {
                name = "Sheet".into();
            }
            let base = name.clone();
            let mut suffix = 2usize;
            while used.contains(&name.to_lowercase()) {
                let tail = format!(" ({suffix})");
                name = base.chars().take(31usize.saturating_sub(tail.len())).collect::<String>() + &tail;
                suffix += 1;
            }
        }
        if name.is_empty()
            // Excel counts a character it writes as `_x000A_` once.
            || super::props::unescape(&name).chars().count() > 31
            || name.chars().any(|c| ":\\/?*[]".contains(c))
            || name.starts_with('\'')
            || name.ends_with('\'')
            || name.eq_ignore_ascii_case("History")
            || !used.insert(name.to_lowercase())
        {
            return Err(Error::Invalid(format!("invalid or duplicate worksheet name {:?}", sheet.name)));
        }
        names.push(name);
    }
    Ok(names)
}

/// The ISO calendar date and optional time accepted by SpreadsheetML's date cells.
fn valid_iso_date(text: &str) -> bool {
    let b = text.as_bytes();
    let number = |s: &[u8]| s.iter().try_fold(0u32, |n, &c| c.is_ascii_digit().then(|| n * 10 + (c - b'0') as u32));
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let (Some(year), Some(month), Some(day)) = (number(&b[..4]), number(&b[5..7]), number(&b[8..10])) else {
        return false;
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => return false,
    };
    if year == 0 || day == 0 || day > days {
        return false;
    }
    if b.len() == 10 {
        return true;
    }
    if b.len() < 19 || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return false;
    }
    let (Some(h), Some(m), Some(s)) = (number(&b[11..13]), number(&b[14..16]), number(&b[17..19])) else {
        return false;
    };
    if h > 23 || m > 59 || s > 59 {
        return false;
    }
    let mut tail = &b[19..];
    if tail.first() == Some(&b'.') {
        tail = &tail[1..];
        let digits = tail.iter().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 {
            return false;
        }
        tail = &tail[digits..];
    }
    match tail {
        [] | [b'Z'] => true,
        [b'+' | b'-', h1, h2, b':', m1, m2] => {
            matches!(number(&[*h1, *h2]), Some(0..=14))
                && matches!(number(&[*m1, *m2]), Some(0..=59))
                && (&tail[1..3] != b"14" || &tail[4..] == b"00")
        }
        _ => false,
    }
}

/// Points what refers to sheets by position (sheet-scoped names, the active and first tabs)
/// at where those sheets are now. A name scoped to a sheet that's gone goes with it.
fn follow_sheet_positions(workbook: &mut Element, old: &[Option<String>], new: &[Option<String>]) {
    let moved = |i: &str| -> Option<usize> {
        let rid = old.get(i.parse::<usize>().ok()?)?.as_ref()?;
        new.iter().position(|r| r.as_ref() == Some(rid))
    };
    if let Some(names) = workbook.child_mut(ns::X, "definedNames") {
        names.children.retain_mut(|n| {
            let Node::Element(e) = n else { return true };
            let Some(i) = e.attr("localSheetId").map(str::to_string) else { return true };
            match moved(&i) {
                Some(to) => {
                    e.set_attr("", "localSheetId", to.to_string());
                    true
                }
                None => false,
            }
        });
    }
    if let Some(views) = workbook.child_mut(ns::X, "bookViews") {
        for view in views.elements_mut() {
            for attr in ["activeTab", "firstSheet"] {
                if let Some(i) = view.attr(attr).map(str::to_string) {
                    let to = moved(&i).unwrap_or(0);
                    if to == 0 {
                        view.remove_attr("", attr);
                    } else {
                        view.set_attr("", attr, to.to_string());
                    }
                }
            }
        }
    }
}

/// Where the rows go in a sheet written as text; see [`splice`].
const ROWS: &str = "office-core:rows";

/// Write rows or shared strings directly into the part, between the two sides of the
/// marker. A second copy of a whole worksheet would grow the editor's WebAssembly memory.
fn splice(mut doc: XmlDoc, estimate: usize, write_body: impl FnOnce(&mut String)) -> Vec<u8> {
    if !stream::contains_comment(&doc.root, ROWS) {
        doc.root.children = vec![Node::Comment(ROWS.into())];
    }
    let text = String::from_utf8(doc.to_bytes()).expect("the writer writes UTF-8");
    const MARKER: &str = "<!--office-core:rows-->";
    if let Some((before, after)) = text.split_once(MARKER) {
        let mut out = String::with_capacity(before.len() + estimate + after.len());
        out.push_str(before);
        write_body(&mut out);
        out.push_str(after);
        // The package holds every changed part until compression, not just this one.
        out.shrink_to_fit();
        out.into_bytes()
    } else {
        text.into_bytes()
    }
}

/// Streams a plain cell (no origin, not rich text) straight to XML without building an `Element` tree.
fn write_plain_cell(cell: &SheetCell, row_1: &str, strings: &mut Strings, out: &mut String) {
    out.push_str("<c r=\"");
    CellRef::write_column_name(cell.col, out);
    out.push_str(row_1);
    out.push('"');
    if let Some(s) = cell.style {
        let _ = write!(out, " s=\"{s}\"");
    }
    let has_formula = cell.formula.is_some();
    match &cell.value {
        Value::Empty => {
            if let Some(f) = &cell.formula {
                out.push_str("><f>");
                crate::xml::write::escape_text(f, out);
                out.push_str("</f></c>");
            } else {
                out.push_str("/>");
            }
        }
        Value::Number(n) => {
            out.push('>');
            if let Some(f) = &cell.formula {
                out.push_str("<f>");
                crate::xml::write::escape_text(f, out);
                out.push_str("</f>");
            }
            out.push_str("<v>");
            write_xlsx_number(*n, out);
            out.push_str("</v></c>");
        }
        Value::Bool(b) => {
            out.push_str(" t=\"b\">");
            if let Some(f) = &cell.formula {
                out.push_str("<f>");
                crate::xml::write::escape_text(f, out);
                out.push_str("</f>");
            }
            out.push_str(if *b { "<v>1</v></c>" } else { "<v>0</v></c>" });
        }
        Value::Error(e) => {
            out.push_str(" t=\"e\">");
            if let Some(f) = &cell.formula {
                out.push_str("<f>");
                crate::xml::write::escape_text(f, out);
                out.push_str("</f>");
            }
            out.push_str("<v>");
            crate::xml::write::escape_text(e, out);
            out.push_str("</v></c>");
        }
        Value::Text(s) if has_formula => {
            out.push_str(" t=\"str\"><f>");
            crate::xml::write::escape_text(cell.formula.as_deref().unwrap(), out);
            out.push_str("</f><v>");
            let esc = escape(s);
            crate::xml::write::escape_text(&esc, out);
            out.push_str("</v></c>");
        }
        Value::Text(s) if cell.inline_str.0 => {
            out.push_str(" t=\"inlineStr\"><is><t");
            if s.starts_with(char::is_whitespace) || s.ends_with(char::is_whitespace) {
                out.push_str(" xml:space=\"preserve\"");
            }
            out.push('>');
            let esc = escape(s);
            crate::xml::write::escape_text(&esc, out);
            out.push_str("</t></is></c>");
        }
        value @ Value::Text(_) => {
            let idx = strings.add(value);
            let _ = write!(out, " t=\"s\"><v>{idx}</v></c>");
        }
        Value::Rich(_) => unreachable!("rich text uses write_cell"),
    }
}

fn write_xlsx_number(n: f64, out: &mut String) {
    if n != 0.0 && (n.abs() >= 1e15 || n.abs() < 1e-6) {
        let _ = write!(out, "{n:E}");
    } else if n.is_finite() && n == n.trunc() && n.abs() < 1e15 {
        out.push_str(itoa::Buffer::new().format(n as i64));
    } else {
        let _ = write!(out, "{n}");
    }
}

fn write_rows(sheet: &Sheet, strings: &mut Strings, scope: &[Attr], rows: &mut String) {
    let default_x = scope.iter().rev().find(|a| a.prefix.is_none() && a.local == "xmlns").is_some_and(|a| a.value == ns::X);
    // Whether `Element::to_xml_string_in` would write names in Strict namespaces here.
    let strict = scope.iter().any(|a| a.is_ns_decl() && ns::canonical(&a.value) != a.value);
    let prefixes = prefixes(scope);
    for row in &sheet.rows {
        let row_1 = u64::from(row.index) + 1;
        if default_x && row.origin.get().is_none() {
            // Every cell address in this row ends in the same digits.
            let mut digits = itoa::Buffer::new();
            let row_1 = digits.format(row_1);
            rows.push_str("<row r=\"");
            rows.push_str(row_1);
            if row.cells.is_empty() {
                rows.push_str("\"/>");
            } else {
                rows.push_str("\">");
                for cell in &row.cells {
                    write_any_cell(cell, row.index, row_1, !strict, strings, scope, rows);
                }
                rows.push_str("</row>");
            }
            continue;
        }
        if default_x && !strict && row.origin.get().is_some_and(|o| write_row_streamed(o, row, strings, scope, &prefixes, rows)) {
            continue;
        }
        let mut r = origin_as(&row.origin, ns::X, "row").unwrap_or_else(|| Element::new(ns::X, "row"));
        r.children.retain(|n| !matches!(n, Node::Element(e) if e.is(ns::X, "c")));
        r.set_attr("", "r", row_1.to_string());
        // `spans` is an optional hint of the row's first and last columns; keep it right.
        if r.attr("spans").is_some() {
            match (row.cells.first(), row.cells.last()) {
                (Some(f), Some(l)) => r.set_attr("", "spans", format!("{}:{}", u64::from(f.col) + 1, u64::from(l.col) + 1)),
                _ => {
                    r.remove_attr("", "spans");
                }
            }
        }
        let others = std::mem::take(&mut r.children);
        for cell in &row.cells {
            r.push(write_cell(cell, CellRef::new(row.index, cell.col), strings));
        }
        // A row's extensions come after its cells.
        r.children.extend(others);
        rows.push_str(&r.to_xml_string_in(scope));
    }
}

/// Each prefix and the namespace `scope` binds it to (the last declaration wins), for the rows'
/// attributes.
fn prefixes(scope: &[Attr]) -> Vec<(&str, &str)> {
    let mut prefixes: Vec<(&str, &str)> = vec![("xml", ns::XML)];
    for a in scope.iter().filter(|a| a.prefix.as_deref() == Some("xmlns")) {
        match prefixes.iter_mut().find(|(p, _)| *p == &*a.local) {
            Some(bound) => bound.1 = &a.value,
            None => prefixes.push((&a.local, &a.value)),
        }
    }
    prefixes
}

/// Writes a row whose origin keeps markup (Excel's `x14ac:dyDescent`, a height, a style, an
/// extension) as the element writer would, without building it as elements: the start tag from
/// the origin's attributes, plain cells straight from the model, other cells and the origin's
/// other children as elements. Returns `false`, having written nothing, when the element writer
/// would declare or rename something on the row.
#[inline(never)]
fn write_row_streamed(
    origin: &Element,
    row: &SheetRow,
    strings: &mut Strings,
    scope: &[Attr],
    prefixes: &[(&str, &str)],
    out: &mut String,
) -> bool {
    if origin.prefix.is_some() || origin.ns.as_deref() != Some(ns::X) || origin.local != "row" {
        return false;
    }
    // A namespaced attribute keeps its prefix where the sheet binds that prefix to its namespace.
    let bound = |prefix: &str| prefixes.iter().find(|(p, _)| *p == prefix).map(|(_, uri)| *uri).filter(|u| !u.is_empty());
    for a in &origin.attrs {
        let kept = match a.ns.as_deref() {
            _ if a.is_ns_decl() => false,
            None => true,
            Some(uri) => a.prefix.as_deref().is_some_and(|p| bound(p) == Some(uri)),
        };
        if !kept {
            return false;
        }
    }
    // A cell in a Strict namespace makes the element writer switch to Strict names.
    if row.cells.iter().any(|c| c.origin.get().and_then(|o| o.ns.as_deref()).is_some_and(|uri| ns::canonical(uri) != uri)) {
        return false;
    }
    // The row's children besides cells (an `extLst`), which go after the cells.
    let mut others = None;
    if origin.children.iter().any(|n| !matches!(n, Node::Element(e) if e.is(ns::X, "c"))) {
        let children = origin.children.iter().filter(|n| !matches!(n, Node::Element(e) if e.is(ns::X, "c"))).cloned().collect();
        let holder = Element { prefix: None, local: origin.local.clone(), ns: origin.ns.clone(), attrs: Vec::new(), children };
        let xml = holder.to_xml_string_in(scope);
        match xml.strip_prefix("<row>").and_then(|x| x.strip_suffix("</row>")) {
            Some(inner) => others = Some(inner.to_string()),
            None => return false,
        }
    }

    let mut digits = itoa::Buffer::new();
    let row_1 = digits.format(u64::from(row.index) + 1);
    // `r` and `spans` as `Element::set_attr` and `remove_attr` change them: the first of each.
    let r_at = origin.attrs.iter().position(|a| a.ns.is_none() && !a.is_ns_decl() && a.local == "r");
    let spans_at = origin.attrs.iter().position(|a| a.ns.is_none() && !a.is_ns_decl() && a.local == "spans");
    out.push_str("<row");
    for (i, a) in origin.attrs.iter().enumerate() {
        out.push(' ');
        if Some(i) == r_at {
            out.push_str("r=\"");
            out.push_str(row_1);
            out.push('"');
            continue;
        }
        if Some(i) == spans_at {
            // `spans` is an optional hint of the row's first and last columns; keep it right.
            match (row.cells.first(), row.cells.last()) {
                (Some(f), Some(l)) => {
                    let _ = write!(out, "spans=\"{}:{}\"", u64::from(f.col) + 1, u64::from(l.col) + 1);
                }
                _ => {
                    out.pop();
                }
            }
            continue;
        }
        if let Some(p) = &a.prefix {
            out.push_str(p);
            out.push(':');
        }
        out.push_str(&a.local);
        out.push_str("=\"");
        crate::xml::write::escape_attr(&a.value, out);
        out.push('"');
    }
    if r_at.is_none() {
        out.push_str(" r=\"");
        out.push_str(row_1);
        out.push('"');
    }
    if row.cells.is_empty() && others.is_none() {
        out.push_str("/>");
        return true;
    }
    out.push('>');
    for cell in &row.cells {
        write_any_cell(cell, row.index, row_1, true, strings, scope, out);
    }
    if let Some(others) = others {
        out.push_str(&others);
    }
    out.push_str("</row>");
    true
}

/// Writes a cell in a row of the sheet's default SpreadsheetML namespace: a plain cell or (when
/// the writer isn't using Strict names) a shared formula's other cell straight out, any other
/// as elements.
#[inline]
fn write_any_cell(cell: &SheetCell, row: u32, row_1: &str, followers: bool, strings: &mut Strings, scope: &[Attr], out: &mut String) {
    match cell.origin.get() {
        None if !matches!(cell.value, Value::Rich(_)) => write_plain_cell(cell, row_1, strings, out),
        Some(origin) if followers && write_follower(cell, origin, row_1, out) => {}
        _ => out.push_str(&write_cell(cell, CellRef::new(row, cell.col), strings).to_xml_string_in(scope)),
    }
}

/// Writes a shared formula's other cell (`<c r s t><f t="shared" si/><v/></c>`, whose formula
/// is its first cell's) as `write_cell` and the element writer would, without building it.
/// `false`, having written nothing, for any cell with more markup or a formula of its own.
#[inline(never)]
fn write_follower(cell: &SheetCell, origin: &Element, row_1: &str, out: &mut String) -> bool {
    let x = |e: &Element, local: &str| e.prefix.is_none() && e.ns.as_deref() == Some(ns::X) && e.local == local;
    let plain_attrs =
        |e: &Element, locals: &[&str]| e.attrs.iter().all(|a| a.prefix.is_none() && a.ns.is_none() && locals.contains(&&*a.local));
    if cell.formula.is_some() || matches!(cell.value, Value::Rich(_)) || !x(origin, "c") || !plain_attrs(origin, &["r", "s", "t"]) {
        return false;
    }
    let (f, v) = match origin.children.as_slice() {
        [Node::Element(f)] => (f, None),
        [Node::Element(f), Node::Element(v)] => (f, Some(v)),
        _ => return false,
    };
    // `write_cell` keeps an `f` without text, and only `f` and `v`.
    if !x(f, "f") || !f.children.is_empty() || f.attrs.iter().any(|a| a.prefix.is_some() || a.ns.is_some()) || v.is_some_and(|v| !x(v, "v"))
    {
        return false;
    }
    let empty_v = v.is_some_and(|v| v.text().is_empty());
    // The type as `write_cell` gives a formula's result.
    let t = match &cell.value {
        // A formula's empty text result, which an empty `v` without the type would not say.
        Value::Empty => (empty_v && origin.attr("t") == Some("str")).then_some("str"),
        Value::Number(_) => None,
        Value::Bool(_) => Some("b"),
        Value::Error(_) => Some("e"),
        Value::Text(_) => Some("str"),
        Value::Rich(_) => return false,
    };
    // The cell's attributes as `write_cell` changes them: `r` and `s` set or removed in place
    // or added at the end, then `t` if it differs.
    let mut attrs: Vec<(&str, std::borrow::Cow<str>)> = origin.attrs.iter().map(|a| (&*a.local, a.value.as_str().into())).collect();
    let set = |attrs: &mut Vec<(&str, std::borrow::Cow<str>)>, local: &'static str, value: Option<String>| {
        let at = attrs.iter().position(|(l, _)| *l == local);
        match (at, value) {
            (Some(i), Some(v)) => attrs[i].1 = v.into(),
            (None, Some(v)) => attrs.push((local, v.into())),
            (Some(i), None) => {
                attrs.remove(i);
            }
            (None, None) => {}
        }
    };
    let mut address = String::with_capacity(8);
    CellRef::write_column_name(cell.col, &mut address);
    address.push_str(row_1);
    set(&mut attrs, "r", Some(address));
    set(&mut attrs, "s", cell.style.map(|s| s.to_string()));
    if t != origin.attr("t").filter(|t| *t != "n") {
        set(&mut attrs, "t", t.map(str::to_string));
    }
    let write_attrs = |attrs: &mut dyn Iterator<Item = (&str, &str)>, out: &mut String| {
        for (local, value) in attrs {
            out.push(' ');
            out.push_str(local);
            out.push_str("=\"");
            crate::xml::write::escape_attr(value, out);
            out.push('"');
        }
    };
    out.push_str("<c");
    write_attrs(&mut attrs.iter().map(|(l, v)| (*l, &**v)), out);
    out.push_str("><f");
    write_attrs(&mut f.attrs.iter().map(|a| (&*a.local, a.value.as_str())), out);
    out.push_str("/>");
    match &cell.value {
        Value::Empty if empty_v => out.push_str("<v/>"),
        Value::Empty => {}
        Value::Number(n) => {
            out.push_str("<v>");
            write_xlsx_number(*n, out);
            out.push_str("</v>");
        }
        Value::Bool(b) => out.push_str(if *b { "<v>1</v>" } else { "<v>0</v>" }),
        Value::Error(e) => {
            out.push_str("<v>");
            crate::xml::write::escape_text(e, out);
            out.push_str("</v>");
        }
        Value::Text(s) => {
            out.push_str("<v>");
            crate::xml::write::escape_text(&escape(s), out);
            out.push_str("</v>");
        }
        Value::Rich(_) => unreachable!(),
    }
    out.push_str("</c>");
    true
}

/// `drawing`: the sheet's drawing changed, to this relationship id or to none.
fn write_sheet(
    sheet: &Sheet,
    part: &str,
    strings: &mut Strings,
    same: bool,
    drawing: Option<Option<String>>,
    controls: &[(String, ChartAnchor)],
    out: &mut Out,
) -> Result<()> {
    // Another package's sheet can't bring its drawings and comments (the parts its r:ids name)
    // along; anything else about it can come.
    let mut root = origin_as(&sheet.origin, ns::X, "worksheet").filter(|o| same || !names_parts(o)).unwrap_or_else(|| {
        let mut ws = Element::new(ns::X, "worksheet");
        ws.declare(None, ns::X);
        ws.declare(Some("r"), ns::R);
        ws
    });
    let mut data = root.child(ns::X, "sheetData").cloned().unwrap_or_else(|| Element::new(ns::X, "sheetData"));
    data.children = vec![Node::Comment(ROWS.into())];
    let mut scope: Vec<_> = root.attrs.iter().filter(|a| a.is_ns_decl()).cloned().collect();
    scope.extend(data.attrs.iter().filter(|a| a.is_ns_decl()).cloned());
    root.place(data, WORKSHEET);

    let dimension = sheet.used_range().unwrap_or(Range { start: CellRef::new(0, 0), end: CellRef::new(0, 0) });
    let dim = root.child(ns::X, "dimension").and_then(|d| d.attr("ref")).and_then(Range::parse);
    if dim != Some(dimension) {
        root.place(Element::new(ns::X, "dimension").with_attr("", "ref", dimension.to_string()), WORKSHEET);
    }
    root.remove_children(ns::X, "mergeCells");
    if !sheet.merges.is_empty() {
        let merges =
            sheet.merges.iter().fold(Element::new(ns::X, "mergeCells").with_attr("", "count", sheet.merges.len().to_string()), |m, r| {
                m.with_child(Element::new(ns::X, "mergeCell").with_attr("", "ref", r.to_string()))
            });
        root.place(merges, WORKSHEET);
    }
    match drawing {
        Some(Some(rid)) => root.place(Element::new(ns::X, "drawing").with_attr(ns::R, "id", rid), WORKSHEET),
        Some(None) => {
            root.remove_children(ns::X, "drawing");
        }
        None => {}
    }
    if !controls.is_empty() {
        super::drawings::move_in_sheet(&mut root, controls);
    }
    // A sheet needs sheetData even if it's empty, and Excel asks for page margins.
    if root.child(ns::X, "pageMargins").is_none() && !same {
        let margins = [("left", "0.7"), ("right", "0.7"), ("top", "0.75"), ("bottom", "0.75"), ("header", "0.3"), ("footer", "0.3")];
        root.place(margins.iter().fold(Element::new(ns::X, "pageMargins"), |el, (k, v)| el.with_attr("", k, *v)), WORKSHEET);
    }
    let est: usize = sheet.rows.iter().map(|r| 24 + r.cells.len() * 32).sum();
    let xml = splice(XmlDoc::new(root), est, |rows| write_rows(sheet, strings, &scope, rows));
    out.pkg.put(part, xml, types::XLSX_SHEET);
    Ok(())
}

fn write_cell(cell: &SheetCell, at: CellRef, strings: &mut Strings) -> Element {
    let origin = origin_as(&cell.origin, ns::X, "c");
    let old_formula = origin.as_ref().and_then(|o| o.child(ns::X, "f").cloned());
    let inline = cell.inline_str.0 || origin.as_ref().and_then(|o| o.attr("t")) == Some("inlineStr");
    // Strict files' ISO dates, which the model holds as their text.
    let iso_date = origin.as_ref().and_then(|o| o.attr("t")) == Some("d");
    let old_inline = origin.as_ref().and_then(|o| o.child(ns::X, "is")).filter(|is| super::props::read_string(is) == cell.value).cloned();
    let old_index = origin
        .as_ref()
        .filter(|o| o.attr("t") == Some("s"))
        .and_then(|o| o.child(ns::X, "v"))
        .and_then(|v| v.text().trim().parse::<usize>().ok())
        .filter(|&i| strings.values.get(i).is_some_and(|v| *v == cell.value));
    let empty_v = origin.as_ref().and_then(|o| o.child(ns::X, "v")).is_some_and(|v| v.text().is_empty());
    // A formula's empty text result, which an empty `v` without the type would not say.
    let empty_text = empty_v && origin.as_ref().and_then(|o| o.attr("t")) == Some("str");
    let mut c = origin.unwrap_or_else(|| Element::new(ns::X, "c"));
    c.children.retain(|n| !matches!(n, Node::Element(e) if e.is(ns::X, "f") || e.is(ns::X, "v") || e.is(ns::X, "is")));
    c.set_attr("", "r", at.to_string());
    match cell.style {
        Some(s) => c.set_attr("", "s", s.to_string()),
        None => {
            c.remove_attr("", "s");
        }
    }
    // The formula: kept as it was if it hasn't changed (or if the cell is part of a shared
    // formula, which has no text of its own), else written plain.
    let formula = match (&cell.formula, old_formula) {
        (Some(f), Some(old)) if old.text() == **f => Some(old),
        (None, Some(old)) if old.text().is_empty() => Some(old),
        (Some(f), _) => Some(Element::new(ns::X, "f").with_text((**f).clone())),
        (None, _) => None,
    };
    let has_formula = formula.is_some();
    if let Some(f) = formula {
        c.children.insert(0, Node::Element(f));
    }
    let v = |text: String| Element::new(ns::X, "v").with_text(text);
    let (t, value) = match &cell.value {
        Value::Empty => ((empty_text && has_formula).then_some("str"), empty_v.then(|| Element::new(ns::X, "v"))),
        Value::Number(n) => (None, Some(v(xlsx_number(*n)))),
        Value::Bool(b) => (Some("b"), Some(v(if *b { "1" } else { "0" }.into()))),
        Value::Error(e) => (Some("e"), Some(v(e.to_string()))),
        // A formula's text result is a plain string, not a shared one.
        Value::Text(s) if has_formula => (Some("str"), Some(v(escape(s)))),
        Value::Text(s) if iso_date && valid_iso_date(s) => (Some("d"), Some(v(s.to_string()))),
        value @ (Value::Text(_) | Value::Rich(_)) if inline => {
            (Some("inlineStr"), Some(old_inline.unwrap_or_else(|| string_item("is", value))))
        }
        value @ (Value::Text(_) | Value::Rich(_)) => (
            Some("s"),
            Some(v(match old_index {
                Some(i) => {
                    strings.uses += 1;
                    i
                }
                None => strings.add(value),
            }
            .to_string())),
        ),
    };
    // No type is a number; some writers say so with t="n".
    if t != c.attr("t").filter(|t| *t != "n") {
        crate::formats::dml::set_opt(&mut c, "t", t.map(str::to_string));
    }
    if let Some(value) = value {
        // v (or is) goes after f, before extLst.
        let at = c.children.iter().position(|n| matches!(n, Node::Element(e) if e.is(ns::X, "extLst"))).unwrap_or(c.children.len());
        c.children.insert(at, Node::Element(value));
    }
    c
}

/// A number the way Excel writes one: the shortest form that reads back the same, with an
/// exponent for the very large and very small.
fn xlsx_number(n: f64) -> String {
    if n != 0.0 && (n.abs() >= 1e15 || n.abs() < 1e-6) {
        format!("{n:E}")
    } else {
        format_number(n)
    }
}

/// A new package with what Excel needs around sheets: the workbook, a theme, and the smallest
/// style sheet Excel opens (one font, the two fills it insists on, one border, one format).
fn scaffold(theme: &Theme) -> Result<Package> {
    let mut pkg = Package::new();
    let main = "xl/workbook.xml";
    let mut wb = Element::new(ns::X, "workbook");
    wb.declare(None, ns::X);
    wb.declare(Some("r"), ns::R);
    wb.push(Element::new(ns::X, "bookViews").with_child(Element::new(ns::X, "workbookView")));
    wb.push(Element::new(ns::X, "sheets"));
    pkg.put_xml(main, &XmlDoc::new(wb), types::XLSX_MAIN);
    pkg.relate("", kind::OFFICE_DOCUMENT, main)?;

    let font = theme.fonts.minor.latin.clone();
    let el = |local: &str| Element::new(ns::X, local);
    let val = |local: &str, v: &str| el(local).with_attr("", "val", v);
    let list = |local: &str, items: Vec<Element>| items.into_iter().fold(el(local).with_attr("", "count", "0"), |l, i| l.with_child(i));
    let mut styles = el("styleSheet");
    styles.declare(None, ns::X);
    let mut parts = vec![
        list(
            "fonts",
            vec![el("font")
                .with_child(val("sz", "11"))
                .with_child(el("color").with_attr("", "theme", "1"))
                .with_child(val("name", if font.is_empty() { "Calibri" } else { &font }))
                .with_child(val("family", "2"))
                .with_child(val("scheme", "minor"))],
        ),
        list(
            "fills",
            vec![
                el("fill").with_child(el("patternFill").with_attr("", "patternType", "none")),
                el("fill").with_child(el("patternFill").with_attr("", "patternType", "gray125")),
            ],
        ),
        list(
            "borders",
            vec![el("border")
                .with_child(el("left"))
                .with_child(el("right"))
                .with_child(el("top"))
                .with_child(el("bottom"))
                .with_child(el("diagonal"))],
        ),
        list(
            "cellStyleXfs",
            vec![el("xf")
                .with_attr("", "numFmtId", "0")
                .with_attr("", "fontId", "0")
                .with_attr("", "fillId", "0")
                .with_attr("", "borderId", "0")],
        ),
        list(
            "cellXfs",
            vec![el("xf")
                .with_attr("", "numFmtId", "0")
                .with_attr("", "fontId", "0")
                .with_attr("", "fillId", "0")
                .with_attr("", "borderId", "0")
                .with_attr("", "xfId", "0")],
        ),
        list(
            "cellStyles",
            vec![el("cellStyle").with_attr("", "name", "Normal").with_attr("", "xfId", "0").with_attr("", "builtinId", "0")],
        ),
    ];
    for p in &mut parts {
        let n = p.elements().count();
        p.set_attr("", "count", n.to_string());
    }
    styles.children.extend(parts.into_iter().map(Node::Element));
    pkg.put_xml("xl/styles.xml", &XmlDoc::new(styles), types::XLSX_STYLES);
    pkg.relate(main, kind::STYLES, "xl/styles.xml")?;
    pkg.put_xml("xl/theme/theme1.xml", &theme.to_xml(), types::THEME);
    pkg.relate(main, kind::THEME, "xl/theme/theme1.xml")?;
    Ok(pkg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{InlineFlag, Origin};

    /// `write_rows` as it was before rows with an origin were streamed: those rows built as
    /// elements and written in one go.
    fn write_rows_by_elements(sheet: &Sheet, strings: &mut Strings, scope: &[Attr], rows: &mut String) {
        let default_x = scope.iter().rev().find(|a| a.prefix.is_none() && a.local == "xmlns").is_some_and(|a| a.value == ns::X);
        for row in &sheet.rows {
            let row_1 = u64::from(row.index) + 1;
            if default_x && row.origin.get().is_none() {
                let mut digits = itoa::Buffer::new();
                let row_1 = digits.format(row_1);
                rows.push_str("<row r=\"");
                rows.push_str(row_1);
                if row.cells.is_empty() {
                    rows.push_str("\"/>");
                } else {
                    rows.push_str("\">");
                    for cell in &row.cells {
                        if cell.origin.get().is_none() && !matches!(cell.value, Value::Rich(_)) {
                            write_plain_cell(cell, row_1, strings, rows);
                        } else {
                            rows.push_str(&write_cell(cell, CellRef::new(row.index, cell.col), strings).to_xml_string_in(scope));
                        }
                    }
                    rows.push_str("</row>");
                }
                continue;
            }
            let mut r = origin_as(&row.origin, ns::X, "row").unwrap_or_else(|| Element::new(ns::X, "row"));
            r.children.retain(|n| !matches!(n, Node::Element(e) if e.is(ns::X, "c")));
            r.set_attr("", "r", row_1.to_string());
            if r.attr("spans").is_some() {
                match (row.cells.first(), row.cells.last()) {
                    (Some(f), Some(l)) => r.set_attr("", "spans", format!("{}:{}", u64::from(f.col) + 1, u64::from(l.col) + 1)),
                    _ => {
                        r.remove_attr("", "spans");
                    }
                }
            }
            let others = std::mem::take(&mut r.children);
            for cell in &row.cells {
                r.push(write_cell(cell, CellRef::new(row.index, cell.col), strings));
            }
            r.children.extend(others);
            rows.push_str(&r.to_xml_string_in(scope));
        }
    }

    fn decl(prefix: Option<&str>, uri: &str) -> Attr {
        match prefix {
            Some(p) => Attr { prefix: Some("xmlns".into()), local: p.into(), ns: Some(ns::XMLNS.into()), value: uri.into() },
            None => Attr { prefix: None, local: "xmlns".into(), ns: Some(ns::XMLNS.into()), value: uri.into() },
        }
    }

    fn table() -> Strings {
        Strings::from_table(vec![Value::Text("a".into()), Value::Text("b".into()), Value::Text("a".into())])
    }

    const ROWS: &[&str] = &[
        r#"<row r="1" spans="1:3" x14ac:dyDescent="0.25"/>"#,
        r#"<row r="2" spans="2:9" s="3" customFormat="1" ht="15.75" customHeight="1" x14ac:dyDescent="0.3"/>"#,
        r#"<row x14ac:dyDescent="0.25" r="9"/>"#,
        r#"<row ht="12" x14ac:dyDescent="0.25"/>"#,
        r#"<row r="4" ht="9" hidden="1" outlineLevel="2" collapsed="1" thickBot="1" thickTop="1" ph="1"/>"#,
        r#"<row r="5" spans="1:1" ht="9"><extLst><ext uri="{X}" xmlns:x14="urn:x14"><x14:a v="&amp;"/></ext></extLst></row>"#,
        r#"<row r="6" xml:space="preserve" ht="9"/>"#,
        r#"<row r="7" q:unbound="1" ht="a&quot;b&#9;c"/>"#,
        r#"<row r="8" xmlns:y="urn:y" y:z="1"/>"#,
        r#"<row r="8" xmlns:x14ac="urn:other" x14ac:dyDescent="1"/>"#,
        r#"<row r="8" spans="1:2" mc:Ignorable="x14ac" x14ac:dyDescent="1"/>"#,
        r#"<row r="8" xmlns="urn:other" ht="1"/>"#,
        r#"<x:row r="8" ht="1"/>"#,
        r#"<row r="3" ht="1"><!-- kept --><x14ac:note/>text</row>"#,
    ];

    fn cells(rows: &mut [SheetRow], scope: &[Attr]) {
        let cell = |col: u32, value: Value| SheetCell {
            col,
            value,
            formula: None,
            style: None,
            origin: Origin::default(),
            inline_str: InlineFlag(false),
        };
        let from = |xml: &str| Origin::new(stream::parse_in(xml, scope).unwrap());
        let rich = super::super::props::read_string(
            &stream::parse_in("<is><r><rPr><b/></rPr><t>bold</t></r><r><t> plain</t></r></is>", scope).unwrap(),
        );
        let sets: Vec<Vec<SheetCell>> = vec![
            vec![],
            vec![
                cell(0, Value::Number(1.5)),
                SheetCell { style: Some(4), ..cell(1, Value::Text("a".into())) },
                cell(2, Value::Text("new".into())),
            ],
            vec![
                SheetCell { formula: Some(Box::new("A1&\"<x>\"".into())), ..cell(0, Value::Text(" spaced ".into())) },
                cell(1, Value::Bool(true)),
                cell(2, Value::Error("#N/A".into())),
                SheetCell { formula: Some(Box::new("NOW()".into())), ..cell(3, Value::Empty) },
                SheetCell { inline_str: InlineFlag(true), ..cell(4, Value::Text("inline_x000D_".into())) },
            ],
            vec![
                SheetCell {
                    origin: from(r#"<c r="A1"><f t="shared" ref="A1:A3" si="0">B1</f><v>1</v></c>"#),
                    formula: Some(Box::new("B1".into())),
                    ..cell(0, Value::Number(1.0))
                },
                SheetCell { origin: from(r#"<c r="B1"><f t="shared" si="0"/><v>2</v></c>"#), ..cell(1, Value::Number(2.0)) },
                // A duplicate shared string keeps its own entry.
                SheetCell { origin: from(r#"<c r="C1" t="s"><v>2</v></c>"#), ..cell(2, Value::Text("a".into())) },
                cell(3, rich.clone()),
                SheetCell { origin: from(r#"<c r="E1" t="inlineStr" cm="1"><is><r><t>rich</t></r></is></c>"#), ..cell(4, rich.clone()) },
                cell(30, Value::Text("b".into())),
            ],
            // A shared formula's other cells: most are written straight out, some can't be.
            vec![
                SheetCell {
                    origin: from(r#"<c r="B1" s="3"><f t="shared" si="0"/><v>2</v></c>"#),
                    style: Some(3),
                    ..cell(1, Value::Number(2.5))
                },
                SheetCell { origin: from(r#"<c r="C1" s="3"><f t="shared" si="0"/><v>2</v></c>"#), ..cell(2, Value::Number(1e20)) },
                SheetCell {
                    origin: from(r#"<c r="D1"><f si="1" t="shared"/><v>x</v></c>"#),
                    ..cell(3, Value::Text(" a&<b>_x000D_".into()))
                },
                SheetCell { origin: from(r#"<c r="E1" t="str"><f t="shared" si="0"/><v></v></c>"#), ..cell(4, Value::Empty) },
                SheetCell { origin: from(r#"<c r="F1" t="n"><f t="shared" si="0"/><v/></c>"#), ..cell(5, Value::Empty) },
                SheetCell { origin: from(r#"<c r="G1" t="b"><f t="shared" si="0"/></c>"#), ..cell(6, Value::Empty) },
                SheetCell {
                    origin: from(r#"<c r="H1" t="e" s="2"><f t="shared" si="0"/><v>#N/A</v></c>"#),
                    style: Some(7),
                    ..cell(7, Value::Error("#DIV/0!".into()))
                },
                SheetCell { origin: from(r#"<c r="I1"><f t="shared" si="0"/><v>1</v></c>"#), ..cell(8, Value::Bool(false)) },
                SheetCell { origin: from(r#"<c r="J1" t="n"><f t="shared" si="0"/><v>1</v></c>"#), ..cell(9, Value::Text("t".into())) },
                SheetCell {
                    origin: from(r#"<c s="1" r="K1"><f t="shared" si="0" ref="K1:K2"/><v>1</v></c>"#),
                    ..cell(10, Value::Bool(true))
                },
                SheetCell {
                    origin: from(r#"<c r="L1"><f t="shared" si="0"/><v>1</v></c>"#),
                    formula: Some(Box::new("A1".into())),
                    ..cell(11, Value::Number(1.0))
                },
                SheetCell { origin: from(r#"<c r="M1" cm="1"><f t="shared" si="0"/><v>1</v></c>"#), ..cell(12, Value::Number(1.0)) },
                SheetCell { origin: from(r#"<c r="N1"><v>1</v><f t="shared" si="0"/></c>"#), ..cell(13, Value::Number(1.0)) },
                SheetCell { origin: from(r#"<c r="O1"><f t="shared" si="0">A1</f><v>1</v></c>"#), ..cell(14, Value::Number(1.0)) },
                SheetCell { origin: from(r#"<c r="P1"><f t="shared" si="0"/><v>1</v><extLst/></c>"#), ..cell(15, Value::Number(1.0)) },
                SheetCell { origin: from(r#"<c r="Q1" t="s"><f t="shared" si="0"/><v>0</v></c>"#), ..cell(16, Value::Text("a".into())) },
                SheetCell { origin: from(r#"<c r="R1"><f t="shared" si="0"/><v>1</v></c>"#), ..cell(17, rich.clone()) },
            ],
        ];
        for (i, row) in rows.iter_mut().enumerate() {
            row.cells = sets[i % sets.len()].clone();
        }
    }

    #[test]
    fn rows_with_markup_are_written_as_the_element_writer_writes_them() {
        let base = vec![decl(None, ns::X), decl(Some("r"), ns::R), decl(Some("x14ac"), "urn:x14ac"), decl(Some("mc"), ns::MC)];
        // Another prefix bound to the same namespace, a prefix the sheet declares twice.
        let mut twice = base.clone();
        twice.push(decl(Some("x14ac"), "urn:x14ac-2"));
        twice.push(decl(Some("q"), "urn:x14ac"));
        // Where the writer uses Strict names, nothing is streamed.
        let mut strict = base.clone();
        strict.push(decl(Some("s"), ns::strict(ns::R)));
        for (case, scope) in [base, twice, strict].into_iter().enumerate() {
            let mut rows = Vec::new();
            for (i, xml) in ROWS.iter().enumerate() {
                let mut origin = stream::parse_in(xml, &scope).unwrap();
                origin.children.retain(|n| !matches!(n, Node::Text(t) if t.trim().is_empty()));
                rows.push(SheetRow { index: i as u32 * 3, cells: Vec::new(), origin: Origin::new(origin) });
            }
            // Rows without markup of their own.
            rows.push(SheetRow { index: 100, cells: Vec::new(), origin: Origin::default() });
            rows.push(SheetRow { index: 101, cells: Vec::new(), origin: Origin::default() });
            // Every row with each set of cells.
            let mut all = Vec::new();
            for shift in 0..5 {
                let mut set = rows.clone();
                cells(&mut set, &scope);
                set.rotate_left(shift);
                all.extend(set);
            }
            // Only the rows that declare a namespace or aren't SpreadsheetML rows need the element
            // writer. (Where Strict names are written, `write_rows` streams none.)
            let bound = prefixes(&scope);
            let streamed = rows
                .iter()
                .filter(|r| r.origin.get().is_some_and(|o| write_row_streamed(o, r, &mut table(), &scope, &bound, &mut String::new())))
                .count();
            assert_eq!(streamed, [9, 9, 7][case], "case {case}");
            let sheet = Sheet { rows: all, ..Sheet::new("S") };
            let (mut old, mut new) = (table(), table());
            let (mut expected, mut actual) = (String::new(), String::new());
            write_rows_by_elements(&sheet, &mut old, &scope, &mut expected);
            write_rows(&sheet, &mut new, &scope, &mut actual);
            assert_eq!(actual, expected);
            assert_eq!((new.values, new.uses), (old.values, old.uses));
        }
    }

    #[test]
    fn a_shared_formulas_plain_cells_are_streamed() {
        let scope = vec![decl(None, ns::X)];
        let mut rows = vec![SheetRow::default(); 5];
        cells(&mut rows, &scope);
        let streamed: Vec<bool> =
            rows[4].cells.iter().map(|c| write_follower(c, c.origin.get().unwrap(), "1", &mut String::new())).collect();
        let mut expected = vec![true; 10];
        expected.extend([false, false, false, false, false, true, false]);
        assert_eq!(streamed, expected);
    }

    #[test]
    fn an_excel_row_is_streamed() {
        let scope = vec![decl(None, ns::X), decl(Some("x14ac"), "urn:x14ac")];
        let origin = stream::parse_in(r#"<row r="1" spans="1:1" ht="20" customHeight="1" x14ac:dyDescent="0.25"/>"#, &scope).unwrap();
        let cell = SheetCell {
            col: 1,
            value: Value::Number(2.0),
            formula: None,
            style: Some(1),
            origin: Origin::default(),
            inline_str: InlineFlag(false),
        };
        let row = SheetRow { index: 4, cells: vec![cell], origin: Origin::new(origin) };
        let mut out = String::new();
        assert!(write_row_streamed(row.origin.get().unwrap(), &row, &mut Strings::default(), &scope, &prefixes(&scope), &mut out));
        assert_eq!(out, r#"<row r="5" spans="2:2" ht="20" customHeight="1" x14ac:dyDescent="0.25"><c r="B5" s="1"><v>2</v></c></row>"#);
    }

    fn sst(inner: &str) -> Package {
        let mut pkg = Package::new();
        pkg.put("xl/sharedStrings.xml", inner.as_bytes().to_vec(), types::XLSX_SHARED_STRINGS);
        pkg
    }

    fn saved(pkg: &Package, add: &[Value]) -> String {
        let values = super::super::read::shared_strings_values(pkg, "xl/sharedStrings.xml").unwrap();
        let mut strings = Strings::from_table(values);
        for v in add {
            strings.add(v);
        }
        String::from_utf8(shared_strings_part(pkg, Some("xl/sharedStrings.xml"), &strings).unwrap()).unwrap()
    }

    #[test]
    fn a_shared_string_table_is_copied_and_new_strings_follow_it() {
        let own = concat!(
            r#"<si><t>plain</t></si>"#,
            r#"<si><r><rPr><b/><sz val="11"/></rPr><t xml:space="preserve">bold </t></r><r><t>run</t></r><rPh sb="0" eb="1"><t>ヨミ</t></rPh><phoneticPr fontId="1"/></si>"#,
            "\n  <si><t xml:space=\"preserve\"> kept </t></si>\n",
        );
        let source = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<sst xmlns="{}" xmlns:mc="{}" mc:Ignorable="x16" xmlns:x16="urn:x16" count="9" uniqueCount="3">{own}</sst>"#,
            ns::X,
            ns::MC
        );
        let out = saved(&sst(&source), &[Value::Text("plain".into()), Value::Text("new & <next>".into()), Value::Text(" pad ".into())]);
        assert_eq!(
            out,
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<sst xmlns="{}" xmlns:mc="{}" mc:Ignorable="x16" xmlns:x16="urn:x16" count="5" uniqueCount="5">{own}<si><t>new &amp; &lt;next&gt;</t></si><si><t xml:space="preserve"> pad </t></si></sst>"#,
                ns::X,
                ns::MC
            )
        );
        // What the reader makes of it: the old strings, then the new.
        let back = super::super::read::shared_strings_values(&sst(&out), "xl/sharedStrings.xml").unwrap();
        assert_eq!(back.len(), 5);
        assert_eq!(back[4], Value::Text(" pad ".into()));
    }

    #[test]
    fn new_strings_go_before_the_tables_extensions() {
        let source = format!(r#"<sst xmlns="{}" count="1" uniqueCount="1"><si><t>a</t></si><extLst><ext uri="u"/></extLst></sst>"#, ns::X);
        let out = saved(&sst(&source), &[Value::Text("b".into())]);
        assert!(out.ends_with(r#"<si><t>a</t></si><si><t>b</t></si><extLst><ext uri="u"/></extLst></sst>"#), "{out}");
        let empty = format!(r#"<sst xmlns="{}" count="0" uniqueCount="0"/>"#, ns::X);
        let out = saved(&sst(&empty), &[Value::Text("b".into())]);
        assert!(out.ends_with(r#"count="1" uniqueCount="1"><si><t>b</t></si></sst>"#), "{out}");
    }

    #[test]
    fn strict_prefixed_and_utf16_tables_take_their_own_names() {
        let strict = format!(r#"<sst xmlns="{}" count="1" uniqueCount="1"><si><t>a</t></si></sst>"#, ns::strict(ns::X));
        let out = saved(&sst(&strict), &[Value::Text("b".into())]);
        assert!(
            out.contains(&format!(
                r#"<sst xmlns="{}" count="2" uniqueCount="2"><si><t>a</t></si><si><t>b</t></si></sst>"#,
                ns::strict(ns::X)
            )),
            "{out}"
        );

        let prefixed = format!(r#"<x:sst xmlns:x="{}"><x:si><x:t>a</x:t></x:si></x:sst>"#, ns::X);
        let out = saved(&sst(&prefixed), &[Value::Text("b".into())]);
        assert!(out.ends_with(r#"<x:si><x:t>a</x:t></x:si><x:si><x:t>b</x:t></x:si></x:sst>"#), "{out}");

        let text = format!(r#"<?xml version="1.0" encoding="UTF-16"?><sst xmlns="{}"><si><t>é</t></si></sst>"#, ns::X);
        let mut utf16 = vec![0xff, 0xfe];
        utf16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        let mut pkg = Package::new();
        pkg.put("xl/sharedStrings.xml", utf16, types::XLSX_SHARED_STRINGS);
        let out = saved(&pkg, &[Value::Text("b".into())]);
        assert!(out.starts_with(r#"<?xml version="1.0" encoding="UTF-8"?>"#), "{out}");
        assert!(out.ends_with(r#"count="2" uniqueCount="2"><si><t>é</t></si><si><t>b</t></si></sst>"#), "{out}");
    }
}
