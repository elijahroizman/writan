//! Use the same conversion engine as the browser. PDF positions come from
//! the same interpreter and page transform as the on-screen renderer.
use super::{File, Workspace};
use anyhow::{Result, ensure};
use gpui::{Context, Window};
use hayro::{
    hayro_interpret::{
        self as pdf, DrawMode, DrawProps, TransformExt, font::GlyphRun, hayro_cmap::BfString,
    },
    kurbo::{BezPath, Rect},
};
use serde_json::{Value, json};
use std::path::Path;
use writan_services::cli::OpenRequest;

#[derive(Default)]
struct Layout {
    plain: Option<Plain>,
    /// Converting to Word: also keep styles, lines, boxes and pictures.
    word: bool,
    styles: Vec<Style>,
    rules: Vec<Value>,
    boxes: Vec<Value>,
    images: Vec<Rect>,
    /// Shapes that are neither lines nor boxes: parts of charts and diagrams.
    drawings: Vec<Rect>,
}

/// Groups drawn shapes that touch into drawings, and keeps those with
/// little text inside, as main takes a chart or diagram as a picture.
fn figures(shapes: &[Rect], page: Rect, fragments: &[Value]) -> Vec<Rect> {
    let mut groups: Vec<Rect> = vec![];
    for s in shapes.iter().take(4000) {
        let mut r = s.inflate(6., 6.);
        // Merge every group this one touches, until none is left.
        loop {
            let before = groups.len();
            groups.retain(|g| {
                if g.intersect(r).area() > 0. || (g.overlaps(r)) {
                    r = r.union(*g);
                    false
                } else {
                    true
                }
            });
            if groups.len() == before {
                break;
            }
        }
        groups.push(r);
    }
    let text_in = |g: &Rect| {
        fragments
            .iter()
            .filter(|f| {
                let n = |k: &str| f[k].as_f64().unwrap_or(0.);
                let (cx, cy) = (n("x") + n("w") / 2., n("y") + n("h") / 2.);
                g.contains(hayro::kurbo::Point::new(cx, cy))
            })
            .map(|f| {
                f["spans"].as_array().map_or(0, |s| {
                    s.iter()
                        .map(|s| s["text"].as_str().unwrap_or("").trim().len())
                        .sum()
                })
            })
            .sum::<usize>()
    };
    groups
        .into_iter()
        .map(|g| g.inflate(-6., -6.).intersect(page))
        .filter(|g| {
            g.width() >= 24.
                && g.height() >= 24.
                && g.area() < page.area() * 0.75
                && text_in(g) < (g.area() / 400.).max(40.) as usize
        })
        .collect()
}

/// How a run of text is drawn, for Word.
#[derive(Clone, Default, PartialEq)]
struct Style {
    font: Option<String>,
    bold: bool,
    italic: bool,
    /// `RRGGBB`, unless black.
    color: Option<String>,
    /// Invisible text: a scan's text layer.
    ocr: bool,
}

/// PDF's standard fonts and common PostScript names as the fonts Word
/// documents use, as main's KNOWN_FONTS.
const KNOWN_FONTS: &[(&str, &str)] = &[
    ("helvetica", "Arial"),
    ("arial", "Arial"),
    ("arialnarrow", "Arial Narrow"),
    ("times", "Times New Roman"),
    ("timesroman", "Times New Roman"),
    ("timesnewroman", "Times New Roman"),
    ("courier", "Courier New"),
    ("couriernew", "Courier New"),
    ("symbol", "Symbol"),
    ("zapfdingbats", "Wingdings"),
    ("carlito", "Calibri"),
    ("caladea", "Cambria"),
    ("liberationsans", "Arial"),
    ("liberationserif", "Times New Roman"),
    ("liberationmono", "Courier New"),
    ("arimo", "Arial"),
    ("tinos", "Times New Roman"),
    ("cousine", "Courier New"),
    ("nimbussans", "Arial"),
    ("nimbussansl", "Arial"),
    ("nimbussanl", "Arial"),
    ("nimbusroman", "Times New Roman"),
    ("nimbusromno9l", "Times New Roman"),
    ("nimbusmono", "Courier New"),
    ("nimbusmonol", "Courier New"),
    ("nimbusmonl", "Courier New"),
    ("texgyreheros", "Arial"),
    ("texgyretermes", "Times New Roman"),
    ("texgyrecursor", "Courier New"),
    ("texgyrepagella", "Cambria"),
    ("texgyreadventor", "Arial"),
    ("urwpalladio", "Cambria"),
    ("urwpalladiol", "Cambria"),
    ("urwgothic", "Arial"),
    ("urwgothicl", "Arial"),
    ("cmr", "Times New Roman"),
    ("cmbx", "Times New Roman"),
    ("cmti", "Times New Roman"),
    ("cmss", "Arial"),
    ("cmtt", "Courier New"),
    ("lmroman", "Times New Roman"),
    ("lmsans", "Arial"),
    ("lmmono", "Courier New"),
];
fn known(name: &str) -> Option<&'static str> {
    KNOWN_FONTS
        .iter()
        .find(|(k, _)| *k == name)
        .map(|(_, v)| *v)
}
/// A family name from a PDF font's name, as main's cleanFontName:
/// `ABCDEF+TimesNewRomanPS-BoldMT` is Times New Roman.
fn clean_font_name(raw: &str) -> Option<String> {
    let mut name = raw.trim();
    if name.len() > 7
        && name.as_bytes()[6] == b'+'
        && name[..6].bytes().all(|b| b.is_ascii_uppercase())
    {
        name = &name[7..];
    }
    let lower = name.to_ascii_lowercase();
    if name.is_empty() || lower.starts_with("foxit") || lower.starts_with("chrome") {
        return None;
    }
    let name = name.split([',', '-']).next()?.trim();
    let compact = name.replace(char::is_whitespace, "").to_ascii_lowercase();
    let compact = ["psmt", "ps", "mt"]
        .iter()
        .find_map(|s| compact.strip_suffix(s))
        .unwrap_or(&compact)
        .to_string();
    if let Some(k) = known(&compact) {
        return Some(k.into());
    }
    let mut name = ["PSMT", "PS", "MT"]
        .iter()
        .find_map(|s| name.strip_suffix(s))
        .unwrap_or(name)
        .to_string();
    const STYLES: [&str; 12] = [
        "Bold",
        "Italic",
        "Oblique",
        "Regular",
        "Medium",
        "Light",
        "Semibold",
        "SemiBold",
        "Black",
        "Heavy",
        "Book",
        "Condensed",
    ];
    if !name.contains(char::is_whitespace) {
        let mut styleless = name.clone();
        while let Some(s) = STYLES.iter().find_map(|s| styleless.strip_suffix(s)) {
            styleless = s.to_string();
        }
        if styleless.len() >= 2 {
            name = styleless;
        }
        if let Some(k) = known(&name.to_ascii_lowercase()) {
            return Some(k.into());
        }
        // TimesNewRoman reads Times New Roman.
        let mut spaced = String::new();
        let mut last = ' ';
        for c in name.chars() {
            if c.is_uppercase() && last.is_lowercase() {
                spaced.push(' ');
            }
            spaced.push(c);
            last = c;
        }
        name = spaced;
    }
    let name = name.trim().to_string();
    (!name.is_empty()).then_some(name)
}
fn hex([r, g, b, _]: [u8; 4]) -> String {
    format!("{r:02X}{g:02X}{b:02X}")
}

