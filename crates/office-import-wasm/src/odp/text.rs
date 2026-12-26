//! Text as DrawingML. Each paragraph's and run's formatting is worked out in full from its styles, and
//! what it would have anyway, from its master or the presentation, is left out.

use std::fmt::Write;

use office_legacy::xml::escape;

use crate::odf::list::{levels, plain_bullet, ListLevel};
use crate::odf::text::{chars, para, Fonts};
use crate::odf::{percent, Element, Node, Styles};
use crate::word::model::{Chars, Ink, LineHeight, Para, Underline};

/// All of a paragraph's formatting, and its text's.
#[derive(Clone, Default, PartialEq)]
pub struct Full {
    pub para: Para,
    pub chars: Chars,
    /// Its mark: `a:buNone`, or `a:buChar` and what comes before it.
    pub bullet: String,
}

/// What text has when nothing says otherwise.
pub fn plain() -> Full {
    Full {
        para: Para {
            left: Some(0),
            right: Some(0),
            first: Some(0),
            before: Some(0),
            after: Some(0),
            line: Some(LineHeight::Lines(240)),
            align: Some("left"),
            rtl: Some(false),
            ..Para::default()
        },
        chars: Chars {
            font: Some("Liberation Sans".into()),
            size: Some(36),
            bold: Some(false),
            italic: Some(false),
            caps: Some(false),
            small_caps: Some(false),
            strike: Some(false),
            double_strike: Some(false),
            outline: Some(false),
            shadow: Some(false),
            underline: Some(Underline { style: "none", color: None }),
            color: Some(Ink::Auto),
            spacing: Some(0),
            vertical: Some("baseline"),
            ..Chars::default()
        },
        bullet: "<a:buNone/>".into(),
    }
}

impl Full {
    /// This with a style's own properties on top.
    pub fn with(&self, style: &Element, fonts: &Fonts) -> Full {
        let mut out = self.clone();
        if let Some(p) = style.child("style:paragraph-properties") {
            let own = para(p);
            let tabs = if own.tabs.is_empty() { out.para.tabs.clone() } else { own.tabs.clone() };
            out.para = own.over(&out.para);
            out.para.tabs = tabs;
        }
        if let Some(t) = style.child("style:text-properties") {
            out.chars = chars(t, fonts, out.chars.size.unwrap_or(36)).over(&out.chars);
        }
        out
    }

