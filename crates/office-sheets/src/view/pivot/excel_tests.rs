//! Works out pivot tables Excel wrote, from their caches, and compares them with what Excel saved.
//! `WRITAN_PIVOTS=<folder> cargo test -p office-sheets pivots_excel_wrote -- --ignored --nocapture`
//! goes through every workbook in a folder.

use office_core::model::{CellRef, SheetCell, Value};
use office_core::opc::Package;
use office_core::xml::{ns, Element};

use super::arrange::{arrange, Kind, Layout, Side, Words};
use super::cache::Cache;
use super::def::Def;
use crate::view::SheetsView;

fn lines(def: &Element, name: &str) -> Vec<String> {
    let mut before: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for i in def.child(ns::X, name).into_iter().flat_map(Element::elements) {
        let kept = i.attr("r").and_then(|r| r.parse::<usize>().ok()).unwrap_or(0);
        let mut path = before[..kept.min(before.len())].to_vec();
        path.extend(i.elements().map(|x| x.attr("v").unwrap_or("0").to_string()));
        out.push(format!("{}[{}]", i.attr("t").unwrap_or("data"), path.join(",")));
        before = path;
    }
    out
}

fn ours(side: &Side) -> Vec<String> {
    let line = |l: &super::arrange::Line| {
        let kind = match l.kind {
            Kind::Item => "data",
            Kind::Total(None) => "default",
            Kind::Total(Some(f)) => f.item(),
            Kind::Grand => "grand",
            Kind::Blank => "blank",
        };
        let path: Vec<String> = l.path.iter().map(u32::to_string).collect();
        format!("{kind}[{}]", path.join(","))
    };
    side.lines.iter().map(line).collect()
}

/// What's different, a few of each kind.
fn differences(v: &SheetsView, sheet: usize, def: &Def, l: &Layout) -> Vec<String> {
    let mut out = Vec::new();
    let mut note = |s: String| {
        if out.len() < 6 {
            out.push(s);
        }
    };
    for (name, side) in [("rowItems", &l.rows), ("colItems", &l.cols)] {
        let (theirs, own) = (lines(&def.root, name), ours(side));
        if !theirs.is_empty() && theirs != own && !(theirs.len() == 1 && side.levels.is_empty()) {
            let i = theirs.iter().zip(&own).position(|(a, b)| a != b).unwrap_or(theirs.len().min(own.len()));
            note(format!("{name} {} vs {} at {i}: {:?} vs {:?}", theirs.len(), own.len(), theirs.get(i), own.get(i)));
        }
    }
    let location = def.root.child(ns::X, "location").unwrap();
    for (k, n) in [("firstHeaderRow", l.first_header_row), ("firstDataRow", l.first_data_row), ("firstDataCol", l.first_data_col)] {
        if location.attr(k) != Some(&*n.to_string()) {
            note(format!("{k} {:?} vs {n}", location.attr(k)));
        }
    }
    if (def.range.rows(), def.range.cols()) != (l.height, l.width) {
        note(format!("size {}x{} vs {}x{}", def.range.rows(), def.range.cols(), l.height, l.width));
        return out;
    }
    let s = &v.sheets()[sheet];
    let rows = l.page_size.0;
    let start = def.range.start;
    let pages = l.pages.iter().filter_map(|p| Some((CellRef::new(start.row.checked_sub(rows + 1)? + p.row, start.col + p.col), p)));
    let cells = l.cells.iter().map(|p| (CellRef::new(start.row + p.row, start.col + p.col), p)).chain(pages);
    let mut wrong = 0;
    for (at, p) in cells {
        let theirs = s.value(at);
        let same = match (theirs, &p.value) {
            (Value::Number(a), Value::Number(b)) => (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1e-6),
            (a, b) => a.display() == b.display(),
        };
        if !same {
            wrong += 1;
            if wrong <= 4 {
                note(format!("{at} {:?}: {:?} vs {:?}", p.role, theirs.display(), p.value.display()));
            }
        }
    }
    if wrong > 4 {
        note(format!("{wrong} cells in all"));
    }
    out
}