/// A glyph's text, kept inline when short, so reading a page allocates once
/// per page rather than once per glyph.
#[derive(Clone, PartialEq)]
enum Text {
    Inline([u8; 14], u8),
    Heap(Box<str>),
}
impl Text {
    fn new(s: &str) -> Self {
        if s.len() <= 14 {
            let mut buf = [0; 14];
            buf[..s.len()].copy_from_slice(s.as_bytes());
            Self::Inline(buf, s.len() as u8)
        } else {
            Self::Heap(s.into())
        }
    }
}
impl std::ops::Deref for Text {
    type Target = str;
    fn deref(&self) -> &str {
        match self {
            // Built from a &str, so the bytes are UTF-8.
            Self::Inline(buf, len) => std::str::from_utf8(&buf[..*len as usize]).unwrap_or(""),
            Self::Heap(s) => s,
        }
    }
}

/// One glyph of a page's text, in content order.
struct Letter {
    text: Text,
    /// Whether its text has right-to-left letters, is all CJK, is all space,
    /// or is all space and punctuation, worked out once.
    rtl: bool,
    cjk: bool,
    space: bool,
    mark: bool,
    /// Its box on the page as shown, in points.
    rect: [f32; 4],
    /// Where it starts and ends along its line, and its baseline across it.
    u0: f64,
    u1: f64,
    v: f64,
    size: f64,
    angle: f64,
    /// Its style in `Layout::styles`, and where its baseline starts on the
    /// page as shown.
    style: usize,
    origin: (f64, f64),
}

/// Two glyphs further apart than this many font sizes are on separate lines:
/// a column gap or a table cell, as main's GAP_SPLIT.
const GAP_SPLIT: f64 = 1.2;
/// A gap this many font sizes wide is a space where the PDF has none. Main's
/// GAP_SPACE is 0.22 of the glyphs' drawn height, about half the font size
/// for Latin text.
const GAP_SPACE: f64 = 0.11;

fn rtl(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}
fn cjk(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF)
}