    pub fn with_all<'a>(self, styles: impl IntoIterator<Item = &'a Element>, fonts: &Fonts) -> Full {
        styles.into_iter().fold(self, |all, s| all.with(s, fonts))
    }

    /// This in a list, at a level of it. Without `marked` it's text that goes on under a mark.
    pub fn listed(mut self, level: Option<&ListLevel>, marked: bool, start: Option<u32>, fonts: &Fonts) -> Full {
        let Some(level) = level else { return self };
        let (left, first) = (self.para.left.unwrap_or(0), self.para.first.unwrap_or(0));
        if level.adds || self.para.left.is_none_or(|l| l == 0) {
            self.para.left = Some(level.left + left);
            self.para.first = Some(if marked { level.first + first } else { first });
        }
        if marked {
            self.bullet = bullet(level, start, fonts);
        }
        self
    }

    /// `a:pPr` or the like, less what `base` has already.
    pub fn write_para(&self, out: &mut String, tag: &str, level: usize, base: &Full, inner: &str) {
        let own = self.para.clone().unlike(&base.para);
        let start = out.len();
        _ = write!(out, "<a:{tag}");
        let far = |v: i32| (v as i64 * 635).clamp(-51_206_400, 51_206_400);
        if let Some(v) = own.left {
            _ = write!(out, " marL=\"{}\"", far(v).max(0));
        }
        if let Some(v) = own.right {
            _ = write!(out, " marR=\"{}\"", far(v).max(0));
        }
        if level > 0 && tag == "pPr" {
            _ = write!(out, " lvl=\"{level}\"");
        }
        if let Some(v) = own.first {
            _ = write!(out, " indent=\"{}\"", far(v));
        }
        let rtl = self.para.rtl == Some(true);
        if own.align.is_some() || own.rtl.is_some() {
            let align = match self.para.align {
                Some("center") => "ctr",
                Some("right") => "r",
                Some("both") => "just",
                Some("distribute") => "dist",
                _ => "l",
            };
            _ = write!(out, " algn=\"{align}\"");
        }
        if own.rtl.is_some() {
            _ = write!(out, " rtl=\"{}\"", rtl as u8);
        }
        let head = out.len();
        out.push('>');
        let points = |v: i32| (v * 5).clamp(0, 158_400);
        // Single is what lines are anyway.
        if let Some(line) = own.line.filter(|l| *l != LineHeight::Lines(240) || base.para.line.is_some()) {
            _ = match line {
                LineHeight::Lines(v) => {
                    write!(out, "<a:lnSpc><a:spcPct val=\"{}\"/></a:lnSpc>", (v as i64 * 100_000 / 240).clamp(1000, 13_200_000))
                }
                LineHeight::Exactly(v) | LineHeight::AtLeast(v) => write!(out, "<a:lnSpc><a:spcPts val=\"{}\"/></a:lnSpc>", points(v)),
            };
        }
        for (tag, v) in [("spcBef", own.before), ("spcAft", own.after)] {
            if let Some(v) = v {
                _ = write!(out, "<a:{tag}><a:spcPts val=\"{}\"/></a:{tag}>", points(v));
            }
        }
        if self.bullet != base.bullet {
            out.push_str(&self.bullet);
        }
        if !self.para.tabs.is_empty() && self.para.tabs != base.para.tabs {
            out.push_str("<a:tabLst>");
            for t in self.para.tabs.iter().take(32) {
                let kind = match t.kind {
                    "center" => "ctr",
                    "right" => "r",
                    "decimal" => "dec",
                    _ => "l",
                };
                _ = write!(out, "<a:tab pos=\"{}\" algn=\"{kind}\"/>", far(t.at.saturating_add(self.para.left.unwrap_or(0))));
            }
            out.push_str("</a:tabLst>");
        }
        out.push_str(inner);
        if out.len() == head + 1 {
            out.truncate(head);
            // Nothing to say at all.
            if out.len() == start + tag.len() + 3 && tag == "pPr" {
                out.truncate(start);
            } else {
                out.push_str("/>");
            }
        } else {
            _ = write!(out, "</a:{tag}>");
        }
    }
}

