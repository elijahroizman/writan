//! How well and how fast the system reads the scans in tests/fixtures/ocr, the same ones
//! `node scripts/compare-ocr.mjs` reads with Tesseract. Run with `--nocapture` for the table.
//! Scans in a language the system doesn't read are left out, as Writan doesn't offer it there.

use super::{engine, pick_languages, recognize_gray, to_gray, Gray, Page, Plan, RawLine};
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
        .filter(|c| {
            !matches!(
                *c as u32,
                0x061C | 0x200E | 0x200F | 0x202A..=0x202E | 0x2066..=0x2069
            )
        })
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

/// The scans in a language the system reads, with their pixels and language tags.
fn scans() -> Vec<(Scan, Gray, Vec<String>)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/ocr");
    let scans: Vec<Scan> =
        serde_json::from_slice(&std::fs::read(dir.join("scans.json")).unwrap()).unwrap();
    let available = engine::languages();
    println!("The system reads {}", available.join(", "));
    scans
        .into_iter()
        .filter_map(|scan| {
            let langs: Vec<String> = scan.langs.iter().map(|c| tag(c).to_owned()).collect();
            if pick_languages(&langs, &available).len() < langs.len() {
                println!("{}: not offered here", scan.name);
                return None;
            }
            let decoder = png::Decoder::new(std::io::BufReader::new(
                std::fs::File::open(dir.join(&scan.file)).unwrap(),
            ));
            let mut reader = decoder.read_info().unwrap();
            let mut pixels = vec![0; reader.output_buffer_size()];
            let info = reader.next_frame(&mut pixels).unwrap();
            assert_eq!(info.color_type, png::ColorType::Rgba, "{}", scan.file);
            let gray = to_gray(info.width, info.height, 4, &pixels[..info.buffer_size()]).unwrap();
            Some((scan, gray, langs))
        })
        .collect()
}

/// The most memory the process has held, in bytes.
fn peak_memory() -> f64 {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: getrusage fills the struct it's given.
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
        // Bytes on macOS.
        usage.ru_maxrss as f64
    }
    #[cfg(windows)]
    {
        let out = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!("(Get-Process -Id {}).PeakWorkingSet64", std::process::id()),
            ])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
    }
}

/// Each scan read three times after one page to start the engine: the text of the last reading
/// and the median time.
fn measure(
    scans: &[(Scan, Gray, Vec<String>)],
    plan: Plan,
    read: &mut impl FnMut(&Gray, &[String], bool) -> Result<Vec<RawLine>, String>,
) -> Vec<(Page, f64)> {
    recognize_gray(&scans[0].1, &scans[0].2, plan, read).unwrap();
    scans
        .iter()
        .map(|(_, gray, langs)| {
            let mut times = Vec::new();
            let mut last = None;
            for _ in 0..3 {
                let page = recognize_gray(gray, langs, plan, read).unwrap();
                times.push(page.elapsed_ms);
                last = Some(page);
            }
            times.sort_by(f64::total_cmp);
            (last.unwrap(), times[1])
        })
        .collect()
}

#[test]
fn system_ocr_reads_the_fixture_scans() {
    let scans = scans();
    let before = peak_memory();
    let results = measure(&scans, engine::plan(), &mut engine::read);
    let added = (peak_memory() - before) / 1e6;
    let mut table = vec![
        "| Scan | CER | WER | ms per page |".to_owned(),
        "| --- | ---: | ---: | ---: |".to_owned(),
    ];
    let mut failures = Vec::new();
    for ((scan, _, _), (page, ms)) in scans.iter().zip(&results) {
        let (cer, wer) = error_rates(&scan.text, &page.text);
        table.push(format!(
            "| {} | {:.1}% | {:.1}% | {ms:.0} |",
            scan.name,
            cer * 100.0,
            wer * 100.0
        ));
        println!("{}: {:?}", scan.name, page.text);
        // Every scan in a language the system reads must read well.
        if cer > 0.05 {
            failures.push(format!(
                "{}: {:.1}% of characters wrong",
                scan.name,
                cer * 100.0
            ));
        }
    }
    println!("{}", table.join("\n"));
    println!("Peak memory added: {added:.0} MB");
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Ways Vision could read, to choose the fastest that reads every scan well:
/// `cargo test --lib system_ocr::accuracy::vision_variants -- --ignored --nocapture`.
#[cfg(target_os = "macos")]
#[test]
#[ignore]
fn vision_variants() {
    use super::macos::{read_with, Options};
    let scans = scans();
    let o = |fast, correction, reuse| Options {
        fast,
        correction,
        reuse,
    };
    let plan = |max_side, careful_below| Plan {
        max_side,
        good_confidence: 45.0,
        careful_below,
    };
    let accurate = o(false, true, true);
    let variants = [
        ("accurate", plan(6000, None), accurate, accurate),
        (
            "accurate, new request",
            plan(6000, None),
            o(false, true, false),
            o(false, true, false),
        ),
        (
            "accurate, no correction",
            plan(6000, None),
            o(false, false, true),
            o(false, false, true),
        ),
        ("accurate, 2000 px", plan(2000, None), accurate, accurate),
        ("accurate, 1600 px", plan(1600, None), accurate, accurate),
        ("accurate, 1200 px", plan(1200, None), accurate, accurate),
        ("fast", plan(6000, None), o(true, true, true), accurate),
        (
            "fast, no correction",
            plan(6000, None),
            o(true, false, true),
            accurate,
        ),
        (
            "fast, 1600 px",
            plan(1600, None),
            o(true, true, true),
            accurate,
        ),
        (
            "fast, then accurate < 60",
            plan(6000, Some(60.0)),
            o(true, true, true),
            accurate,
        ),
        (
            "fast, then accurate < 80",
            plan(6000, Some(80.0)),
            o(true, true, true),
            accurate,
        ),
        (
            "fast, then accurate < 60, 1600 px",
            plan(1600, Some(60.0)),
            o(true, true, true),
            accurate,
        ),
        (
            "fast no correction, then accurate < 60",
            plan(6000, Some(60.0)),
            o(true, false, true),
            accurate,
        ),
    ];
    let mut header = "| Variant | Total ms | Worst CER |".to_owned();
    let mut rule = "| --- | ---: | ---: |".to_owned();
    for (scan, _, _) in &scans {
        header += &format!(" {} |", scan.name);
        rule += " ---: |";
    }
    let mut rows = vec![header, rule];
    for (name, plan, quick, careful) in variants {
        let results = measure(&scans, plan, &mut |g, l, c| {
            read_with(g, l, if c { careful } else { quick })
        });
        let mut row = String::new();
        let (mut total, mut worst) = (0.0, 0.0f64);
        for ((scan, _, _), (page, ms)) in scans.iter().zip(&results) {
            let (cer, _) = error_rates(&scan.text, &page.text);
            total += ms;
            worst = worst.max(cer);
            row += &format!(
                " {ms:.0} ms, {:.1}%, {:.0} |",
                cer * 100.0,
                page.mean_confidence
            );
        }
        rows.push(format!(
            "| {name} | {total:.0} | {:.1}% |{row}",
            worst * 100.0
        ));
        println!("{}", rows.last().unwrap());
    }
    println!("{}", rows.join("\n"));
}