#[derive(Default)]
struct Plain {
    letters: Vec<Letter>,
    /// Where the last run's glyphs start and end, where this run's start,
    /// and how many glyphs this run has drawn so far.
    last_run: (usize, usize),
    run_start: usize,
    in_run: usize,
}
impl Plain {
    fn begin_run(&mut self) {
        if self.letters.len() > self.run_start {
            self.last_run = (self.run_start, self.letters.len());
        }
        self.run_start = self.letters.len();
        self.in_run = 0;
    }
    fn push(&mut self, letter: Letter) {
        // A run drawn again over the last one, as for fake bold or a shadow,
        // reads once: each glyph is checked against the one drawn at the
        // same place in the last run.
        let k = self.in_run;
        self.in_run += 1;
        let (start, end) = self.last_run;
        if let Some(l) = self.letters[start..end].get(k)
            && (l.u0 - letter.u0).abs() < letter.size * 0.2
            && (l.v - letter.v).abs() < letter.size * 0.2
            && (l.angle - letter.angle).abs() < 1.
            && l.text == letter.text
        {
            return;
        }
        self.letters.push(letter);
    }
    // Splits the glyphs into lines in content order: a new line where the
    // baseline or direction changes, or across a wide gap.
    fn lines(&self) -> Vec<Vec<usize>> {
        let mut lines: Vec<Vec<usize>> = vec![];
        for (i, l) in self.letters.iter().enumerate() {
            let joins = lines.last().and_then(|line| line.last()).is_some_and(|&j| {
                let p = &self.letters[j];
                let size = p.size.max(l.size);
                let gap = if l.rtl || p.rtl {
                    (l.u0 - p.u1).abs().min((p.u0 - l.u1).abs())
                } else {
                    l.u0 - p.u1
                };
                // A mark or space drawn back at the other end of its line,
                // as a right-to-left paragraph puts a sentence's full stop,
                // stays on the line.
                let mark = l.mark;
                (p.v - l.v).abs() <= size * 0.55
                    && (p.angle - l.angle).abs() <= 1.
                    && gap <= size * GAP_SPLIT
                    && (l.u1 >= p.u0 - size * GAP_SPLIT || mark)
            });
            match lines.last_mut() {
                Some(line) if joins => line.push(i),
                _ => lines.push(vec![i]),
            }
        }
        lines
    }
    // A line's glyphs in reading order. A line with right-to-left letters
    // reads from the right, with runs of Latin letters and digits kept left
    // to right inside it.
    fn order(&self, mut line: Vec<usize>) -> Vec<usize> {
        if !line.iter().any(|&i| self.letters[i].rtl) {
            return line;
        }
        line.sort_by(|&a, &b| self.letters[b].u0.total_cmp(&self.letters[a].u0));
        let ltr = |i: usize| {
            let t = &self.letters[i].text;
            t.chars().any(|c| c.is_alphanumeric()) && !t.chars().any(rtl)
        };
        let mut out = Vec::with_capacity(line.len());
        let mut k = 0;
        while k < line.len() {
            if !ltr(line[k]) {
                out.push(line[k]);
                k += 1;
                continue;
            }
            // A run of left-to-right glyphs, with the marks and spaces
            // between them.
            let mut end = k + 1;
            let mut last = k;
            while end < line.len() {
                if ltr(line[end]) {
                    last = end;
                } else if !self.letters[line[end]]
                    .text
                    .chars()
                    .all(|c| c.is_whitespace() || c.is_ascii_punctuation())
                {
                    break;
                }
                end += 1;
            }
            out.extend(line[k..=last].iter().rev());
            k = last + 1;
        }
        out
    }
    // Whether line `b` goes on the paragraph of line `a`, as main's
    // breaksBefore: the next line down, close below, the same size, under it,
    // not indented, and not after a short line that ends a sentence.
    fn same_paragraph(&self, a: &[usize], b: &[usize], a_text: &str) -> bool {
        let extent = |line: &[usize]| {
            let l = |i: &usize| &self.letters[*i];
            let u0 = line.iter().map(|i| l(i).u0).fold(f64::MAX, f64::min);
            let u1 = line.iter().map(|i| l(i).u1).fold(f64::MIN, f64::max);
            let h = line.iter().map(|i| l(i).size).fold(0., f64::max);
            let v = line.iter().map(|i| l(i).v).sum::<f64>() / line.len().max(1) as f64;
            (u0, u1, v, h, l(&line[0]).angle)
        };
        let (a0, a1, av, ah, aa) = extent(a);
        let (b0, b1, bv, bh, ba) = extent(b);
        let h = ah.min(bh);
        let (a_top, a_bottom) = (av - ah * 0.8, av + ah * 0.2);
        let b_top = bv - bh * 0.8;
        let sentence = a_text.trim_end().ends_with([
            '.', '!', '?', ':', ';', '。', '！', '？', '」', '』', '"', '”', ')',
        ]);
        (aa - ba).abs() <= 1.
            && b_top >= a_bottom - h * 0.5
            && b_top - a_bottom <= h * 0.6
            && ah.max(bh) <= h * 1.15
            && a1.min(b1) - a0.max(b0) >= (a1 - a0).min(b1 - b0) * 0.3
            && b0 <= a0 + bh * 0.8
            && !(a1 < b1 - bh * 3. && sentence)
            && a_top.is_finite()
    }
    /// The page's lines for Word, as main's layout: a fragment per line,
    /// split into spans where the font, size, color or link changes, with a
    /// space where the PDF has one or leaves a gap.
    fn fragments(&self, styles: &[Style], links: &[([f64; 4], String)]) -> Vec<Value> {
        struct Span {
            text: String,
            x0: f64,
            x1: f64,
            baseline: f64,
            size: f64,
            style: usize,
            link: Option<usize>,
        }
        struct Frag {
            rect: [f64; 4],
            baseline: f64,
            size: f64,
            rtl: bool,
            ocr: bool,
            angle: f64,
            spans: Vec<Span>,
        }
        let plain = Style::default();
        let style = |i: usize| styles.get(i).unwrap_or(&plain);
        let flush = |f: Frag, out: &mut Vec<Value>| {
            let spans = f
                .spans
                .iter()
                .filter(|s| !s.text.is_empty())
                .map(|s| {
                    let st = style(s.style);
                    let mut span = json!({"text": s.text.trim_end(), "x": s.x0, "w": s.x1 - s.x0,
                        "baseline": s.baseline, "size": s.size, "bold": st.bold, "italic": st.italic});
                    if let Some(font) = &st.font {
                        span["font"] = font.clone().into();
                    }
                    if let Some(c) = &st.color {
                        span["color"] = c.clone().into();
                    }
                    if let Some(l) = s.link {
                        span["link"] = links[l].1.clone().into();
                    }
                    span
                })
                .collect::<Vec<_>>();
            if spans
                .iter()
                .any(|s| !s["text"].as_str().unwrap_or("").trim().is_empty())
            {
                let [x0, y0, x1, y1] = f.rect;
                let mut v = json!({"x": x0, "y": y0, "w": x1 - x0, "h": y1 - y0,
                    "baseline": f.baseline, "size": f.size, "rtl": f.rtl, "spans": spans});
                if f.ocr {
                    v["ocr"] = true.into();
                }
                if f.angle != 0. {
                    v["angle"] = f.angle.into();
                }
                out.push(v);
            }
        };
        let mut out = vec![];
        // Lines in reading order, split where a gap is wider than 0.8 of the
        // font size, as main joins characters into fragments.
        for line in self.lines() {
            let rtl_line = line.iter().any(|&i| self.letters[i].rtl);
            let mut frag: Option<Frag> = None;
            let mut pending = false;
            let mut previous: Option<&Letter> = None;
            for i in self.order(line) {
                let l = &self.letters[i];
                if l.space {
                    pending = true;
                    continue;
                }
                let st = style(l.style);
                let r = l.rect.map(f64::from);
                let (cx, cy) = ((r[0] + r[2]) / 2., (r[1] + r[3]) / 2.);
                let link = links
                    .iter()
                    .position(|(b, _)| cx >= b[0] && cx <= b[2] && cy >= b[1] && cy <= b[3]);
                let angle = {
                    let a = l.angle.rem_euclid(360.);
                    [0., 90., 180., 270., 360.]
                        .into_iter()
                        .find(|q| (a - q).abs() <= 5.)
                        .map_or(a.round(), |q| q % 360.)
                };
                let gap = previous.map(|p| {
                    if p.rtl || l.rtl {
                        p.u0 - l.u1
                    } else {
                        l.u0 - p.u1
                    }
                });
                let cjk_pair = previous.is_some_and(|p| p.cjk && l.cjk);
                previous = Some(l);
                let baseline = l.origin.1;
                match frag.as_mut() {
                    Some(f)
                        if f.ocr == st.ocr
                            && gap.is_some_and(|g| {
                                let s = f.size.max(l.size);
                                g < 0.8 * s && g > -2. * s
                            }) =>
                    {
                        let s = f.size.max(l.size);
                        let new_span = f.spans.last().is_none_or(|sp| {
                            sp.style != l.style
                                || sp.link != link
                                || (l.size - sp.size).abs() > 0.25
                                || (angle == 0. && (baseline - sp.baseline).abs() > 0.15 * s)
                        });
                        let ends_space = f
                            .spans
                            .last()
                            .is_some_and(|sp| sp.text.ends_with(char::is_whitespace));
                        if (pending || gap.unwrap_or(0.) > GAP_SPACE * s)
                            && !ends_space
                            && !cjk_pair
                            && let Some(sp) = f.spans.last_mut()
                        {
                            sp.text.push(' ');
                        }
                        if new_span {
                            f.spans.push(Span {
                                text: String::new(),
                                x0: r[0],
                                x1: r[2],
                                baseline,
                                size: l.size,
                                style: l.style,
                                link,
                            });
                        }
                        if let Some(sp) = f.spans.last_mut() {
                            sp.text.push_str(&l.text);
                            sp.x0 = sp.x0.min(r[0]);
                            sp.x1 = sp.x1.max(r[2]);
                        }
                        f.rect = [
                            f.rect[0].min(r[0]),
                            f.rect[1].min(r[1]),
                            f.rect[2].max(r[2]),
                            f.rect[3].max(r[3]),
                        ];
                        if l.size > f.size + 0.25 {
                            f.size = l.size;
                            f.baseline = baseline;
                        }
                    }
                    _ => {
                        if let Some(f) = frag.take() {
                            flush(f, &mut out);
                        }
                        frag = Some(Frag {
                            rect: r,
                            baseline,
                            size: l.size,
                            rtl: rtl_line,
                            ocr: st.ocr,
                            angle,
                            spans: vec![Span {
                                text: l.text.to_string(),
                                x0: r[0],
                                x1: r[2],
                                baseline,
                                size: l.size,
                                style: l.style,
                                link,
                            }],
                        });
                    }
                }
                pending = false;
            }
            if let Some(f) = frag {
                flush(f, &mut out);
            }
        }
        out
    }
    /// The page's text, and each glyph's byte range and box when `boxes`.
    /// Line breaks inside a paragraph go in `joined`, with whether a hyphen
    /// before them broke a word.
    fn finish(
        &self,
        mut boxes: Option<&mut Vec<crate::pdf_selection::Glyph>>,
        mut joined: Option<&mut Vec<(usize, bool)>>,
    ) -> String {
        let mut text = String::new();
        let mut last: Option<(Vec<usize>, usize)> = None;
        for line in self.lines() {
            let ordered = self.order(line.clone());
            if let Some((before, from)) = &last
                && let Some(joined) = joined.as_deref_mut()
                && self.same_paragraph(before, &line, &text[*from..])
            {
                let lower = self.letters[ordered[0]]
                    .text
                    .starts_with(char::is_lowercase);
                let broken = lower
                    && text.ends_with('-')
                    && text[..text.len() - 1].ends_with(char::is_alphabetic);
                joined.push((text.len(), broken));
            }
            let from = text.len() + usize::from(!text.is_empty());
            last = Some((line, from));
            let line = ordered;
            if !text.is_empty() {
                text.push('\n');
            }
            let mut previous: Option<&Letter> = None;
            for i in line {
                let l = &self.letters[i];
                if let Some(p) = previous {
                    let back = l.rtl || p.rtl;
                    let gap = if back { p.u0 - l.u1 } else { l.u0 - p.u1 };
                    let spaced = text.ends_with(char::is_whitespace)
                        || l.text.starts_with(char::is_whitespace)
                        || (p.cjk && l.cjk);
                    if gap > p.size.max(l.size) * GAP_SPACE && !spaced {
                        text.push(' ');
                    }
                }
                let at = text.len();
                text.push_str(&l.text);
                if let Some(glyphs) = boxes.as_deref_mut() {
                    glyphs.push(crate::pdf_selection::Glyph {
                        bytes: at..text.len(),
                        rect: l.rect,
                    });
                }
                previous = Some(l);
            }
        }
        text
    }
}
impl<'a> pdf::Device<'a> for Layout {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        let Some(plain) = self.plain.as_mut() else {
            return;
        };
        plain.begin_run();
        // One style for the run, from its font and paint.
        let style = if self.word {
            let font = run.glyphs().iter().find_map(|g| match &**g {
                pdf::font::Glyph::Outline(o) => o.font_data(),
                pdf::font::Glyph::Type3(_) => None,
            });
            let base = font
                .as_ref()
                .and_then(|f| f.postscript_name.clone())
                .unwrap_or_default();
            let lower = base.to_ascii_lowercase();
            let bold = ["bold", "black", "heavy", "semibold", "demi"]
                .iter()
                .any(|w| lower.contains(w))
                || font
                    .as_ref()
                    .and_then(|f| f.weight)
                    .is_some_and(|w| w >= 600)
                || matches!(mode, DrawMode::FillAndStroke(..));
            let italic = ["italic", "oblique", "kursiv"]
                .iter()
                .any(|w| lower.contains(w))
                || font.as_ref().is_some_and(|f| f.is_italic);
            let color = match &props.paint {
                pdf::Paint::Color(c) => Some(c.to_rgba().to_rgba8())
                    .filter(|c| c[..3] != [0, 0, 0])
                    .map(hex),
                pdf::Paint::Pattern(_) => None,
            };
            let style = Style {
                font: clean_font_name(&base),
                bold,
                italic,
                color,
                ocr: matches!(mode, DrawMode::Invisible),
            };
            match self.styles.iter().position(|s| *s == style) {
                Some(i) => i,
                None => {
                    self.styles.push(style);
                    self.styles.len() - 1
                }
            }
        } else {
            0
        };
        // A run's glyphs share a direction, so its angle is worked out once.
        let mut turn = (f64::NAN, f64::NAN, 0., 1., 0.);
        for glyph in run.glyphs() {
            let [a, b, c, d, x, y] = (props.transform * glyph.transform()).as_coeffs();
            // The interpreter normalizes font outlines to 1000 units per em.
            let size = (1000. * c.hypot(d)).clamp(1., 1000.);
            let Some(unicode) = glyph.as_unicode() else {
                continue;
            };
            if ![x, y, size, a, b].iter().all(|n| n.is_finite()) {
                continue;
            }
            if (turn.0, turn.1) != (a, b) {
                let angle = -b.atan2(a);
                turn = (a, b, angle.to_degrees(), angle.cos(), angle.sin());
            }
            let (angle, cos, sin) = (turn.2, turn.3, turn.4);
            let mut one = [0; 4];
            let s: &str = match &unicode {
                BfString::Char(ch) => ch.encode_utf8(&mut one),
                BfString::String(s) => s,
            };
            if s.is_empty() || s.chars().all(|c| c.is_control()) {
                continue;
            }
            let advance = (match &**glyph {
                pdf::font::Glyph::Outline(g) => g.advance_width(),
                pdf::font::Glyph::Type3(g) => g.advance_width(),
            })
            .unwrap_or(500.) as f64;
            let g = crate::pdf_selection::Glyph::new(0..0, [a, b, c, d, x, y], advance);
            let u0 = x * cos - y * sin;
            let width = if (0.01..=2.).contains(&advance) {
                advance * 1000.
            } else if (2.0..=4000.).contains(&advance) {
                advance
            } else {
                500.
            };
            plain.push(Letter {
                text: Text::new(s),
                rtl: s.chars().any(rtl),
                cjk: s.chars().all(cjk),
                space: s.chars().all(char::is_whitespace),
                mark: s
                    .chars()
                    .all(|c| c.is_whitespace() || c.is_ascii_punctuation()),
                rect: g.rect,
                u0,
                u1: u0 + width * a.hypot(b),
                v: x * sin + y * cos,
                size,
                angle,
                style,
                origin: (x, y),
            });
        }
    }
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        if !self.word {
            return;
        }
        use hayro::kurbo::{PathEl, Shape};
        let r = props.transform.transform_rect_bbox(path.bounding_box());
        if !r.is_finite() {
            return;
        }
        let color = match &props.paint {
            pdf::Paint::Color(c) => Some(c.to_rgba().to_rgba8()),
            pdf::Paint::Pattern(_) => None,
        };
        let white = color.is_some_and(|c| c[..3].iter().all(|v| *v >= 250));
        let seen = color.is_none_or(|c| c[3] >= 8);
        let named = color.filter(|c| c[..3] != [0, 0, 0] && !white).map(hex);
        // A thin line: an underline or a table border.
        if r.width().min(r.height()) <= 2.5 && r.width().max(r.height()) > 4. {
            if seen && !white {
                let mut rule = json!({"x": r.x0, "y": r.y0, "w": r.width().max(0.5), "h": r.height().max(0.5)});
                if let Some(c) = named {
                    rule["color"] = c.into();
                }
                self.rules.push(rule);
            }
            return;
        }
        // An upright rectangle: table shading, a banner or a box around text.
        let elements = path.elements();
        let lines = elements
            .iter()
            .filter(|e| matches!(e, PathEl::LineTo(_)))
            .count();
        let moves = elements
            .iter()
            .filter(|e| matches!(e, PathEl::MoveTo(_)))
            .count();
        let curved = elements
            .iter()
            .any(|e| matches!(e, PathEl::CurveTo(..) | PathEl::QuadTo(..)));
        let [a, b, c, d, _, _] = props.transform.as_coeffs();
        let upright = (b.abs() < 1e-6 && c.abs() < 1e-6) || (a.abs() < 1e-6 && d.abs() < 1e-6);
        if curved || !upright || moves > 1 || !(3..=4).contains(&lines) {
            if seen && !matches!(mode, DrawMode::Invisible) && r.area() > 4. {
                self.drawings.push(r);
            }
            return;
        }
        if !seen || white {
            return;
        }
        if r.width() <= 2.5 || r.height() <= 2.5 {
            return;
        }
        let scale = a.hypot(b).max(c.hypot(d));
        let mut shape = json!({"x": r.x0, "y": r.y0, "w": r.width(), "h": r.height()});
        let paint = named.unwrap_or_else(|| "000000".into());
        match mode {
            DrawMode::Fill(_) => shape["fill"] = paint.into(),
            DrawMode::Stroke(s) => {
                shape["stroke"] = paint.into();
                shape["strokeWidth"] = (f64::from(s.line_width) * scale).clamp(0.25, 24.).into();
            }
            DrawMode::FillAndStroke(_, s) => {
                shape["fill"] = paint.clone().into();
                shape["stroke"] = paint.into();
                shape["strokeWidth"] = (f64::from(s.line_width) * scale).clamp(0.25, 24.).into();
            }
            DrawMode::Invisible => return,
        }
        self.boxes.push(shape);
    }
    fn draw_image(&mut self, image: pdf::Image<'a, '_>, props: pdf::ImageDrawProps<'a>) {
        if !self.word {
            return;
        }
        let rect = props.transform.transform_rect_bbox(Rect::new(
            0.,
            0.,
            image.width().into(),
            image.height().into(),
        ));
        if rect.is_finite() && rect.width() >= 1. && rect.height() >= 1. {
            self.images.push(rect)
        }
    }
    fn push_clip_path(&mut self, _: &pdf::ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<pdf::SoftMask<'a>>,
        _: pdf::BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

// Copy only what is visible on the page. Decoding the original stream
// would lose masks and rotation and could expose cropped-out image data.
fn pictures(
    doc: &hayro::hayro_syntax::Pdf,
    index: usize,
    rects: Vec<(Rect, bool)>,
    media: &mut Vec<u8>,
) -> Result<Vec<Value>> {
    if rects.is_empty() {
        return Ok(Vec::new());
    }
    let page = &doc.pages()[index];
    let (width, height) = page.render_dimensions();
    let scale = (3072. / width.max(height)).min(1.75);
    let pixels = hayro::render(
        page,
        &hayro::RenderCache::new(),
        &Default::default(),
        &Default::default(),
        &hayro::PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: hayro::vello_cpu::color::palette::css::WHITE,
        },
    );
    let (w, h) = (u32::from(pixels.width()), u32::from(pixels.height()));
    let raster = pixels.data_as_u8_slice();
    let mut pictures = Vec::new();
    let bounds = Rect::new(0., 0., width.into(), height.into());
    let mut seen = std::collections::HashSet::new();
    for (rect, figure) in rects {
        let r = rect.intersect(bounds);
        let at = |n: f64, max: u32| ((n * f64::from(scale)).round() as u32).min(max);
        let (x, y, right, bottom) = (at(r.x0, w), at(r.y0, h), at(r.x1, w), at(r.y1, h));
        if x >= right || y >= bottom || !seen.insert((x, y, right, bottom)) {
            continue;
        }
        let mut crop = Vec::with_capacity(((right - x) * (bottom - y) * 4) as usize);
        for row in y..bottom {
            crop.extend_from_slice(
                &raster[((row * w + x) * 4) as usize..((row * w + right) * 4) as usize],
            );
        }
        let offset = media.len();
        use image::ImageEncoder;
        image::codecs::png::PngEncoder::new(&mut *media).write_image(
            &crop,
            right - x,
            bottom - y,
            image::ExtendedColorType::Rgba8,
        )?;
        pictures.push(json!({"x":r.x0,"y":r.y0,"w":r.width(),"h":r.height(),
            "contentType":"image/png","offset":offset,"length":media.len()-offset,"figure":figure}));
    }
    Ok(pictures)
}