/// Automatic text is black, or white on something dark.
pub fn write_chars(out: &mut String, tag: &str, now: &Chars, base: &Chars, dark: bool, link: &str) {
    let own = now.clone().unlike(base);
    _ = write!(out, "<a:{tag}");
    if let Some(lang) = &own.lang {
        _ = write!(out, " lang=\"{}\"", escape(lang));
    }
    if let Some(size) = own.size {
        _ = write!(out, " sz=\"{}\"", (size as u32 * 50).clamp(100, 400_000));
    }
    if let Some(v) = own.bold {
        _ = write!(out, " b=\"{}\"", v as u8);
    }
    if let Some(v) = own.italic {
        _ = write!(out, " i=\"{}\"", v as u8);
    }
    if let Some(u) = &own.underline {
        let style = match u.style {
            "none" => "none",
            "words" => "words",
            "double" => "dbl",
            "thick" => "heavy",
            "dotted" => "dotted",
            "dottedHeavy" => "dottedHeavy",
            "dash" => "dash",
            "dashedHeavy" => "dashHeavy",
            "dashLong" => "dashLong",
            "dashLongHeavy" => "dashLongHeavy",
            "dotDash" => "dotDash",
            "dashDotHeavy" => "dotDashHeavy",
            "dotDotDash" => "dotDotDash",
            "dashDotDotHeavy" => "dotDotDashHeavy",
            "wave" => "wavy",
            "wavyHeavy" => "wavyHeavy",
            "wavyDouble" => "wavyDbl",
            _ => "sng",
        };
        _ = write!(out, " u=\"{style}\"");
    }
    if own.strike.is_some() || own.double_strike.is_some() {
        let style = match (now.strike, now.double_strike) {
            (_, Some(true)) => "dblStrike",
            (Some(true), _) => "sngStrike",
            _ => "noStrike",
        };
        _ = write!(out, " strike=\"{style}\"");
    }
    if let Some(v) = own.kern {
        _ = write!(out, " kern=\"{}\"", if v > 0 { 1200 } else { 0 });
    }
    if own.caps.is_some() || own.small_caps.is_some() {
        let style = match (now.caps, now.small_caps) {
            (Some(true), _) => "all",
            (_, Some(true)) => "small",
            _ => "none",
        };
        _ = write!(out, " cap=\"{style}\"");
    }
    if let Some(v) = own.spacing {
        _ = write!(out, " spc=\"{}\"", (v * 5).clamp(-400_000, 400_000));
    }
    if own.vertical.is_some() || own.position.is_some() {
        let raised = match (now.vertical, now.position, now.size) {
            (Some("superscript"), ..) => 33_000,
            (Some("subscript"), ..) => -25_000,
            (_, Some(p), Some(size)) if size > 0 => p * 100_000 / size as i32,
            _ => 0,
        };
        _ = write!(out, " baseline=\"{raised}\"");
    }
    out.push('>');
    if own.outline == Some(true) {
        out.push_str("<a:ln w=\"9525\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill></a:ln><a:noFill/>");
    } else if own.color.is_some() || dark && now.color == Some(Ink::Auto) {
        out.push_str("<a:solidFill>");
        out.push_str(&ink(now.color.unwrap_or(Ink::Auto), dark));
        out.push_str("</a:solidFill>");
    }
    if own.shadow == Some(true) {
        out.push_str(
            "<a:effectLst><a:outerShdw blurRad=\"0\" dist=\"25400\" dir=\"2700000\" algn=\"tl\" rotWithShape=\"0\"><a:srgbClr val=\"808080\"/></a:outerShdw></a:effectLst>",
        );
    }
    if let Some(Ink::Rgb(r, g, b)) = own.shade.map(|s| s.fill) {
        _ = write!(out, "<a:highlight><a:srgbClr val=\"{r:02X}{g:02X}{b:02X}\"/></a:highlight>");
    }
    if let Some(Ink::Rgb(r, g, b)) = own.underline.as_ref().and_then(|u| u.color) {
        _ = write!(out, "<a:uFill><a:solidFill><a:srgbClr val=\"{r:02X}{g:02X}{b:02X}\"/></a:solidFill></a:uFill>");
    }
    for (tag, font) in [("latin", &own.font), ("ea", &own.font_asian), ("cs", &own.font_complex)] {
        if let Some(font) = font {
            _ = write!(out, "<a:{tag} typeface=\"{}\"/>", escape(font));
        }
    }
    out.push_str(link);
    if out.ends_with('>') && out[..out.len() - 1].rfind('<').is_some_and(|at| out[at..].starts_with(&format!("<a:{tag}"))) {
        out.pop();
        out.push_str("/>");
    } else {
        _ = write!(out, "</a:{tag}>");
    }
}

fn ink(color: Ink, dark: bool) -> String {
    match color {
        Ink::Rgb(r, g, b) => format!("<a:srgbClr val=\"{r:02X}{g:02X}{b:02X}\"/>"),
        Ink::Auto if dark => "<a:schemeClr val=\"bg1\"/>".into(),
        Ink::Auto => "<a:schemeClr val=\"tx1\"/>".into(),
    }
}

