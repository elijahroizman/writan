//! Native 64-bit Rust batch benchmark against the deterministic perf corpus.
//! Emits structured JSON so `scripts/perf-desktop.mjs` can compare native Rust vs. WASM workers.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use office_convert_wasm::{convert_inner, to_markdown_inner};
use office_engine::measure::FixedMeasurer;
use office_pdf::{images_to_pdf_slices, ImagePdfPageInput};
use office_sheets::view::SheetsView;
use office_slides::view::SlidesView;
use office_word::view::WordView;
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StepResult {
    ms: f64,
    input_bytes: usize,
    output_bytes: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NativeReport {
    corpus_dir: String,
    rss_before_mb: Option<f64>,
    rss_after_mb: Option<f64>,
    peak_rss_mb: Option<f64>,
    docx_open_ms: f64,
    docx_layout_ms: f64,
    docx_save_ms: f64,
    docx_pages: usize,
    formula_xlsx_open_ms: f64,
    formula_xlsx_save_ms: f64,
    pptx_open_ms: f64,
    pptx_save_ms: f64,
    docx_to_md: StepResult,
    xlsx_to_md: StepResult,
    md_to_docx: StepResult,
    images_batch12_pdf: StepResult,
}

fn round1(ms: f64) -> f64 {
    (ms * 10.0).round() / 10.0
}

fn elapsed_ms(t: Instant) -> f64 {
    round1(t.elapsed().as_secs_f64() * 1000.0)
}

#[cfg(target_os = "linux")]
fn proc_status_mb(key: &str) -> Option<f64> {
    let text = fs::read_to_string("/proc/self/status").ok()?;
    let kb = text
        .lines()
        .find_map(|line| line.strip_prefix(key))
        .and_then(|v| v.split_whitespace().next())
        .and_then(|n| n.parse::<f64>().ok())?;
    Some((kb / 1024.0 * 10.0).round() / 10.0)
}

#[cfg(not(target_os = "linux"))]
fn proc_status_mb(_key: &str) -> Option<f64> {
    None
}

fn read_bytes(dir: &Path, rel: &str) -> Vec<u8> {
    let p = dir.join(rel);
    fs::read(&p).unwrap_or_else(|e| panic!("failed to read {}: {e}", p.display()))
}

fn main() {
    let corpus_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("tests/stress/perf/generated"));

    let rss_before_mb = proc_status_mb("VmRSS:");

    let docx_bytes = read_bytes(&corpus_dir, "large-document.docx");
    let formula_bytes = read_bytes(&corpus_dir, "formula-workbook.xlsx");
    let pptx_bytes = read_bytes(&corpus_dir, "large-deck.pptx");
    let md_bytes = read_bytes(&corpus_dir, "large-notes.md");

    let mut img_blobs: Vec<(String, Vec<u8>)> = Vec::with_capacity(12);
    for idx in 1..=12 {
        let name = format!("images/img{idx:02}.png");
        img_blobs.push((format!("img{idx:02}"), read_bytes(&corpus_dir, &name)));
    }

    // 1. Word open, layout, save
    let mut host = FixedMeasurer::default();
    let t = Instant::now();
    let mut word = WordView::open(&docx_bytes).expect("open large-document.docx");
    let docx_open_ms = elapsed_ms(t);
    let t = Instant::now();
    word.layout(&mut host);
    let docx_layout_ms = elapsed_ms(t);
    let docx_pages = word.page_count();
    let t = Instant::now();
    let _docx_saved = word.save().expect("save large-document.docx");
    let docx_save_ms = elapsed_ms(t);
    drop(word);

    // 2. Formula XLSX open + save
    let t = Instant::now();
    let mut sheets = SheetsView::open(&formula_bytes, "formula-workbook.xlsx")
        .expect("open formula-workbook.xlsx");
    let formula_xlsx_open_ms = elapsed_ms(t);
    let t = Instant::now();
    let _xlsx_saved = sheets.save().expect("save formula-workbook.xlsx");
    let formula_xlsx_save_ms = elapsed_ms(t);
    drop(sheets);

    // 3. PPTX open + save
    let t = Instant::now();
    let mut slides = SlidesView::open(&pptx_bytes).expect("open large-deck.pptx");
    let pptx_open_ms = elapsed_ms(t);
    let t = Instant::now();
    let _pptx_saved = slides.save().expect("save large-deck.pptx");
    let pptx_save_ms = elapsed_ms(t);
    drop(slides);

    // 4. Conversions
    let t = Instant::now();
    let docx_md = to_markdown_inner(&docx_bytes, "large-document.docx").expect("docx->md");
    let docx_to_md = StepResult {
        ms: elapsed_ms(t),
        input_bytes: docx_bytes.len(),
        output_bytes: docx_md.len(),
    };

    let t = Instant::now();
    let xlsx_md = to_markdown_inner(&formula_bytes, "formula-workbook.xlsx").expect("xlsx->md");
    let xlsx_to_md = StepResult {
        ms: elapsed_ms(t),
        input_bytes: formula_bytes.len(),
        output_bytes: xlsx_md.len(),
    };

    let t = Instant::now();
    let md_docx = convert_inner(&md_bytes, "large-notes.md", "docx").expect("md->docx");
    let md_to_docx = StepResult {
        ms: elapsed_ms(t),
        input_bytes: md_bytes.len(),
        output_bytes: md_docx.len(),
    };

    // 5. Batch 12-image PDF export
    let mut media_map: HashMap<&str, &[u8]> = HashMap::with_capacity(img_blobs.len());
    let mut pages = Vec::with_capacity(img_blobs.len());
    let mut img_total_bytes = 0usize;
    for (key, bytes) in &img_blobs {
        img_total_bytes += bytes.len();
        media_map.insert(key.as_str(), bytes.as_slice());
        pages.push(ImagePdfPageInput {
            media_key: key.clone(),
            mime: "image/png".into(),
            width_pt: 480.0,
            height_pt: 315.0,
            ocr_layer: None,
        });
    }
    let fonts: HashMap<&str, &[u8]> = HashMap::new();
    let t = Instant::now();
    let pdf_out = images_to_pdf_slices(&pages, &media_map, &fonts).expect("images_to_pdf");
    let images_batch12_pdf = StepResult {
        ms: elapsed_ms(t),
        input_bytes: img_total_bytes,
        output_bytes: pdf_out.len(),
    };

    let rss_after_mb = proc_status_mb("VmRSS:");
    let peak_rss_mb = proc_status_mb("VmHWM:");

    let report = NativeReport {
        corpus_dir: corpus_dir.display().to_string(),
        rss_before_mb,
        rss_after_mb,
        peak_rss_mb,
        docx_open_ms,
        docx_layout_ms,
        docx_save_ms,
        docx_pages,
        formula_xlsx_open_ms,
        formula_xlsx_save_ms,
        pptx_open_ms,
        pptx_save_ms,
        docx_to_md,
        xlsx_to_md,
        md_to_docx,
        images_batch12_pdf,
    };

    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