/// A page's text in reading order, with each glyph's box in display points.
pub fn page_text(doc: &hayro::hayro_syntax::Pdf, index: usize) -> crate::pdf_selection::PageText {
    let page = &doc.pages()[index];
    let (w, h) = page.render_dimensions();
    let cache = pdf::InterpreterCache::default();
    let mut ctx = pdf::Context::new(
        page.initial_transform(true).to_kurbo(),
        Rect::new(0., 0., w.into(), h.into()),
        &cache,
        page.xref(),
        Default::default(),
    );
    let mut layout = Layout {
        plain: Some(Default::default()),
        ..Default::default()
    };
    pdf::interpret_page(page, &mut ctx, &mut layout);
    let mut selection = crate::pdf_selection::PageText::default();
    selection.text = layout
        .plain
        .unwrap_or_default()
        .finish(Some(&mut selection.glyphs), Some(&mut selection.joined));
    selection
}

thread_local! { pub static PROF: std::cell::Cell<f64> = const { std::cell::Cell::new(0.) }; }
fn visit_pages(
    doc: &hayro::hayro_syntax::Pdf,
    plain: bool,
    mut visit: impl FnMut(usize, f32, f32, Layout) -> Result<()>,
) -> Result<()> {
    let cache = pdf::InterpreterCache::default();
    for (index, page) in doc.pages().iter().enumerate() {
        let (w, h) = page.render_dimensions();
        ensure!(
            w.is_finite() && w > 0. && h.is_finite() && h > 0.,
            "Invalid PDF page dimensions"
        );
        let mut ctx = pdf::Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0., 0., w.into(), h.into()),
            &cache,
            page.xref(),
            Default::default(),
        );
        let mut layout = Layout {
            plain: Some(Plain::default()),
            word: !plain,
            ..Default::default()
        };
        let t0 = std::time::Instant::now();
        pdf::interpret_page(page, &mut ctx, &mut layout);
        PROF.with(|p| p.set(p.get() + t0.elapsed().as_secs_f64()));
        visit(index, w, h, layout)?;
    }
    Ok(())
}