fn check(path: &std::path::Path, totals: &mut (usize, usize, usize)) {
    let Ok(bytes) = std::fs::read(path) else { return };
    let Ok(v) = SheetsView::open(&bytes, "book.xlsx") else { return };
    let pkg = v.doc.package.as_ref().unwrap();
    for (sheet, s) in v.sheets().iter().enumerate() {
        for (_, part) in s.part.as_deref().and_then(|p| pkg.related(p, "pivotTable").ok()).unwrap_or_default() {
            let name = format!("{} {}", path.file_name().unwrap().to_string_lossy(), part.rsplit('/').next().unwrap());
            let Some(def) = pkg.xml(&part).ok().and_then(|x| Def::read(x.root)) else {
                println!("?? {name}: no definition");
                continue;
            };
            let Some((_, cache)) = pkg.related(&part, "pivotCacheDefinition").ok().and_then(|r| r.into_iter().next()) else { continue };
            let cache = Cache::read(pkg, &cache, crate::excel(&v.doc)).unwrap();
            if cache.is_olap() || !cache.has_records {
                totals.2 += 1;
                continue;
            }
            let words = Words::found(&cache, &def, s);
            match arrange(&cache, &def, &[], &words) {
                Err(e) => println!("!! {name}: {e}"),
                Ok(l) => {
                    let wrong = differences(&v, sheet, &def, &l);
                    if wrong.is_empty() {
                        totals.0 += 1;
                    } else {
                        totals.1 += 1;
                        println!("## {name}");
                        wrong.iter().for_each(|w| println!("     {w}"));
                    }
                }
            }
        }
    }
}

/// Every workbook under `WRITAN_PIVOTS`, once each.
fn each_workbook(mut check: impl FnMut(&std::path::Path)) {
    let folder = std::env::var("WRITAN_PIVOTS").expect("WRITAN_PIVOTS is a folder");
    let mut folders = vec![std::path::PathBuf::from(folder)];
    let mut seen = std::collections::HashSet::new();
    while let Some(folder) = folders.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()).collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| ["xlsx", "xltx", "xlsm"].iter().any(|x| e == *x)) {
                let size = std::fs::metadata(&path).unwrap().len();
                if seen.insert((path.file_name().unwrap().to_owned(), size)) {
                    check(&path);
                }
            }
        }
    }
}

#[test]
#[ignore = "needs a folder of workbooks from Excel"]
fn pivots_excel_wrote() {
    let mut totals = (0, 0, 0);
    each_workbook(|path| check(path, &mut totals));
    println!("same {}, different {}, without records {}", totals.0, totals.1, totals.2);
}

