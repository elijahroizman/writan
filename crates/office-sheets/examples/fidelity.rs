//! Works out every formula in a workbook again and lists the cells whose result differs from
//! the one stored in the file: `cargo run --release -p office-sheets --example fidelity --
//! [--raw] [--now SERIAL] [--list N] file.xlsx...`.
//!
//! A mismatch is a "root" when none of the cells its formula refers to is also a mismatch, so
//! the roots are the formulas to look at first. `--raw` turns off keeping stored results for
//! formulas Writan can't work out, to see what the evaluator itself gives. `--edit
//! 'Sheet!A1=text'` instead does what the app does: types `text` there, undoes it, types it
//! again and types the cell's old value back, recalculating only what each edit reaches.
use std::collections::{BTreeMap, HashMap};

use office_core::model::{Body, CellRef, Value};
use office_core::Compiler;
use office_sheets::formula::{self, Expr};
use office_sheets::Sheets;

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut raw, mut now, mut list, mut files) = (false, None, 25usize, Vec::new());
    let mut cells = Vec::new();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--cell" => cells.extend(args.next()),
            "--edit" => cells.extend(args.next().map(|c| format!("edit:{c}"))),
            "--trace" => cells.extend(args.next().map(|c| format!("trace:{c}"))),
            "--dump" => cells.extend(args.next().map(|c| format!("dump:{c}"))),
            // `--save dir`: write each workbook as worked out into `dir`, for compare.py.
            "--save" => cells.extend(args.next().map(|c| format!("save:{c}"))),
            "--raw" => raw = true,
            "--now" => now = args.next().and_then(|s| s.parse().ok()),
            "--list" => list = args.next().and_then(|s| s.parse().ok()).unwrap_or(25),
            _ => files.push(a),
        }
    }
    let mut total = (0usize, 0usize);
    for path in &files {
        let (n, bad) = check(path, raw, now, list, &cells);
        total.0 += n;
        total.1 += bad;
    }
    if files.len() > 1 {
        println!("\nall files: {} formulas, {} differ", total.0, total.1);
    }
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x == y || (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0),
        (Value::Empty, Value::Number(n)) | (Value::Number(n), Value::Empty) => *n == 0.0,
        (Value::Empty, Value::Text(t)) | (Value::Text(t), Value::Empty) => t.is_empty(),
        (Value::Rich(_), _) | (_, Value::Rich(_)) => a.display() == b.display(),
        _ => a == b,
    }
}

fn refs(expr: &Expr, here: usize, sheets: &HashMap<String, usize>, out: &mut Vec<(usize, u32, u32, u32, u32)>, funcs: &mut Vec<String>) {
    match expr {
        Expr::Ref(r) => {
            let s = match &r.sheet {
                None => Some(here),
                Some(n) => sheets.get(&n.to_lowercase()).copied(),
            };
            let Some(s) = s else { return };
            let end = r.end.unwrap_or(r.start);
            let (r0, r1) = (r.start.row.unwrap_or(0), end.row.unwrap_or(u32::MAX));
            let (c0, c1) = (r.start.col.unwrap_or(0), end.col.unwrap_or(u32::MAX));
            out.push((s, r0.min(r1), r0.max(r1), c0.min(c1), c0.max(c1)));
        }
        Expr::Neg(e) | Expr::Percent(e) => refs(e, here, sheets, out, funcs),
        Expr::Binary(_, a, b) => {
            refs(a, here, sheets, out, funcs);
            refs(b, here, sheets, out, funcs);
        }
        Expr::Call(name, args) => {
            funcs.push(name.clone());
            for a in args {
                refs(a, here, sheets, out, funcs);
            }
        }
        Expr::Array(rows) => rows.iter().flatten().for_each(|e| refs(e, here, sheets, out, funcs)),
        Expr::Name(_, n) => funcs.push(format!("name:{n}")),
        Expr::Table(_) => funcs.push("table".into()),
        _ => {}
    }
}

fn a1(row: u32, col: u32) -> String {
    let mut c = col + 1;
    let mut s = String::new();
    while c > 0 {
        s.insert(0, (b'A' + ((c - 1) % 26) as u8) as char);
        c = (c - 1) / 26;
    }
    format!("{s}{}", row + 1)
}

fn show(v: &Value) -> String {
    match v {
        Value::Number(n) => format!("{n:?}"),
        Value::Text(t) => format!("{t:?}"),
        other => format!("{other:?}"),
    }
}

