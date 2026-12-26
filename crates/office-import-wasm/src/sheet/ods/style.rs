//! How cells look in an OpenDocument sheet: styles that inherit, and number formats spelled out as
//! elements, made Excel's fonts, fills, borders and format codes.

use std::collections::HashMap;
use std::fmt::Write;

use super::super::book::*;
use super::super::write;
use crate::odf::{color, points, Element, Styles};

/// What cells look like, each looked up once.
pub struct Looks<'a> {
    pub styles: &'a Styles<'a>,
    /// Fonts' families by the names styles use for them.
    faces: HashMap<&'a str, String>,
    cells: HashMap<&'a str, u32>,
    bases: HashMap<&'a str, u32>,
    formats: HashMap<&'a str, String>,
    changes: HashMap<String, Option<u32>>,
    /// Named styles by what people see, where that's something else.
    shown: HashMap<&'a str, &'a str>,
}

const TEXT: &str = "style:text-properties";
const CELL: &str = "style:table-cell-properties";
const PARAGRAPH: &str = "style:paragraph-properties";
const FAMILY: &str = "table-cell";

impl<'a> Looks<'a> {
    pub fn new(styles: &'a Styles<'a>, parts: &[&'a Element]) -> Looks<'a> {
        let mut faces = HashMap::new();
        for face in parts.iter().filter_map(|p| p.child("office:font-face-decls")).flat_map(|d| d.all("style:font-face")) {
            if let (Some(name), Some(family)) = (face.attr("style:name"), face.attr("svg:font-family")) {
                faces.insert(name, one_family(family));
            }
        }
        Looks {
            styles,
            faces,
            cells: HashMap::new(),
            bases: HashMap::new(),
            formats: HashMap::new(),
            changes: HashMap::new(),
            shown: HashMap::new(),
        }
    }

    /// The styles people name, before any cell uses them.
    pub fn named(&mut self, list: Option<&'a Element>, book: &mut Book) {
        book.styles.cells.add(Xf::default());
        let normal = self.xf("Default", book);
        book.styles.cells = Set::default();
        book.styles.cells.add(Xf { own: 0, ..normal });
        book.styles.bases.push(Xf { own: 0x3F, ..normal });
        self.bases.insert("Default", 0);
        self.cells.insert("Default", 0);
        book.styles.named.push(CellStyle { name: "Normal".into(), base: 0, builtin: Some(0), level: 0, hidden: false });
        let styles = list.into_iter().flat_map(|l| l.all("style:style")).filter(|s| s.attr("style:family") == Some(FAMILY));
        for s in styles.take(4000) {
            let Some(name) = s.attr("style:name").filter(|n| *n != "Default") else { continue };
            let xf = self.xf(name, book);
            let base = book.styles.bases.len() as u32;
            book.styles.bases.push(Xf { own: 0x3F, base: 0, ..xf });
            self.bases.insert(name, base);
            let shown = s.attr("style:display-name").unwrap_or(name);
            self.shown.insert(shown, name);
            book.styles.named.push(CellStyle { name: shown.to_string(), base, builtin: None, level: 0, hidden: false });
        }
    }

    /// A cell style's place in the new file.
    pub fn cell(&mut self, name: &'a str, book: &mut Book) -> u32 {
        if let Some(at) = self.cells.get(name) {
            return *at;
        }
        let xf = self.xf(name, book);
        let base = self.styles.chain(FAMILY, name).iter().find_map(|s| self.bases.get(s.attr("style:name")?)).copied().unwrap_or(0);
        let at = book.styles.cells.add(Xf { base, ..xf });
        self.cells.insert(name, at);
        at
    }

    fn get(&self, name: &str, group: &str, property: &str) -> Option<&'a str> {
        self.styles.property(FAMILY, name, group, property)
    }

    fn xf(&mut self, name: &'a str, book: &mut Book) -> Xf {
        let font = self.font(&|p| self.get(name, TEXT, p));
        let cell = |p: &str| self.get(name, CELL, p);
        let mut align = Align::default();
        // Unless it says where, a cell's text goes by what it is.
        if cell("style:text-align-source") != Some("value-type") {
            align.horizontal = match self.get(name, PARAGRAPH, "fo:text-align") {
                Some("start" | "left") => 1,
                Some("center") => 2,
                Some("end" | "right") => 3,
                Some("justify") => 5,
                _ => 0,
            };
        }
        if cell("style:repeat-content") == Some("true") {
            align.horizontal = 4;
        }
        if align.horizontal == 1 || align.horizontal == 3 {
            // One step of Excel's is three spaces, about nine points.
            let indent = self.get(name, PARAGRAPH, "fo:margin-left").and_then(points).unwrap_or(0.0);
            align.indent = (indent / 9.0).round().clamp(0.0, 250.0) as u8;
        }
        align.vertical = match cell("style:vertical-align") {
            Some("top") => 0,
            Some("middle") => 1,
            Some("justify") => 3,
            _ => 2,
        };
        align.wrap = cell("fo:wrap-option") == Some("wrap");
        align.shrink = cell("style:shrink-to-fit") == Some("true");
        if cell("style:direction") == Some("ttb") {
            align.rotation = 255;
        } else if let Some(turn) = cell("style:rotation-angle").and_then(angle) {
            align.rotation = match turn.round() as i64 {
                n @ 0..=90 => n as u8,
                n @ 270..=359 => (90 + 360 - n) as u8,
                _ => 0,
            };
        }
        align.reading = match self.get(name, PARAGRAPH, "style:writing-mode") {
            Some("rl-tb") => 2,
            Some("lr-tb") => 1,
            _ => 0,
        };
        let edge = |side: &str| cell(side).or_else(|| cell("fo:border")).map(edge).unwrap_or_default();
        let (down, up) = (cell("style:diagonal-tl-br").map(self::edge), cell("style:diagonal-bl-tr").map(self::edge));
        let lined = |e: &Option<Edge>| e.is_some_and(|e| e.0 > 0);
        let border = Border {
            left: edge("fo:border-left"),
            right: edge("fo:border-right"),
            top: edge("fo:border-top"),
            bottom: edge("fo:border-bottom"),
            diagonal: down.filter(|e| e.0 > 0).or(up).unwrap_or_default(),
            up: lined(&up),
            down: lined(&down),
        };
        let fill = match cell("fo:background-color").and_then(color) {
            Some(c) => Fill::solid(Color::Rgb(c)),
            None => Fill::Pattern(0, None, None),
        };
        let lock = cell("style:cell-protect").unwrap_or("protected");
        let code = self.styles.chain(FAMILY, name).into_iter().find_map(|s| s.attr("style:data-style-name"));
        let format = match code {
            Some(style) => {
                let code = self.format(style).to_string();
                book.styles.format(&code)
            }
            None => 0,
        };
        Xf {
            format,
            font: book.styles.fonts.add(font),
            fill: book.styles.fills.add(fill),
            border: book.styles.borders.add(border),
            base: 0,
            align,
            locked: lock.contains("protected"),
            hidden: lock.contains("hidden"),
            quote: false,
            own: 0x3F,
        }
    }

    /// A font from its properties, found by name.
    fn font(&self, get: &dyn Fn(&str) -> Option<&'a str>) -> Font {
        let name = get("fo:font-family").map(one_family).or_else(|| {
            let name = get("style:font-name")?;
            Some(self.faces.get(name).cloned().unwrap_or_else(|| name.to_string()))
        });
        let size = get("fo:font-size").and_then(points).unwrap_or(10.0);
        let line = |style: &str, kind: &str| match (get(style), get(kind)) {
            (None | Some("none"), _) => 0,
            (_, Some("double")) => 2,
            _ => 1,
        };
        let place = get("style:text-position").unwrap_or("");
        Font {
            name: name.filter(|n| !n.is_empty()).unwrap_or_else(|| "Arial".into()),
            size: (size * 20.0).round().clamp(20.0, 8180.0) as u32,
            bold: get("fo:font-weight").is_some_and(is_bold),
            italic: get("fo:font-style").is_some_and(|s| s != "normal"),
            strike: line("style:text-line-through-style", "") > 0,
            outline: get("style:text-outline") == Some("true"),
            shadow: get("fo:text-shadow").is_some_and(|s| s != "none"),
            underline: line("style:text-underline-style", "style:text-underline-type"),
            raised: if place.starts_with("super") || place.starts_with(|c: char| c.is_ascii_digit() && c != '0') {
                1
            } else if place.starts_with("sub") || place.starts_with('-') {
                2
            } else {
                0
            },
            color: get("fo:color").and_then(color).filter(|_| get("style:use-window-font-color") != Some("true")).map(Color::Rgb),
            ..Font::default()
        }
    }

    /// The font of part of a cell's text: its own properties, then the cell's.
    pub fn piece(&self, style: &str, cell: &str, book: &mut Book) -> u32 {
        let own = self.styles.chain("text", style);
        let font = self.font(&|p| own.iter().find_map(|s| s.child(TEXT)?.attr(p)).or_else(|| self.get(cell, TEXT, p)));
        book.styles.fonts.add(font)
    }

    /// A style's own name, for one that's named as people see it.
    pub fn by_shown_name(&self, name: &'a str) -> &'a str {
        if self.styles.style(FAMILY, name).is_some() {
            return name;
        }
        self.shown.get(name).copied().unwrap_or(name)
    }

    /// What a conditional format's style changes, as a new file writes it.
    pub fn change(&mut self, name: &'a str, book: &mut Book) -> Option<u32> {
        let chain = self.styles.chain(FAMILY, name);
        if let Some(done) = self.changes.get(name) {
            return *done;
        }
        // The look every cell has isn't a change.
        let own = || chain.iter().filter(|s| s.attr("style:name") != Some("Default"));
        let get = |group: &str, p: &str| own().find_map(|s| s.child(group)?.attr(p));
        let text = |p: &str| get(TEXT, p);
        let mut font = String::new();
        if let Some(w) = text("fo:font-weight") {
            font.push_str(if is_bold(w) { "<b/>" } else { "<b val=\"0\"/>" });
        }
        if let Some(s) = text("fo:font-style") {
            font.push_str(if s == "normal" { "<i val=\"0\"/>" } else { "<i/>" });
        }
        if let Some(s) = text("style:text-line-through-style") {
            font.push_str(if s == "none" { "<strike val=\"0\"/>" } else { "<strike/>" });
        }
        if let Some(s) = text("style:text-underline-style") {
            let double = text("style:text-underline-type") == Some("double");
            font.push_str(match s {
                "none" => "<u val=\"none\"/>",
                _ if double => "<u val=\"double\"/>",
                _ => "<u/>",
            });
        }
        if let Some(c) = text("fo:color").and_then(color) {
            write::color(&mut font, "color", Color::Rgb(c));
        }
        let mut out = if font.is_empty() { font } else { format!("<font>{font}</font>") };
        if let Some(style) = own().find_map(|s| s.attr("style:data-style-name")) {
            let code = self.format(style).to_string();
            if code != "General" {
                let id = book.styles.format(&code);
                let _ = write!(out, "<numFmt numFmtId=\"{id}\" formatCode=\"{}\"/>", office_legacy::xml::escape(&code));
            }
        }
        if let Some(back) = get(CELL, "fo:background-color") {
            match color(back) {
                Some(c) => write::fill(&mut out, &Fill::Pattern(1, None, Some(Color::Rgb(c)))),
                None => write::fill(&mut out, &Fill::Pattern(0, None, None)),
            }
        }
        let side = |side: &str| get(CELL, side).or_else(|| get(CELL, "fo:border")).map(edge);
        let sides = [("left", "fo:border-left"), ("right", "fo:border-right"), ("top", "fo:border-top"), ("bottom", "fo:border-bottom")];
        if sides.iter().any(|s| side(s.1).is_some()) {
            out.push_str("<border>");
            for (tag, name) in sides {
                if let Some(e) = side(name) {
                    // There are only thin ones here.
                    write::edge(&mut out, tag, Edge(if matches!(e.0, 2 | 5 | 6) { 1 } else { e.0 }, e.1));
                }
            }
            out.push_str("</border>");
        }
        let made = (!out.is_empty()).then(|| book.styles.changes.add(out));
        self.changes.insert(name.to_string(), made);
        made
    }

    /// A number style as a format code.
    fn format(&mut self, name: &'a str) -> &str {
        if !self.formats.contains_key(name) {
            let code = self.find(name).map(|s| self.code(s)).filter(|c| write::fits(c, 255) && !c.is_empty());
            self.formats.insert(name, code.unwrap_or_else(|| "General".into()));
        }
        &self.formats[name]
    }

    fn find(&self, name: &str) -> Option<&'a Element> {
        const KINDS: [&str; 7] = [
            "number:number-style",
            "number:date-style",
            "number:time-style",
            "number:currency-style",
            "number:percentage-style",
            "number:text-style",
            "number:boolean-style",
        ];
        KINDS.iter().find_map(|k| self.styles.named(k, name))
    }

    /// The code of a style whose others, for some values, are named in it.
    fn code(&self, style: &'a Element) -> String {
        let main = section(style);
        let maps: Vec<(&str, String)> = style
            .all("style:map")
            .filter_map(|m| {
                let condition = m.attr("style:condition")?.trim().strip_prefix("value()")?;
                Some((condition, section(self.find(m.attr("style:apply-style-name")?)?)))
            })
            .take(3)
            .collect();
        let conditions: Vec<String> = maps.iter().map(|m| m.0.replace(' ', "").replace("!=", "<>")).collect();
        let conditions: Vec<&str> = conditions.iter().map(String::as_str).collect();
        let codes: Vec<&str> = maps.iter().map(|m| m.1.as_str()).collect();
        let is_text = style.name == "number:text-style";
        match (&conditions[..], &codes[..]) {
            ([], _) => main,
            // Excel's usual order: more than nothing, less, nothing, and text.
            ([">=0"], [a]) if !is_text => format!("{a};{main}"),
            ([">0"], [a]) if !is_text => format!("{a};{main}"),
            ([">0", "<0"], [a, b]) if !is_text => format!("{a};{b};{main}"),
            ([">=0"], [a]) => format!("{a};;;{main}"),
            ([">0", "<0"], [a, b]) => format!("{a};{b};;{main}"),
            ([">0", "<0", "=0"], [a, b, c]) if is_text => format!("{a};{b};{c};{main}"),
            ([x], [a]) if ok(x) => format!("[{x}]{a};{main}"),
            ([x, y], [a, b]) if ok(x) && ok(y) => format!("[{x}]{a};[{y}]{b};{main}"),
            _ => main,
        }
    }
}

/// Whether a condition is one Excel's formats can have.
fn ok(condition: &str) -> bool {
    let number = condition.trim_start_matches(['<', '>', '=']);
    number.len() < condition.len() && number.parse::<f64>().is_ok()
}

fn is_bold(weight: &str) -> bool {
    weight == "bold" || weight.parse::<u32>().is_ok_and(|w| w >= 600)
}

/// `'Liberation Sans', Arial` as its first.
fn one_family(family: &str) -> String {
    family.split(',').next().unwrap_or("").trim().trim_matches(['\'', '"']).to_string()
}

/// An angle in degrees, whatever it's in.
fn angle(text: &str) -> Option<f64> {
    let split = text.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(text.len());
    let n: f64 = text[..split].trim().parse().ok()?;
    let degrees = match &text[split..] {
        "rad" => n.to_degrees(),
        "grad" => n * 0.9,
        _ => n,
    };
    Some(degrees.rem_euclid(360.0)).filter(|d| d.is_finite())
}

/// `0.06pt solid #000000` as one of Excel's lines.
fn edge(text: &str) -> Edge {
    let (mut width, mut style, mut paint) = (0.75, "", None);
    for word in text.split_whitespace() {
        if let Some(c) = color(word) {
            paint = Some(Color::Rgb(c));
        } else if let Some(w) = points(word) {
            width = w;
        } else {
            style = word;
        }
    }
    let kind = match style {
        "" | "none" | "hidden" => return Edge::default(),
        "double" | "double-thin" => 6,
        "dotted" if width < 1.5 => 4,
        "dashed" => {
            if width < 1.5 {
                3
            } else {
                8
            }
        }
        "dash-dot" => {
            if width < 1.5 {
                9
            } else {
                10
            }
        }
        "dash-dot-dot" => {
            if width < 1.5 {
                11
            } else {
                12
            }
        }
        "fine-dashed" => 7,
        _ if width < 0.2 => 7,
        _ if width < 1.5 => 1,
        _ if width < 2.4 => 2,
        _ => 5,
    };
    Edge(kind, paint)
}

/// Text in a format code, in quotes where it would mean something else. `marks` need none here.
fn literal(out: &mut String, text: &str, marks: &[char]) {
    let mut quoted = false;
    for c in text.chars().filter(|c| *c >= ' ') {
        let plain = matches!(c, ' ' | '-' | '(' | ')' | ':') || marks.contains(&c);
        if plain == quoted && c != ' ' {
            out.push('"');
            quoted = !quoted;
        }
        match c {
            '"' => out.push_str("\"\\\"\""),
            _ => out.push(c),
        }
    }
    if quoted {
        out.push('"');
    }
}

/// Windows' number for a language and country, for the names of days and months.
fn language(e: &Element) -> Option<&'static str> {
    Some(match (e.attr("number:language")?, e.attr("number:country").unwrap_or("")) {
        ("en", "GB") => "809",
        ("en", "US") => "409",
        ("de", "AT") => "C07",
        ("de", "CH") => "807",
        ("de", _) => "407",
        ("fr", "CH") => "100C",
        ("fr", "CA") => "C0C",
        ("fr", _) => "40C",
        ("es", _) => "C0A",
        ("it", _) => "410",
        ("pt", "BR") => "416",
        ("pt", _) => "816",
        ("nl", _) => "413",
        ("pl", _) => "415",
        ("ru", _) => "419",
        ("cs", _) => "405",
        ("sk", _) => "41B",
        ("sl", _) => "424",
        ("hr", _) => "41A",
        ("hu", _) => "40E",
        ("ro", _) => "418",
        ("da", _) => "406",
        ("sv", _) => "41D",
        ("nb" | "no", _) => "414",
        ("fi", _) => "40B",
        ("tr", _) => "41F",
        ("el", _) => "408",
        ("uk", _) => "422",
        ("ja", _) => "411",
        ("zh", "TW") => "404",
        ("zh", _) => "804",
        ("ko", _) => "412",
        _ => return None,
    })
}