/// Changing nothing about a table Excel wrote, and refreshing it, should write what's there already.
#[test]
#[ignore = "needs a folder of workbooks from Excel"]
fn pivots_stay_as_excel_wrote_them() {
    use super::edit::{Options, PivotOp};
    use crate::view::CStep;
    let mut same = [0, 0];
    each_workbook(|path| {
        let Ok(bytes) = std::fs::read(path) else { return };
        if !Package::read(&bytes)
            .is_ok_and(|p| p.part("docProps/app.xml").is_ok_and(|a| String::from_utf8_lossy(a).contains("Microsoft Excel")))
        {
            return;
        }
        let Ok(first) = SheetsView::open(&bytes, "book.xlsx") else { return };
        for sheet in 0..first.sheets().len() {
            for (name, _) in first.pivot_list(sheet) {
                for (i, op) in [PivotOp::SetOptions { patch: Options::default() }, PivotOp::Refresh].iter().enumerate() {
                    let mut v = SheetsView::open(&bytes, "book.xlsx").unwrap();
                    let title = format!("{} {name} {}", path.file_name().unwrap().to_string_lossy(), ["nothing", "refresh"][i]);
                    if let Err(e) = v.edit_pivot(sheet, &name, op, false) {
                        println!("!! {title}: {e}");
                        continue;
                    }
                    let steps = v.history.undo().map(|e| e.steps).unwrap_or_default();
                    let mut notes = Vec::new();
                    for s in &steps {
                        match s {
                            CStep::Cells { cells, .. } => {
                                let styles = &crate::excel(&v.doc).unwrap().styles;
                                let differs = |c: &&(CellRef, Option<SheetCell>, Option<SheetCell>)| {
                                    // Adding up in another order can end a little differently.
                                    let shown = |v: &Value| if let Value::Number(n) = v { format!("{n:.9e}") } else { v.display() };
                                    let of =
                                        |c: &Option<SheetCell>| c.as_ref().map(|c| (shown(&c.value), styles.format(c.style.unwrap_or(0))));
                                    of(&c.1).filter(|c| !c.0.is_empty() || c.1 != styles.format(0))
                                        != of(&c.2).filter(|c| !c.0.is_empty() || c.1 != styles.format(0))
                                };
                                let wrong: Vec<_> = cells.iter().filter(differs).collect();
                                if let Some((at, a, b)) = wrong.first() {
                                    let of = |c: &Option<SheetCell>| {
                                        c.as_ref().map(|c| {
                                            (c.value.display(), {
                                                let f = styles.format(c.style.unwrap_or(0));
                                                (f.number_format, f.alignment.horizontal, f.alignment.indent, f.pivot_button)
                                            })
                                        })
                                    };
                                    notes.push(format!("{} cells, {at}: {:?} vs {:?}", wrong.len(), of(a), of(b)));
                                }
                            }
                            CStep::Part { name, before, after } if !name.ends_with(".rels") => {
                                let text = |b: &[u8]| office_core::xml::parse(b).map(|x| x.root).ok();
                                if let (Some(a), Some(b)) = (text(before), text(after)) {
                                    if let Some(d) = differs(&a, &b, "") {
                                        notes.push(format!("{}: {d}", name.rsplit('/').next().unwrap()));
                                    }
                                }
                            }
                            CStep::Merges { before, after, .. } => {
                                let list = |m: &[office_core::model::Range]| {
                                    m.iter().map(|m| m.to_string()).collect::<std::collections::BTreeSet<_>>()
                                };
                                if list(before) != list(after) {
                                    notes.push(format!("merges {:?} vs {:?}", list(before), list(after)));
                                }
                            }
                            _ => {}
                        }
                    }
                    if notes.is_empty() {
                        same[i] += 1;
                    } else {
                        println!("## {title}");
                        notes.iter().take(6).for_each(|n| println!("     {}", n.chars().take(330).collect::<String>()));
                    }
                }
            }
        }
    });
    println!("same: {} of nothing, {} refreshed", same[0], same[1]);
}

/// The first thing two elements differ in.
fn differs(a: &Element, b: &Element, path: &str) -> Option<String> {
    let here = format!("{path}/{}", a.local);
    if a.local != b.local {
        return Some(format!("{here} vs {}", b.local));
    }
    // What a refresh always writes, and a zero that says nothing.
    let skip = |k: &str, v: &str| matches!(k, "refreshedDate" | "refreshedBy") || v == "0" && matches!(k, "i" | "v");
    for (x, y, way) in [(a, b, "gone"), (b, a, "new")] {
        for at in x.attrs.iter().filter(|at| !at.is_ns_decl() && !skip(at.local.as_str(), &at.value)) {
            let other = y.attrs.iter().find(|o| o.local == at.local && o.prefix == at.prefix).map(|o| o.value.as_str());
            if other != Some(at.value.as_str()) {
                return Some(format!("{here}@{} {way} {:?}, other {:?}", at.local.as_str(), at.value, other));
            }
        }
    }
    let (x, y): (Vec<&Element>, Vec<&Element>) = (a.elements().collect(), b.elements().collect());
    if x.len() != y.len() {
        return Some(format!("{here} has {} vs {}", x.len(), y.len()));
    }
    x.into_iter().zip(y).find_map(|(a, b)| differs(a, b, &here))
}