fn bullet(level: &ListLevel, start: Option<u32>, fonts: &Fonts) -> String {
    let mut out = String::new();
    let look = level.text.map(|t| chars(t, fonts, 36)).unwrap_or_default();
    if let Some(Ink::Rgb(r, g, b)) = look.color {
        _ = write!(out, "<a:buClr><a:srgbClr val=\"{r:02X}{g:02X}{b:02X}\"/></a:buClr>");
    }
    if let Some(p) = level.text.and_then(|t| t.attr("fo:font-size")).and_then(percent) {
        _ = write!(out, "<a:buSzPct val=\"{:.0}\"/>", (p * level.enlarged()).clamp(25.0, 400.0) * 1000.0);
    }
    if let Some(mark) = &level.bullet {
        let own = look.font.as_deref().is_none_or(|f| matches!(f, "OpenSymbol" | "StarSymbol"));
        let shown = match plain_bullet(mark).filter(|_| own) {
            Some(plain) => {
                out.push_str("<a:buFont typeface=\"Arial\"/>");
                plain.to_string()
            }
            None => {
                if let Some(font) = look.font.filter(|_| !own) {
                    _ = write!(out, "<a:buFont typeface=\"{}\"/>", escape(&font));
                }
                mark.chars().take(8).collect()
            }
        };
        _ = write!(out, "<a:buChar char=\"{}\"/>", escape(&shown));
        return out;
    }
    let kind = match level.format {
        "none" => {
            // Only what would be around the number.
            let around = format!("{}{}", level.prefix, level.suffix);
            return if around.is_empty() { "<a:buNone/>".into() } else { format!("{out}<a:buChar char=\"{}\"/>", escape(&around)) };
        }
        "lowerLetter" => "alphaLc",
        "upperLetter" => "alphaUc",
        "lowerRoman" => "romanLc",
        "upperRoman" => "romanUc",
        _ => "arabic",
    };
    let around = match (level.prefix.trim(), level.suffix.trim()) {
        ("(", ")") => "ParenBoth",
        (_, ")") => "ParenR",
        ("", "") if kind == "arabic" => "Plain",
        _ => "Period",
    };
    let start = start.unwrap_or(level.start).clamp(1, 32_767);
    let start = if start > 1 { format!(" startAt=\"{start}\"") } else { String::new() };
    _ = write!(out, "<a:buAutoNum type=\"{kind}{around}\"{start}/>");
    out
}

/// What goes where a slide shows its number, the date or a footer.
#[derive(Clone, Default)]
pub struct Fields {
    /// The slide's number, or none on a master.
    pub number: Option<usize>,
    pub count: usize,
    pub footer: Option<String>,
    pub header: Option<String>,
    /// The date's text, and whether it's always the same one.
    pub date: Option<(String, bool)>,
    /// The slide's name.
    pub name: String,
}

/// What a text is written with.
pub struct Setting<'s, 'a> {
    pub styles: &'s Styles<'a>,
    pub fonts: &'s Fonts,
    pub fields: &'s Fields,
    /// The text's formatting and what it would inherit, by level.
    pub now: Vec<Full>,
    pub base: Vec<Full>,
    pub list: Option<&'a Element>,
    pub dark: bool,
    /// For `a:hlinkClick`.
    pub link: &'s mut dyn FnMut(&str) -> String,
    /// How tall the text comes to, in twips, by size: each paragraph's letters, lines and space.
    pub measured: Vec<Measured>,
    /// Numbers for fields, which need one each.
    pub guid: u32,
}

pub struct Measured {
    size: u16,
    /// Letters on each of its lines.
    lines: Vec<usize>,
    line: LineHeight,
    around: i32,
    left: i32,
}

struct Run {
    chars: Chars,
    link: String,
    text: String,
    /// `slidenum` or `datetime1`.
    field: &'static str,
}