// Use the already-open document, including page moves and duplicates. Loading
// another parser here used to serialize every page, then decode every font again.
pub fn pdf_text(doc: &hayro::hayro_syntax::Pdf) -> Result<String> {
    let mut out = String::new();
    visit_pages(doc, true, |i, _, _, layout| {
        if i > 0 {
            out.push_str("\n\n")
        }
        if let Some(plain) = layout.plain {
            // Paragraphs read as Copy gives them.
            let mut page = crate::pdf_selection::PageText::default();
            page.text = plain.finish(None, Some(&mut page.joined));
            out.push_str(&page.copy(0..page.text.len()))
        }
        Ok(())
    })?;
    Ok(out)
}

fn word_from_pdf(bytes: Vec<u8>, name: &str) -> Result<(Vec<u8>, bool)> {
    let doc = hayro::hayro_syntax::Pdf::new(bytes)
        .map_err(|e| anyhow::anyhow!("Cannot read PDF: {e:?}"))?;
    word_from_document(&doc, name, &Default::default())
}
/// A Word copy of an open PDF, and whether it had only pictures. Scanned
/// pages bring the text read on them, read now if it hasn't been, as main.
pub fn word_from_document(
    doc: &hayro::hayro_syntax::Pdf,
    name: &str,
    ocr: &crate::pdf_ocr::Snapshot,
) -> Result<(Vec<u8>, bool)> {
    let mut pages = Vec::new();
    let mut media = Vec::new();
    let mut text = false;
    let mut recognizes = true;
    visit_pages(doc, false, |index, w, h, layout| {
        let links = crate::pdf_links::read(doc, index)
            .into_iter()
            .filter_map(|l| match l.target {
                crate::pdf_links::Target::Web(url) => {
                    let [x0, y0, x1, y1] = l.rect.map(f64::from);
                    let (w, h) = (f64::from(w), f64::from(h));
                    Some(([x0 * w, y0 * h, x1 * w, y1 * h], url))
                }
                crate::pdf_links::Target::Page(..) => None,
            })
            .collect::<Vec<_>>();
        let plain = layout.plain.unwrap_or_default();
        let mut fragments = plain.fragments(&layout.styles, &links);
        // Charts and diagrams go in as pictures, labels and all.
        let page = Rect::new(0., 0., w.into(), h.into());
        let drawn = figures(&layout.drawings, page, &fragments);
        fragments.retain(|f| {
            let n = |k: &str| f[k].as_f64().unwrap_or(0.);
            let centre = hayro::kurbo::Point::new(n("x") + n("w") / 2., n("y") + n("h") / 2.);
            !drawn.iter().any(|d| d.contains(centre))
        });
        let rects = layout
            .images
            .into_iter()
            .map(|r| (r, false))
            .chain(drawn.into_iter().map(|r| (r, true)))
            .collect();
        let pictures = pictures(doc, index, rects, &mut media)?;
        if crate::pdf_ocr::scanned(doc, index) {
            let known = crate::pdf_ocr::key(doc, index).and_then(|k| ocr.get(&k).cloned());
            let words = match known {
                Some(words) => Some(words.to_vec()),
                None if recognizes => match crate::pdf_ocr::read_page(doc, index) {
                    Ok(words) => Some(words),
                    Err(e) => {
                        // Without recognition on this system, stop trying.
                        recognizes = e.downcast_ref::<crate::pdf_ocr::Unavailable>().is_none();
                        None
                    }
                },
                None => None,
            };
            fragments.extend(crate::pdf_ocr::fragments(&words.unwrap_or_default()));
        }
        text |= !fragments.is_empty();
        pages.push(
            json!({"width":w,"height":h,"fragments":fragments,"rules":layout.rules,
            "boxes":layout.boxes,"pictures":pictures}),
        );
        Ok(())
    })?;
    ensure!(text || !media.is_empty(), "No readable PDF text or images.");
    let input = json!({"title":name, "pages":pages});
    let out = office_convert_wasm::pdf_document_to_docx(&input.to_string(), &media)
        .map_err(anyhow::Error::msg)?;
    Ok((out, !text))
}