/// One style's own code, without those it names.
fn section(style: &Element) -> String {
    let mut out = String::new();
    let look = style.child(TEXT).and_then(|t| t.attr("fo:color")).and_then(color);
    let name = match look {
        Some([255, 0, 0]) => "[Red]",
        Some([0, 0, 255]) => "[Blue]",
        Some([0, 255, 0]) => "[Green]",
        Some([255, 255, 0]) => "[Yellow]",
        Some([255, 0, 255]) => "[Magenta]",
        Some([0, 255, 255]) => "[Cyan]",
        Some([0, 0, 0]) => "[Black]",
        Some([255, 255, 255]) => "[White]",
        _ => "",
    };
    out.push_str(name);
    let dated = matches!(style.name.as_str(), "number:date-style" | "number:time-style");
    if dated && style.elements().any(|e| e.name == "number:day-of-week" || e.attr("number:textual") == Some("true")) {
        if let Some(n) = language(style).filter(|n| *n != "409") {
            let _ = write!(out, "[$-{n}]");
        }
    }
    let whole = style.attr("number:truncate-on-overflow") == Some("false");
    let mut counted = false;
    let marks: &[char] = match style.name.as_str() {
        "number:percentage-style" => &['%'],
        _ if dated => &['/', '.', ','],
        _ => &[],
    };
    for e in style.elements() {
        let long = e.attr("number:style") == Some("long");
        // The first part of a time that can be more than a day's.
        let mut part = |out: &mut String, letter: char| {
            let code: String = std::iter::repeat_n(letter, if long { 2 } else { 1 }).collect();
            if whole && !std::mem::replace(&mut counted, true) {
                let _ = write!(out, "[{code}]");
            } else {
                out.push_str(&code);
            }
        };
        match e.name.as_str() {
            "number:text" => literal(&mut out, &e.text(), marks),
            "number:text-content" => out.push('@'),
            "number:number" => digits(&mut out, e),
            "number:scientific-number" => {
                digits(&mut out, e);
                let least = count(e, "number:min-exponent-digits", 2);
                let sign = if e.attr("number:forced-exponent-sign") == Some("false") { "E-" } else { "E+" };
                out.push_str(sign);
                out.extend(std::iter::repeat_n('0', least.max(1)));
            }
            "number:fraction" => {
                if e.attr("number:min-integer-digits").is_some() {
                    out.push_str(if count(e, "number:min-integer-digits", 0) > 0 { "0 " } else { "# " });
                }
                let over = count(e, "number:min-numerator-digits", 1).max(1);
                out.extend(std::iter::repeat_n('?', over));
                out.push('/');
                match e.attr("number:denominator-value").filter(|v| v.bytes().all(|b| b.is_ascii_digit()) && v.len() < 6) {
                    Some(v) => out.push_str(v),
                    None => out.extend(std::iter::repeat_n('?', count(e, "number:min-denominator-digits", 1).max(1))),
                }
            }
            "number:currency-symbol" => {
                let symbol = e.text();
                match language(e) {
                    Some(n) => _ = write!(out, "[${}-{n}]", symbol.replace([']', '-'], "")),
                    None if symbol == "$" => out.push('$'),
                    None if !symbol.is_empty() => _ = write!(out, "[${}]", symbol.replace([']', '-'], "")),
                    None => {}
                }
            }
            "number:day" => out.push_str(if long { "dd" } else { "d" }),
            "number:month" => out.push_str(match (e.attr("number:textual") == Some("true"), long) {
                (true, true) => "mmmm",
                (true, false) => "mmm",
                (false, true) => "mm",
                (false, false) => "m",
            }),
            "number:year" => out.push_str(if long { "yyyy" } else { "yy" }),
            "number:day-of-week" => out.push_str(if long { "dddd" } else { "ddd" }),
            "number:era" => out.push_str(if long { "gg" } else { "g" }),
            "number:hours" => part(&mut out, 'h'),
            "number:minutes" => part(&mut out, 'm'),
            "number:seconds" => {
                part(&mut out, 's');
                let places = count(e, "number:decimal-places", 0);
                if places > 0 {
                    out.push('.');
                    out.extend(std::iter::repeat_n('0', places.min(3)));
                }
            }
            "number:am-pm" => out.push_str("AM/PM"),
            // Excel shows these anyway.
            "number:boolean" => out.push_str("General"),
            "number:fill-character" => {
                if let Some(c) = e.text().chars().next() {
                    out.push('*');
                    out.push(c);
                }
            }
            _ => {}
        }
    }
    out
}