impl<'a> Setting<'_, 'a> {
    /// All the paragraphs in an element.
    pub fn write(&mut self, out: &mut String, e: &'a Element) {
        let start = out.len();
        self.blocks(out, e, 0, None, false, None);
        if out.len() == start {
            self.paragraph(out, None, 0, None, false, None);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn blocks(&mut self, out: &mut String, e: &'a Element, depth: usize, list: Option<&'a Element>, marked: bool, mut start: Option<u32>) {
        let mut marked = marked;
        for e in e.elements() {
            if out.len() > office_legacy::package::LARGEST_PART / 2 {
                return;
            }
            match e.name.as_str() {
                "text:p" | "text:h" => {
                    self.paragraph(out, Some(e), depth.saturating_sub(1), list, marked, start.take());
                    marked = false;
                }
                "text:list" => {
                    let own = e.attr("text:style-name").and_then(|n| self.styles.named("text:list-style", n)).or(list).or(self.list);
                    for item in e.elements() {
                        let start = item.attr("text:start-value").and_then(|v| v.parse().ok());
                        self.blocks(out, item, depth + 1, own, item.name == "text:list-item", start);
                    }
                }
                _ => {}
            }
        }
    }

    fn paragraph(
        &mut self,
        out: &mut String,
        e: Option<&'a Element>,
        level: usize,
        list: Option<&'a Element>,
        marked: bool,
        start: Option<u32>,
    ) {
        let level = level.min(8);
        let mut now = self.now[level.min(self.now.len() - 1)].clone();
        now.bullet = "<a:buNone/>".into();
        let chain = e.and_then(|e| e.attr("text:style-name")).map(|n| self.styles.chain("paragraph", n)).unwrap_or_default();
        now = now.with_all(chain.iter().rev().copied(), self.fonts);
        let numbered =
            !chain.iter().any(|s| s.child("style:paragraph-properties").and_then(|p| p.attr("text:enable-numbering")) == Some("false"));
        if let Some(list) = list {
            let all = levels(list);
            now = now.listed(all[level].as_ref(), marked && numbered, start, self.fonts);
        }
        let base = self.base[level.min(self.base.len() - 1)].clone();
        let mut runs = Vec::new();
        let mut space = true;
        if let Some(e) = e {
            self.runs(e, &now.chars, "", &mut space, &mut runs);
        }
        let mut lines = vec![0];
        let mut size = 0;
        out.push_str("<a:p>");
        now.write_para(out, "pPr", level, &base, "");
        for run in &runs {
            size = size.max(run.chars.size.unwrap_or(36));
            if run.field.is_empty() {
                for (i, words) in run.text.split('\n').enumerate() {
                    if i > 0 {
                        out.push_str("<a:br>");
                        write_chars(out, "rPr", &run.chars, &base.chars, self.dark, "");
                        out.push_str("</a:br>");
                        lines.push(0);
                    }
                    *lines.last_mut().expect("one line") += words.chars().count();
                    let words = escape(words);
                    if !words.is_empty() {
                        out.push_str("<a:r>");
                        write_chars(out, "rPr", &run.chars, &base.chars, self.dark, &run.link);
                        _ = write!(out, "<a:t>{words}</a:t></a:r>");
                    }
                }
            } else {
                self.guid += 1;
                _ = write!(out, "<a:fld id=\"{{B6F15528-21DE-4FAA-801E-{:012X}}}\" type=\"{}\">", self.guid, run.field);
                write_chars(out, "rPr", &run.chars, &base.chars, self.dark, &run.link);
                _ = write!(out, "<a:t>{}</a:t></a:fld>", escape(&run.text));
                *lines.last_mut().expect("one line") += run.text.chars().count();
            }
        }
        if runs.is_empty() {
            write_chars(out, "endParaRPr", &now.chars, &base.chars, self.dark, "");
            size = now.chars.size.unwrap_or(36);
        }
        out.push_str("</a:p>");
        self.measured.push(Measured {
            size,
            lines,
            line: now.para.line.unwrap_or(LineHeight::Lines(240)),
            around: now.para.before.unwrap_or(0) + now.para.after.unwrap_or(0),
            left: now.para.left.unwrap_or(0),
        });
    }

    fn runs(&mut self, e: &'a Element, look: &Chars, link: &str, space: &mut bool, out: &mut Vec<Run>) {
        for n in &e.children {
            let e = match n {
                Node::Text(t) => {
                    let mut text = String::with_capacity(t.len());
                    for c in t.chars() {
                        if matches!(c, ' ' | '\t' | '\n' | '\r') {
                            if !*space {
                                text.push(' ');
                            }
                            *space = true;
                        } else {
                            text.push(c);
                            *space = false;
                        }
                    }
                    add(out, look, link, &text);
                    continue;
                }
                Node::Element(e) => e,
            };
            let mut field = |kind: &'static str, text: String, out: &mut Vec<Run>| {
                *space = false;
                out.push(Run { chars: look.clone(), link: link.to_string(), text, field: kind });
            };
            match e.name.as_str() {
                "text:span" => {
                    let chain = e.attr("text:style-name").map(|n| self.styles.chain("text", n)).unwrap_or_default();
                    let mut inner = look.clone();
                    for s in chain.iter().rev().filter_map(|s| s.child("style:text-properties")) {
                        inner = chars(s, self.fonts, inner.size.unwrap_or(36)).over(&inner);
                    }
                    self.runs(e, &inner, link, space, out);
                }
                "text:s" => {
                    let n = e.attr("text:c").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).min(1000);
                    add(out, look, link, &" ".repeat(n));
                    *space = false;
                }
                "text:tab" => {
                    add(out, look, link, "\t");
                    *space = false;
                }
                "text:line-break" => {
                    add(out, look, link, "\n");
                    *space = false;
                }
                "text:a" => {
                    let to = e.attr("xlink:href").map(|h| (self.link)(h)).unwrap_or_default();
                    self.runs(e, look, &to, space, out);
                }
                "text:page-number" => match self.fields.number {
                    Some(n) => field("slidenum", n.to_string(), out),
                    None => field("slidenum", "‹#›".into(), out),
                },
                "text:page-count" if self.fields.count > 0 => add(out, look, link, &self.fields.count.to_string()),
                "loext:page-name" if !self.fields.name.is_empty() => add(out, look, link, &self.fields.name),
                "presentation:footer" => {
                    if let Some(text) = &self.fields.footer {
                        add(out, look, link, text);
                    }
                }
                "presentation:header" => {
                    if let Some(text) = &self.fields.header {
                        add(out, look, link, text);
                    }
                }
                "presentation:date-time" => {
                    if let Some((text, fixed)) = &self.fields.date {
                        if *fixed {
                            add(out, look, link, text)
                        } else {
                            field("datetime1", text.clone(), out)
                        }
                    }
                }
                "text:date" if e.attr("text:fixed") != Some("true") => field("datetime1", e.text(), out),
                "text:time" if e.attr("text:fixed") != Some("true") => field("datetime10", e.text(), out),
                "office:annotation" | "office:annotation-end" | "office:event-listeners" => {}
                _ => self.runs(e, look, link, space, out),
            }
        }
    }

    /// The share of its size text has to shrink to for a box this large, in twips.
    pub fn shrink(&self, width: i32, height: i32) -> Option<u32> {
        let tall = |share: f64| -> f64 {
            self.measured
                .iter()
                .map(|m| {
                    let size = m.size as f64 * 10.0 * share;
                    let room = (width - m.left).max(200) as f64;
                    let lines: f64 = m.lines.iter().map(|letters| (*letters as f64 * size * 0.5 / room).ceil().max(1.0)).sum();
                    let line = match m.line {
                        LineHeight::Lines(n) => size * 1.17 * n as f64 / 240.0,
                        LineHeight::AtLeast(n) | LineHeight::Exactly(n) => n as f64,
                    };
                    lines * line + m.around as f64 * share
                })
                .sum()
        };
        (tall(1.0) > height as f64).then(|| (25..=95).rev().step_by(5).find(|s| tall(*s as f64 / 100.0) <= height as f64).unwrap_or(25))
    }
}

/// Adds text to the run before, if it looks the same.
fn add(out: &mut Vec<Run>, look: &Chars, link: &str, text: &str) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(run) if run.field.is_empty() && run.chars == *look && run.link == link => run.text.push_str(text),
        _ => out.push(Run { chars: look.clone(), link: link.to_string(), text: text.to_string(), field: "" }),
    }
}
