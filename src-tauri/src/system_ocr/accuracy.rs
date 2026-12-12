//! How well and how fast the system reads the scans in tests/fixtures/ocr, the same ones
//! `node scripts/compare-ocr.mjs` reads with Tesseract. Run with `--nocapture` for the table.

use super::{engine, recognize_gray, to_gray};
use std::path::PathBuf;

#[derive(serde::Deserialize)]
struct Scan {
    name: String,
    file: String,
    langs: Vec<String>,
    text: String,
}

/// The BCP 47 tags for the frontend's language codes (src/lib/ocr/system.ts).
fn tag(code: &str) -> &str {
    match code {
        "heb" => "he",
        "ara" => "ar",
        _ => "en-US",
    }
}

fn levenshtein<T: PartialEq>(expected: &[T], actual: &[T]) -> usize {
    let mut previous: Vec<usize> = (0..=actual.len()).collect();
    for (row, token) in expected.iter().enumerate() {
        let mut current = vec![row + 1];
        for (column, candidate) in actual.iter().enumerate() {
            current.push(
                (current[column] + 1)
                    .min(previous[column + 1] + 1)
                    .min(previous[column] + usize::from(token != candidate)),
            );
        }
        previous = current;
    }
    previous[actual.len()]
}

/// Without bidi controls and with single spaces, as compare-ocr.mjs measures.
fn normalize(text: &str) -> String {
    text.chars()
        .filter(
            |c| !matches!(*c as u32, 0x061C | 0x200E | 0x200F | 0x202A..=0x202E | 0x2066..=0x2069),
        )
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn error_rates(expected: &str, actual: &str) -> (f64, f64) {
    let (want, got) = (normalize(expected), normalize(actual));
    let chars = |s: &str| s.chars().collect::<Vec<_>>();
    let words = |s: &str| s.split(' ').map(str::to_owned).collect::<Vec<_>>();
    (
        levenshtein(&chars(&want), &chars(&got)) as f64 / chars(&want).len() as f64,
        levenshtein(&words(&want), &words(&got)) as f64 / words(&want).len() as f64,
    )
}

#[test]
fn system_ocr_reads_the_fixture_scans() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/ocr");
    let scans: Vec<Scan> =
        serde_json::from_slice(&std::fs::read(dir.join("scans.json")).unwrap()).unwrap();
    let mut table = vec![
        "| Scan | CER | WER | ms per page |".to_owned(),
        "| --- | ---: | ---: | ---: |".to_owned(),
    ];
    let mut failures = Vec::new();
    let mut first = true;
    for scan in &scans {
        let decoder = png::Decoder::new(std::io::BufReader::new(
            std::fs::File::open(dir.join(&scan.file)).unwrap(),
        ));
        let mut reader = decoder.read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgba, "{}", scan.file);
        let gray = to_gray(info.width, info.height, 4, &pixels[..info.buffer_size()]).unwrap();
        let langs: Vec<String> = scan.langs.iter().map(|c| tag(c).to_owned()).collect();
        if first {
            // Loading the engine isn't counted.
            recognize_gray(&gray, &langs, engine::max_side(), &mut engine::recognize).unwrap();
            first = false;
        }
        let mut times = Vec::new();
        let mut text = String::new();
        for _ in 0..3 {
            let page =
                recognize_gray(&gray, &langs, engine::max_side(), &mut engine::recognize).unwrap();
            times.push(page.elapsed_ms);
            text = page.text;
        }
        times.sort_by(f64::total_cmp);
        let (cer, wer) = error_rates(&scan.text, &text);
        table.push(format!(
            "| {} | {:.1}% | {:.1}% | {:.0} |",
            scan.name,
            cer * 100.0,
            wer * 100.0,
            times[1]
        ));
        println!("{}: {text:?}", scan.name);
        // Upright English, clean or not, must read well everywhere.
        if scan.name.contains("English") && !scan.name.contains("Mixed") && cer > 0.05 {
            failures.push(format!(
                "{}: {:.1}% of characters wrong",
                scan.name,
                cer * 100.0
            ));
        }
    }
    println!("{}", table.join("\n"));
    assert!(failures.is_empty(), "{failures:#?}");
}