impl Workspace {
    fn convert_copy(
        &mut self,
        name: &str,
        data: Vec<u8>,
        target: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let (bytes, image_only) = if super::file::extension(name) == "pdf" && target == "docx" {
            word_from_pdf(data, name)?
        } else {
            (
                office_convert_wasm::convert_inner(&data, name, target)?,
                false,
            )
        };
        let copy = Path::new(name).with_extension(target);
        let mut file = File::from_bytes(None, &copy.to_string_lossy(), Some(bytes.into()), w, cx)?;
        file.require_save_as();
        self.show(file, w, cx);
        if image_only {
            self.status = "This PDF contains only pictures and no text could be read".into()
        }
        Ok(())
    }
    pub fn convert_active(
        &mut self,
        target: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let file = self
            .tabs
            .get_mut(self.active)
            .ok_or_else(|| anyhow::anyhow!("Open a file to convert"))?;
        let name = file.name().to_owned();
        let data = file.bytes(cx)?;
        self.convert_copy(&name, data, target, w, cx)
    }
    pub fn open_requests(
        &mut self,
        requests: Vec<OpenRequest>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for request in requests {
            let path = Path::new(&request.path);
            if request.as_format.as_deref() == Some("docx")
                && writan_services::cli::opens_as(path, "docx")
            {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                if let Err(e) = std::fs::read(path)
                    .map_err(anyhow::Error::from)
                    .and_then(|data| self.convert_copy(&name, data, "docx", w, cx))
                {
                    self.status = format!("Cannot convert {name} · {e}");
                }
            } else {
                self.open(vec![path.to_owned()], w, cx)
            }
        }
        cx.notify();
    }
}