fn check(path: &str, raw: bool, now: Option<f64>, list: usize, cells: &[String]) -> (usize, usize) {
    let bytes: std::sync::Arc<[u8]> = std::fs::read(path).expect("a readable file").into();
    let mut doc = Compiler::new().with_layer(Sheets).read_arc(bytes, Some(path)).expect("a workbook");
    let Body::Workbook { sheets } = &doc.body else { return (0, 0) };
    let names: HashMap<String, usize> = sheets.iter().enumerate().map(|(i, s)| (s.name.to_lowercase(), i)).collect();
    let mut before: BTreeMap<(usize, u32, u32), (Value, String)> = BTreeMap::new();
    for (si, s) in sheets.iter().enumerate() {
        for (at, f) in office_sheets::sheet_formulas(&doc, si) {
            before.insert((si, at.row, at.col), (s.value(at).clone(), f));
        }
    }
    let original = doc.clone();
    let t = std::time::Instant::now();
    let edit = cells.iter().find_map(|c| c.strip_prefix("edit:"));
    let report = if let Some(edit) = edit {
        let (target, text) = edit.split_once('=').expect("Sheet!A1=text");
        let (sheet, cell) = target.rsplit_once('!').expect("Sheet!A1");
        let mut view =
            office_sheets::view::SheetsView::from_document_with_now(doc.clone(), office_core::Kind::Sheets, Some(now.unwrap_or(46000.5)));
        let s = view.sheets().iter().position(|x| x.name == sheet).expect("a sheet of that name");
        let at = CellRef::parse(cell).expect("a cell");
        let old = view.cell_info(s, at).input;
        view.set_input(s, at, text);
        view.undo();
        view.set_input(s, at, text);
        view.set_input(s, at, &old);
        let circular = view.circular().to_vec();
        doc = view.doc().clone();
        office_sheets::Recalculation { formulas: 0, circular, kept: Vec::new() }
    } else if raw {
        office_sheets::recalculate_raw(&mut doc, now)
    } else {
        office_sheets::recalculate_with_report(&mut doc, now)
    };
    let took = t.elapsed();
    let Body::Workbook { sheets } = &doc.body else { return (0, 0) };
    // `--cell Sheet!A1`: what the file had there and what it has now.
    let Body::Workbook { sheets: file_sheets } = &original.body else { return (0, 0) };
    // Cells array formulas fill, by the formula that fills them.
    let mut filled_by: HashMap<(usize, u32, u32), (usize, u32, u32)> = HashMap::new();
    for (si, s) in file_sheets.iter().enumerate() {
        for row in &s.rows {
            for c in &row.cells {
                let Some(f) = c.origin.get().and_then(|o| o.child(office_core::xml::ns::X, "f")) else { continue };
                let Some(range) = f.attr("ref").filter(|_| f.attr("t") == Some("array")).and_then(office_core::model::Range::parse) else {
                    continue;
                };
                for r in range.start.row..=range.end.row {
                    for cc in range.start.col..=range.end.col {
                        filled_by.insert((si, r, cc), (si, row.index, c.col));
                    }
                }
            }
        }
    }
    if let Some(dir) = cells.iter().find_map(|c| c.strip_prefix("save:")) {
        let name = std::path::Path::new(path).file_name().expect("a file name");
        let bytes = Compiler::new().with_layer(Sheets).write(&doc, office_core::Kind::Sheets).expect("a workbook writes");
        std::fs::write(std::path::Path::new(dir).join(name), bytes).expect("written");
    }
    for spec in cells.iter().filter(|c| !c.starts_with("edit:") && !c.starts_with("save:")) {
        // `--dump Sheet!A1:B9`: the range's values as worked out, one per line, row by row.
        if let Some(range) = spec.strip_prefix("dump:") {
            let (sheet, r) = range.rsplit_once('!').unwrap_or(("", range));
            let (Some(s), Some(r)) = (sheets.iter().position(|x| x.name == sheet), office_core::model::Range::parse(r)) else { continue };
            for row in r.start.row..=r.end.row {
                for col in r.start.col..=r.end.col {
                    println!("dump {}", show(sheets[s].value(CellRef::new(row, col))));
                }
            }
            continue;
        }
        if let Some(start) = spec.strip_prefix("trace:") {
            let (sheet, at) = start.rsplit_once('!').unwrap_or(("", start));
            let (Some(s), Some(at)) = (sheets.iter().position(|x| x.name == sheet), CellRef::parse(at)) else { continue };
            // Any difference at all: a tiny one upstream can grow into one that counts.
            let differs = |k: (usize, u32, u32)| {
                let (a, b) = (file_sheets[k.0].value(CellRef::new(k.1, k.2)), sheets[k.0].value(CellRef::new(k.1, k.2)));
                match (a, b) {
                    (Value::Number(x), Value::Number(y)) => x != y,
                    _ => !same(a, b),
                }
            };
            let mut cur = (s, at.row, at.col);
            let mut seen = std::collections::HashSet::new();
            'walk: while seen.insert(cur) {
                let own = filled_by.get(&cur).copied().unwrap_or(cur);
                let text = before.get(&own).map_or(String::new(), |b| b.1.clone());
                println!(
                    "  trace {}!{} (formula at {}) ={} file {} now {}",
                    sheets[cur.0].name,
                    a1(cur.1, cur.2),
                    a1(own.1, own.2),
                    text.chars().take(120).collect::<String>(),
                    show(file_sheets[cur.0].value(CellRef::new(cur.1, cur.2))),
                    show(sheets[cur.0].value(CellRef::new(cur.1, cur.2)))
                );
                let Ok(expr) = formula::parse(&text) else { break };
                let (mut rs, mut fs) = (Vec::new(), Vec::new());
                refs(&expr, own.0, &names, &mut rs, &mut fs);
                for (ts, r0, r1, c0, c1) in rs {
                    let (r1, c1) = (r1.min(r0 + 3000), c1.min(c0 + 400));
                    for r in r0..=r1 {
                        for c in c0..=c1 {
                            let k = (ts, r, c);
                            if k != cur && !seen.contains(&k) && differs(k) {
                                cur = k;
                                continue 'walk;
                            }
                        }
                    }
                }
                println!("  root: no precedent differs");
                break;
            }
            continue;
        }
        let (sheet, at) = spec.rsplit_once('!').unwrap_or(("", spec));
        let Some(s) = sheets.iter().position(|x| x.name == sheet) else { continue };
        let Some(at) = CellRef::parse(at) else { continue };
        let f = before.get(&(s, at.row, at.col)).map_or("", |b| b.1.as_str());
        println!("  {spec} ={f} file {} now {}", show(file_sheets[s].value(at)), show(sheets[s].value(at)));
    }
    let mut bad: BTreeMap<(usize, u32, u32), (Value, Value)> = BTreeMap::new();
    for (&(s, r, c), (old, _)) in &before {
        let new = sheets[s].value(CellRef::new(r, c));
        if !same(old, new) {
            bad.insert((s, r, c), (old.clone(), new.clone()));
        }
    }
    println!(
        "{path}: {} formulas, {} differ, {} circular, {} kept, recalculated in {took:?}",
        before.len(),
        bad.len(),
        report.circular.len(),
        report.kept.len()
    );
    for &(s, at) in report.circular.iter().take(12) {
        println!(
            "  circular: {}!{} ={}",
            sheets[s].name,
            a1(at.row, at.col),
            before.get(&(s, at.row, at.col)).map_or("", |b| b.1.as_str())
        );
    }
    let bad_keys: Vec<(usize, u32, u32)> = bad.keys().copied().collect();
    // Bad cells by sheet and row, for range lookups.
    let mut by_sheet: HashMap<usize, BTreeMap<u32, Vec<u32>>> = HashMap::new();
    for &(s, r, c) in &bad_keys {
        by_sheet.entry(s).or_default().entry(r).or_default().push(c);
    }
    for rows in by_sheet.values_mut() {
        rows.values_mut().for_each(|cols| cols.sort_unstable());
    }
    let mut roots: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut by_error: BTreeMap<String, usize> = BTreeMap::new();
    for (&(s, r, c), (old, new)) in &bad {
        *by_error
            .entry(match new {
                Value::Error(e) => e.to_string(),
                _ => "value".into(),
            })
            .or_default() += 1;
        let text = &before[&(s, r, c)].1;
        let Ok(expr) = formula::parse(text) else {
            roots.entry("(does not parse)".into()).or_default().push(format!("{}!{} ={text}", sheets[s].name, a1(r, c)));
            continue;
        };
        let (mut rs, mut funcs) = (Vec::new(), Vec::new());
        refs(&expr, s, &names, &mut rs, &mut funcs);
        let precedent_bad = rs.iter().any(|&(ts, r0, r1, c0, c1)| {
            by_sheet.get(&ts).is_some_and(|rows| {
                rows.range(r0..=r1).any(|(&br, cols)| {
                    let i = cols.partition_point(|&x| x < c0);
                    cols[i..].iter().take_while(|&&x| x <= c1).any(|&bc| (ts, br, bc) != (s, r, c))
                })
            })
        });
        if precedent_bad {
            continue;
        }
        funcs.sort();
        funcs.dedup();
        let kind = match new {
            Value::Error(e) => e.to_string(),
            _ => "value".into(),
        };
        let key = format!("{kind} {}", if funcs.is_empty() { "(plain)".into() } else { funcs.join(",") });
        roots.entry(key).or_default().push(format!(
            "{}!{} ={} file {} now {}",
            sheets[s].name,
            a1(r, c),
            text.chars().take(110).collect::<String>(),
            show(old),
            show(new)
        ));
    }
    println!("  results now: {by_error:?}");
    let mut roots: Vec<_> = roots.into_iter().collect();
    roots.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
    let root_count: usize = roots.iter().map(|(_, v)| v.len()).sum();
    println!("  roots (no precedent differs): {root_count}");
    for (k, v) in roots.iter().take(list) {
        println!("  {:6} {k}", v.len());
        for e in v.iter().take(3) {
            println!("           {e}");
        }
    }
    (before.len(), bad.len())
}
