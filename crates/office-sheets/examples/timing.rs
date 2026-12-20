//! Times each phase of opening, drawing and saving a workbook:
//! `cargo run --release -p office-sheets --example timing -- file.xlsx`.
//!
//! With `Sheet!A1=text` after the file, it also times opening as the app does (with the clock),
//! typing `text` into that cell, undoing it and typing it again.
use std::time::Instant;

use office_core::{Compiler, Kind};
use office_engine::measure::FixedMeasurer;
use office_sheets::view::SheetsView;
use office_sheets::Sheets;

fn main() {
    let path = std::env::args().nth(1).expect("an .xlsx file");
    if let Some(edit) = std::env::args().nth(2) {
        return edits(&path, &edit);
    }
    let bytes: std::sync::Arc<[u8]> = std::fs::read(&path).unwrap().into();
    let mut host = FixedMeasurer::default();
    phases(bytes.clone());
    let t = Instant::now();
    let core = Compiler::new().read_arc(bytes.clone(), Some(&path)).unwrap();
    println!("core read {:?}", t.elapsed());
    drop(core);
    let t = Instant::now();
    let doc = Compiler::new().with_layer(Sheets).read_arc(bytes.clone(), Some(&path)).unwrap();
    let read = t.elapsed();
    let t = Instant::now();
    let mut v = SheetsView::from_document_with_now(doc, Kind::Sheets, Some(46000.0));
    let calc = t.elapsed();
    let t = Instant::now();
    let rows = v.grid(0).rows;
    let grid = t.elapsed();
    let t = Instant::now();
    let p = v.paint(&mut host, 0, 0, 60, 0, 30);
    let paint = t.elapsed();
    let t = Instant::now();
    let json = serde_json::to_string(&p.items).unwrap();
    let ser = t.elapsed();
    let t = Instant::now();
    let out = v.save().unwrap();
    let save = t.elapsed();
    println!(
        "read {read:?} calc {calc:?} grid {grid:?} paint {paint:?} json {ser:?} ({} bytes) save {save:?} rows {rows} bytes {} -> {}",
        json.len(),
        bytes.len(),
        out.len()
    );
}

fn phases(bytes: std::sync::Arc<[u8]>) {
    use office_core::xml::stream;
    let t = Instant::now();
    let pkg = office_core::opc::Package::read_arc(bytes).unwrap();
    let a = t.elapsed();
    let t = Instant::now();
    let x = pkg.xml_bytes("xl/worksheets/sheet1.xml").unwrap();
    let b = t.elapsed();
    let t = Instant::now();
    let h = stream::parse_hollow(x, Some("sheetData")).unwrap();
    let c = t.elapsed();
    let t = Instant::now();
    let mut n = 0;
    stream::for_each_element(h.inner.as_deref().unwrap(), |_| {
        n += 1;
        Ok(())
    })
    .unwrap();
    let d = t.elapsed();
    println!("package {a:?} inflate {b:?} hollow {c:?} tokenize-rows {d:?} ({n} rows, {} bytes)", x.len());
}

/// Opens the workbook as the app does and times typing into one cell, undoing and typing again.
fn edits(path: &str, edit: &str) {
    use office_core::model::CellRef;
    let (target, text) = edit.split_once('=').expect("Sheet!A1=text");
    let (sheet, cell) = target.rsplit_once('!').expect("Sheet!A1");
    let bytes = std::fs::read(path).unwrap();
    let t = Instant::now();
    let mut v = SheetsView::open_with_now(&bytes, path, Some(46000.5)).unwrap();
    println!("open {:?}, {} circular", t.elapsed(), v.circular().len());
    let s = v.sheets().iter().position(|s| s.name == sheet.trim_matches('\'')).expect("a sheet of that name");
    let at = CellRef::parse(cell).expect("a cell");
    let before = v.cell_info(s, at).input;
    let t = Instant::now();
    v.set_input(s, at, text);
    println!("edit {:?}, {} circular", t.elapsed(), v.circular().len());
    let t = Instant::now();
    v.undo();
    println!("undo {:?} (back to {before:?})", t.elapsed());
    let t = Instant::now();
    v.set_input(s, at, text);
    println!("edit again {:?}", t.elapsed());
    let t = Instant::now();
    let out = v.save().unwrap();
    println!("save {:?} ({} bytes)", t.elapsed(), out.len());
}