impl File {
    pub fn markdown(&mut self, cx: &gpui::App) -> Result<String> {
        if let File::Other(n) = self
            && let super::Model::Picture(p) = &n.model
        {
            return p.text();
        }
        let data = self.bytes(cx)?;
        Ok(office_convert_wasm::to_markdown_inner(&data, self.name())?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pdf_picture_remains_visible_in_word() -> Result<()> {
        let mut source = crate::Tab::blank();
        source.doc.insert_image(
            include_bytes!("../../services/icons/32x32.png")
                .as_slice()
                .to_vec(),
            "image/png",
            48.,
            48.,
        );
        let bytes = source.pdf(&mut office_engine::measure::FixedMeasurer::default())?;
        let (out, _) = word_from_pdf(bytes, "Office.pdf")?;
        let word = office_word::view::WordView::open_arc(out.into())?;
        assert!(!word.doc.media.is_empty());
        Ok(())
    }
    #[test]
    fn font_names_read_as_main_reads_them() {
        assert_eq!(
            clean_font_name("ABCDEF+TimesNewRomanPS-BoldMT").as_deref(),
            Some("Times New Roman")
        );
        assert_eq!(
            clean_font_name("Helvetica-Oblique").as_deref(),
            Some("Arial")
        );
        assert_eq!(
            clean_font_name("QWERTY+Carlito-Bold").as_deref(),
            Some("Calibri")
        );
        assert_eq!(
            clean_font_name("SourceSansPro-Semibold").as_deref(),
            Some("Source Sans Pro")
        );
        assert_eq!(clean_font_name("Foxit Sans"), None);
        assert_eq!(hex([255, 0, 16, 255]), "FF0010");
    }
    #[test]
    fn pdf_text_becomes_editable_word_content() -> Result<()> {
        let mut source = crate::Tab::blank();
        source.doc.insert_text("Convert this paragraph");
        source.doc.page_break();
        source.doc.insert_text("Second page");
        let bytes = source.pdf(&mut office_engine::measure::FixedMeasurer::default())?;
        let (out, _) = word_from_pdf(bytes, "Example.pdf")?;
        let mut word = office_word::view::WordView::open_arc(out.into())?;
        let text = office_core::model::blocks_text(word.body());
        assert!(
            text.contains("Convert this paragraph") && text.contains("Second page"),
            "{text}"
        );
        word.insert_text("Edited ");
        assert!(office_core::model::blocks_text(word.body()).contains("Edited "));
        Ok(())
    }
}
#[cfg(test)]
mod dump {
    #[test]
    #[ignore]
    fn dump_text() {
        let path = std::env::var("DUMP_PDF").unwrap();
        let page: usize = std::env::var("DUMP_PAGE")
            .unwrap_or("0".into())
            .parse()
            .unwrap();
        let pdf = hayro::hayro_syntax::Pdf::new(std::fs::read(path).unwrap()).unwrap();
        let t = super::page_text(&pdf, page);
        println!("=====\n{}\n=====", t.text);
    }
}
#[cfg(test)]
mod dump_word {
    #[test]
    #[ignore]
    fn dump_word() {
        let path = std::env::var("DUMP_PDF").unwrap();
        let pdf = hayro::hayro_syntax::Pdf::new(std::fs::read(&path).unwrap()).unwrap();
        let (docx, only) = super::word_from_document(&pdf, "x", &Default::default()).unwrap();
        std::fs::write(format!("{path}.docx"), &docx).unwrap();
        let word = office_word::view::WordView::open_arc(docx.into()).unwrap();
        println!(
            "=====only pictures {only}\n{}\n=====",
            office_core::model::blocks_text(word.body())
        );
    }
}
#[cfg(test)]
mod sweep {
    #[test]
    #[ignore]
    fn sweep_corpus() {
        let dir = std::env::var("SWEEP").unwrap();
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let path = e.path();
            if path.extension().is_none_or(|x| x != "pdf") {
                continue;
            }
            let data: std::sync::Arc<[u8]> = std::fs::read(&path).unwrap().into();
            let t = std::time::Instant::now();
            let p = crate::picture::Picture::<crate::file::PictureImage>::tab("pdf", data);
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            let mut p = match p {
                Ok(p) => p,
                Err(e) => {
                    println!("{name}: open error: {e}");
                    continue;
                }
            };
            let open = t.elapsed().as_millis();
            let text = p.page_text(0).map_or(0, |t| t.text.len());
            let t = std::time::Instant::now();
            let rotate = p.command("Rotate right").map_err(|e| e.to_string());
            let edit = t.elapsed().as_millis();
            let after = p.page_size(0).is_some() && p.page_text(0).is_some();
            println!(
                "{name}: pages {} open {open} ms text {text} rotate {rotate:?} in {edit} ms, viewable after {after}",
                p.count
            );
        }
    }
}
#[cfg(test)]
mod why {
    #[test]
    #[ignore]
    fn why_open() {
        let data = std::fs::read(std::env::var("DUMP_PDF").unwrap()).unwrap();
        println!(
            "hayro: {:?}",
            hayro::hayro_syntax::Pdf::new(data.clone()).err()
        );
        println!("lopdf: {:?}", lopdf::Document::load_mem(&data).err());
    }
}
#[cfg(test)]
mod time_text {
    #[test]
    #[ignore]
    fn time_pdf_text() {
        let pdf = hayro::hayro_syntax::Pdf::new(
            std::fs::read(std::env::var("DUMP_PDF").unwrap()).unwrap(),
        )
        .unwrap();
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let n = super::pdf_text(&pdf).unwrap().len();
            println!(
                "pdf_text {n} bytes in {:?}, interpreting {:.0} ms",
                t.elapsed(),
                super::PROF.with(|p| p.replace(0.)) * 1000.
            );
        }
    }
}
