// Reading the words in a picture, as main's image viewer does: for Find,
// for the Recognized text panel, and for a searchable PDF. Windows and macOS
// use the system's engine. Linux uses Tesseract, which must be installed.
use anyhow::{Context as _, Result, ensure};
use image::RgbaImage;

#[derive(Clone, Debug)]
pub struct Word {
    pub text: String,
    /// Left, top, right and bottom in the picture's pixels.
    pub rect: [f32; 4],
    pub line: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Recognized {
    pub words: Vec<Word>,
}

impl Recognized {
    /// The text, a line at a time.
    pub fn text(&self) -> String {
        let mut out = String::new();
        let mut line = None;
        for w in &self.words {
            match line {
                Some(l) if l == w.line => out.push(' '),
                Some(_) => out.push('\n'),
                None => {}
            }
            out.push_str(&w.text);
            line = Some(w.line);
        }
        out
    }
    /// The text as Markdown: lines a little apart start new paragraphs.
    pub fn markdown(&self) -> String {
        let mut out = String::new();
        let mut last: Option<(usize, f32, f32)> = None;
        for w in &self.words {
            let height = w.rect[3] - w.rect[1];
            match last {
                Some((l, _, _)) if l == w.line => out.push(' '),
                Some((_, bottom, h)) if w.rect[1] - bottom > h * 0.8 => out.push_str("\n\n"),
                Some(_) => out.push('\n'),
                None => {}
            }
            // Markdown would read these as formatting.
            for c in w.text.chars() {
                if matches!(c, '*' | '_' | '#' | '`' | '[' | ']' | '<' | '>' | '\\') {
                    out.push('\\');
                }
                out.push(c);
            }
            last = Some((w.line, w.rect[3], height.max(1.)));
        }
        out
    }
    /// Where a query is: for each match, one box per line it spans. Case
    /// and spacing don't matter, as on main.
    pub fn find(&self, query: &str) -> Vec<Vec<[f32; 4]>> {
        let fold = |s: &str| {
            s.chars()
                .filter(|c| !c.is_whitespace())
                .flat_map(char::to_lowercase)
                .map(|c| match c {
                    '‘' | '’' => '\'',
                    '“' | '”' => '"',
                    '–' | '—' => '-',
                    c => c,
                })
                .collect::<Vec<char>>()
        };
        let needle = fold(query);
        if needle.is_empty() {
            return vec![];
        }
        // Every word's folded characters, end to end, with the word each
        // character came from.
        let mut chars = vec![];
        let mut owner = vec![];
        for (i, w) in self.words.iter().enumerate() {
            for c in fold(&w.text) {
                chars.push(c);
                owner.push(i);
            }
        }
        let mut found = vec![];
        let mut at = 0;
        while at + needle.len() <= chars.len() && found.len() < 1000 {
            if chars[at..at + needle.len()] == needle[..] {
                let (first, last) = (owner[at], owner[at + needle.len() - 1]);
                let mut boxes: Vec<(usize, [f32; 4])> = vec![];
                for w in &self.words[first..=last] {
                    match boxes.last_mut() {
                        Some((line, b)) if *line == w.line => {
                            *b = [
                                b[0].min(w.rect[0]),
                                b[1].min(w.rect[1]),
                                b[2].max(w.rect[2]),
                                b[3].max(w.rect[3]),
                            ]
                        }
                        _ => boxes.push((w.line, w.rect)),
                    }
                }
                found.push(boxes.into_iter().map(|b| b.1).collect());
                at += needle.len();
            } else {
                at += 1;
            }
        }
        found
    }
    /// A PDF of the picture with its text as an invisible layer, so other
    /// readers can search and copy it.
    pub fn searchable_pdf(&self, image: &RgbaImage) -> Result<Vec<u8>> {
        let png = crate::image_edit::encode(image, image::ImageFormat::Png)?;
        let (w, h) = (image.width() as f64 * 0.75, image.height() as f64 * 0.75);
        let k = 0.75;
        let words = self
            .words
            .iter()
            .map(|word| office_pdf::OcrWordBox {
                text: word.text.clone(),
                x_pt: word.rect[0] as f64 * k,
                y_pt: word.rect[1] as f64 * k,
                w_pt: (word.rect[2] - word.rect[0]) as f64 * k,
                h_pt: (word.rect[3] - word.rect[1]) as f64 * k,
                baseline_y_pt: None,
                baseline_x0_pt: None,
                baseline_y0_pt: None,
                baseline_x1_pt: None,
                baseline_y1_pt: None,
                oriented_h_pt: None,
                rtl: false,
            })
            .collect();
        let page = office_pdf::ImagePdfPageInput {
            media_key: "image".into(),
            mime: "image/png".into(),
            width_pt: w,
            height_pt: h,
            ocr_layer: Some(office_pdf::OcrPageLayer {
                page_index: 0,
                page_width_pt: w,
                page_height_pt: h,
                words,
            }),
        };
        office_pdf::images_to_pdf_slices(
            &[page],
            &[("image", &png[..])].into(),
            &crate::pdf::fonts(),
        )
        .map_err(anyhow::Error::msg)
    }
    /// A Word document of the text.
    pub fn docx(&self) -> Result<Vec<u8>> {
        Ok(office_convert_wasm::convert_inner(
            self.markdown().as_bytes(),
            "Recognized text.md",
            "docx",
        )?)
    }
}

/// Reads the words in a picture.
pub fn recognize(image: &RgbaImage) -> Result<Recognized> {
    ensure!(
        image.width() > 0 && image.height() > 0,
        "This picture is empty"
    );
    Ok(Recognized {
        words: read(image)?,
    })
}

#[cfg(any(windows, target_os = "macos"))]
fn read(image: &RgbaImage) -> Result<Vec<Word>> {
    let page = writan_services::system_ocr::ocr_recognize(
        image.as_raw(),
        image.width(),
        image.height(),
        4,
        &[],
    )
    .map_err(anyhow::Error::msg)?;
    let value = serde_json::to_value(&page)?;
    let mut words = vec![];
    let mut line_no = 0;
    let empty = vec![];
    for block in value["blocks"].as_array().unwrap_or(&empty) {
        for paragraph in block["paragraphs"].as_array().unwrap_or(&empty) {
            for line in paragraph["lines"].as_array().unwrap_or(&empty) {
                for word in line["words"].as_array().unwrap_or(&empty) {
                    let b = &word["bbox"];
                    let get = |k: &str| b[k].as_f64().unwrap_or(0.) as f32;
                    let (x, y, w, h) = (get("x"), get("y"), get("w"), get("h"));
                    words.push(Word {
                        text: word["text"].as_str().unwrap_or_default().to_string(),
                        rect: [x, y, x + w, y + h],
                        line: line_no,
                    });
                }
                line_no += 1;
            }
        }
    }
    Ok(words)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn read(image: &RgbaImage) -> Result<Vec<Word>> {
    let input = tempfile::Builder::new().suffix(".png").tempfile()?;
    // PNG through the same in-memory encoder as the app's other pictures.
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image.clone())
        .into_luma8()
        .write_to(&mut png, image::ImageFormat::Png)?;
    std::fs::write(input.path(), png.into_inner())?;
    let output = std::process::Command::new("tesseract")
        .arg(input.path())
        .arg("stdout")
        .arg("tsv")
        .output()
        .map_err(|_| anyhow::anyhow!("Install Tesseract to recognize text"))?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    parse_tsv(&String::from_utf8_lossy(&output.stdout))
}

// Tesseract's TSV: level, page, block, paragraph, line and word numbers,
// then left, top, width, height, confidence and text. Level 5 is a word.
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
fn parse_tsv(tsv: &str) -> Result<Vec<Word>> {
    let mut words = vec![];
    let mut lines = std::collections::HashMap::new();
    for row in tsv.lines().skip(1) {
        let cols = row.split('\t').collect::<Vec<_>>();
        if cols.len() < 12 || cols[0] != "5" {
            continue;
        }
        let text = cols[11].trim();
        if text.is_empty() {
            continue;
        }
        let n = |i: usize| cols[i].parse::<f32>().context("Tesseract's output");
        let key = (
            cols[2].to_string(),
            cols[3].to_string(),
            cols[4].to_string(),
        );
        let next = lines.len();
        let line = *lines.entry(key).or_insert(next);
        let (x, y, w, h) = (n(6)?, n(7)?, n(8)?, n(9)?);
        words.push(Word {
            text: text.to_string(),
            rect: [x, y, x + w, y + h],
            line,
        });
    }
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tesseract_words_become_lines_and_matches() -> Result<()> {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
            5\t1\t1\t1\t1\t1\t10\t10\t40\t12\t95\tHello\n\
            5\t1\t1\t1\t1\t2\t55\t10\t50\t12\t95\tWorld\n\
            5\t1\t1\t1\t2\t1\t10\t30\t30\t12\t95\tagain\n";
        let r = Recognized {
            words: parse_tsv(tsv)?,
        };
        assert_eq!(r.text(), "Hello World\nagain");
        let hits = r.find("o wor");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0], vec![[10., 10., 105., 22.]]);
        let across = r.find("world AGAIN");
        assert_eq!(across[0].len(), 2);
        assert!(r.find("").is_empty());
        let pdf = r.searchable_pdf(&RgbaImage::from_pixel(200, 100, image::Rgba([255; 4])))?;
        let doc = hayro::hayro_syntax::Pdf::new(pdf).unwrap();
        assert!(crate::convert::pdf_text(&doc)?.contains("World"));
        Ok(())
    }
}
