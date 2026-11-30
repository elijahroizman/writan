//! Times each phase of opening, drawing and saving a workbook:
//! `cargo run --release -p office-sheets --example timing -- file.xlsx`.
use std::time::Instant;

use office_core::{Compiler, Kind};
use office_engine::measure::FixedMeasurer;
use office_sheets::view::SheetsView;
use office_sheets::Sheets;

fn main() {
    let path = std::env::args().nth(1).expect("an .xlsx file");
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

#[allow(dead_code)]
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