fn count(e: &Element, name: &str, other: usize) -> usize {
    e.attr(name).and_then(|v| v.parse().ok()).unwrap_or(other).min(30)
}

fn digits(out: &mut String, e: &Element) {
    let least = count(e, "number:min-integer-digits", 0);
    let places = e.attr("number:decimal-places");
    if places.is_none() && least <= 1 && e.name == "number:number" && e.attr("number:grouping") != Some("true") {
        // As many decimals as there are.
        out.push_str("General");
        return;
    }
    let mut whole: String = std::iter::repeat_n('0', least).collect();
    if e.attr("number:grouping") == Some("true") {
        while whole.len() < 4 {
            whole.insert(0, '#');
        }
        let mut grouped = String::new();
        for (n, c) in whole.chars().enumerate() {
            if n > 0 && (whole.len() - n).is_multiple_of(3) {
                grouped.push(',');
            }
            grouped.push(c);
        }
        whole = grouped;
    } else if whole.is_empty() {
        whole.push('#');
    }
    // Text in the middle of the digits, counted from the right.
    let inside: Vec<(usize, String)> =
        e.all("number:embedded-text").filter_map(|t| Some((t.attr("number:position")?.parse().ok()?, t.text()))).collect();
    if !inside.is_empty() && !whole.contains(',') {
        let most = inside.iter().map(|i| i.0).max().unwrap_or(0).min(30);
        while whole.len() <= most {
            whole.insert(0, '#');
        }
        let len = whole.len();
        for (n, c) in whole.chars().enumerate() {
            if let Some((_, text)) = inside.iter().find(|i| i.0 == len - n && n > 0) {
                literal(out, text, &[]);
            }
            out.push(c);
        }
    } else {
        out.push_str(&whole);
    }
    let places = places.and_then(|p| p.parse::<usize>().ok()).unwrap_or(0).min(30);
    if places > 0 {
        out.push('.');
        let replaced = e.attr("number:decimal-replacement");
        let sure = count(e, "number:min-decimal-places", if replaced == Some("") { 0 } else { places }).min(places);
        out.extend(std::iter::repeat_n('0', sure));
        out.extend(std::iter::repeat_n(
            if replaced.is_some_and(|r| r.trim().is_empty() && !r.is_empty()) { '?' } else { '#' },
            places - sure,
        ));
    }
    // Shown in thousands, millions…
    let mut factor = e.attr("number:display-factor").and_then(|f| f.parse::<f64>().ok()).unwrap_or(1.0);
    while factor >= 1000.0 && factor < 1e18 {
        out.push(',');
        factor /= 1000.0;
    }
}
