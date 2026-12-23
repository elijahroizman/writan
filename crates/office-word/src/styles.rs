//! Styles (`word/styles.xml`): what a paragraph's `pStyle` and a run's `rStyle` mean, and the
//! formatting text really has once styles, document defaults and direct formatting are put
//! together the way Word does.

use std::collections::HashMap;

use office_core::drawing::Theme;
use office_core::formats::docx::{read_para_props, read_run_props, val};
use office_core::model::{ParaProps, RunProps, Strike};
use office_core::xml::{ns, word_markup, Element, XmlDoc};
use serde::{Deserialize, Serialize};

/// Word toggles not all represented in the shared run model yet. Kept here so style
/// resolution preserves them without changing office-core's model.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunToggles {
    pub strike: Option<bool>,
    pub double_strike: Option<bool>,
    pub outline: Option<bool>,
    pub shadow: Option<bool>,
    pub emboss: Option<bool>,
    pub imprint: Option<bool>,
    pub vanish: Option<bool>,
}

impl RunToggles {
    fn read(rpr: &Element) -> Self {
        let toggle = |name: &str| rpr.child(ns::W, name).map(|e| val(e).and_then(office_core::units::parse_bool).unwrap_or(true));
        Self {
            strike: toggle("strike"),
            double_strike: toggle("dstrike"),
            outline: toggle("outline"),
            shadow: toggle("shadow"),
            emboss: toggle("emboss"),
            imprint: toggle("imprint"),
            vanish: toggle("vanish"),
        }
    }

    /// Takes what `over` sets, as `how` says from what's set here and there.
    fn apply(&mut self, over: &Self, how: fn(bool, bool) -> bool) {
        macro_rules! take { ($($f:ident),*) => { $(if let Some(v) = over.$f {
            self.$f = Some(how(self.$f.unwrap_or(false), v));
        })* }; }
        take!(strike, double_strike, outline, shadow, emboss, imprint, vanish);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedRun {
    pub props: RunProps,
    pub toggles: RunToggles,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StyleKind {
    Paragraph,
    Character,
    Table,
    Numbering,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Style {
    pub id: String,
    pub name: String,
    pub kind: StyleKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub based_on: Option<String>,
    /// The style the next paragraph gets when you press return.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// The kind's default style (Normal, Default Paragraph Font, Normal Table).
    #[serde(default)]
    pub default: bool,
    #[serde(default)]
    pub para: ParaProps,
    #[serde(default)]
    pub run: RunProps,
    #[serde(default)]
    pub run_toggles: RunToggles,
    /// The list a paragraph style puts its paragraphs in (`w:numPr/w:numId`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub num_id: Option<String>,
    /// Shown in Word's style gallery.
    #[serde(default)]
    pub quick: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Styles {
    pub styles: Vec<Style>,
    /// The document defaults (`w:docDefaults`).
    pub default_para: ParaProps,
    pub default_run: RunProps,
    pub default_run_toggles: RunToggles,
    by_id: HashMap<String, usize>,
    by_name: HashMap<String, usize>,
    defaults: [Option<usize>; 4],
}

fn kind_index(kind: StyleKind) -> usize {
    match kind {
        StyleKind::Paragraph => 0,
        StyleKind::Character => 1,
        StyleKind::Table => 2,
        StyleKind::Numbering => 3,
    }
}

impl Style {
    /// The level of a built-in heading, from 1.
    pub fn heading_level(&self) -> Option<u8> {
        let (name, level) = self.name.split_once(' ')?;
        level.trim().parse().ok().filter(|l| name.eq_ignore_ascii_case("heading") && (1..10).contains(l))
    }
}

impl Styles {
    pub fn parse(doc: &XmlDoc) -> Styles {
        let root = &doc.root;
        let defaults = root.child(ns::W, "docDefaults");
        let default_run = defaults.and_then(|d| d.path(ns::W, &["rPrDefault", "rPr"])).map(read_run_props).unwrap_or_default();
        let default_para = defaults.and_then(|d| d.path(ns::W, &["pPrDefault", "pPr"])).map(read_para_props).unwrap_or_default();
        let styles: Vec<Style> = root.children_named(ns::W, "style").filter_map(parse_style).collect();
        let default_run_toggles = defaults.and_then(|d| d.path(ns::W, &["rPrDefault", "rPr"])).map(RunToggles::read).unwrap_or_default();
        let mut by_id = HashMap::with_capacity(styles.len());
        let mut by_name = HashMap::with_capacity(styles.len());
        let mut default_idxs = [None; 4];
        for (i, s) in styles.iter().enumerate() {
            by_id.entry(s.id.clone()).or_insert(i);
            by_name.entry(s.name.to_ascii_lowercase()).or_insert(i);
            let k = kind_index(s.kind);
            if s.default && default_idxs[k].is_none() {
                default_idxs[k] = Some(i);
            }
        }
        Styles { styles, default_para, default_run, default_run_toggles, by_id, by_name, defaults: default_idxs }
    }

    pub fn get(&self, id: &str) -> Option<&Style> {
        self.by_id.get(id).map(|&i| &self.styles[i])
    }

    /// The style named `name` (as Word shows it: "heading 1"), ignoring case.
    pub fn by_name(&self, name: &str) -> Option<&Style> {
        if name.is_ascii() {
            let mut buf = [0u8; 64];
            if name.len() <= buf.len() {
                for (dst, &b) in buf[..name.len()].iter_mut().zip(name.as_bytes()) {
                    *dst = b.to_ascii_lowercase();
                }
                if let Ok(lower) = std::str::from_utf8(&buf[..name.len()]) {
                    return self.by_name.get(lower).map(|&i| &self.styles[i]);
                }
            }
        }
        self.by_name.get(&name.to_ascii_lowercase()).map(|&i| &self.styles[i])
    }

    /// Whether style `id` is the one Word calls `name` (in lower case).
    pub fn is_named(&self, id: &str, name: &str) -> bool {
        self.get(id).is_some_and(|s| s.name.eq_ignore_ascii_case(name))
    }

    /// Whether a paragraph is in one of the styles of a table of contents or of figures.
    pub fn is_contents(&self, p: &ParaProps) -> bool {
        p.style.as_deref().and_then(|id| self.get(id)).is_some_and(|s| {
            s.name.eq_ignore_ascii_case("table of figures") || s.name.get(..4).is_some_and(|toc| toc.eq_ignore_ascii_case("toc "))
        })
    }

    /// The default style of a kind: Normal for paragraphs.
    pub fn default_of(&self, kind: StyleKind) -> Option<&Style> {
        self.defaults[kind_index(kind)].map(|i| &self.styles[i])
    }

    /// A style and the styles it's based on, the root first. Stops at loops.
    pub fn chain(&self, id: &str) -> Vec<&Style> {
        let mut out: Vec<&Style> = Vec::new();
        let mut next = self.get(id);
        while let Some(s) = next {
            if out.iter().any(|o| o.id == s.id) {
                break;
            }
            out.push(s);
            next = s.based_on.as_deref().and_then(|b| self.get(b));
        }
        out.reverse();
        out
    }

    /// A paragraph's formatting with its style and the document defaults filled in.
    pub fn resolve_para(&self, direct: &ParaProps) -> ParaProps {
        let style = direct.style.clone().or_else(|| self.default_of(StyleKind::Paragraph).map(|s| s.id.clone()));
        let mut p = self.default_para.clone();
        for s in style.as_deref().map(|id| self.chain(id)).unwrap_or_default() {
            over_para(&mut p, &s.para);
        }
        over_para(&mut p, direct);
        p.style = style;
        p
    }

    /// A run's formatting as it shows: document defaults, then the paragraph's style, then
    /// the run's character style, then its own. Bold, italic, caps and strikethrough set in
    /// styles toggle, as Word has it: a character style's bold on a bold heading makes it plain
    /// again. Theme fonts (`+mn-lt`) are turned into their names.
    pub fn resolve_run(&self, para: &ParaProps, direct: &RunProps, theme: Option<&Theme>) -> RunProps {
        self.resolve_run_with_toggles(para, direct, None, theme).props
    }

    /// Full Word run formatting, including toggles awaiting fields in the shared model.
    /// `direct_xml` is the run's raw w:rPr for those additional direct properties.
    pub fn resolve_run_with_toggles(
        &self,
        para: &ParaProps,
        direct: &RunProps,
        direct_xml: Option<&Element>,
        theme: Option<&Theme>,
    ) -> ResolvedRun {
        let para_style = para.style.as_deref().or_else(|| self.default_of(StyleKind::Paragraph).map(|s| s.id.as_str()));
        let mut r = self.default_run.clone();
        let mut toggles = self.default_run_toggles.clone();
        if toggles.strike.is_none() && toggles.double_strike.is_none() {
            match r.strike {
                Some(Strike::Single) => toggles.strike = Some(true),
                Some(Strike::Double) => toggles.double_strike = Some(true),
                Some(Strike::None) => {
                    toggles.strike = Some(false);
                    toggles.double_strike = Some(false);
                }
                None => {}
            }
        }
        for id in [para_style, direct.style.as_deref()].into_iter().flatten() {
            // On over on is off, between a style and the one it's based on, and between the paragraph's
            // and the run's. Off takes the place of the parent's, but not of the paragraph's.
            let on = |was: bool, v: bool| v && !was;
            let was = std::mem::take(&mut r);
            let mut own = RunToggles::default();
            r = RunProps {
                bold: None,
                italic: None,
                bold_complex: None,
                italic_complex: None,
                caps: None,
                small_caps: None,
                ..was.clone()
            };
            for s in self.chain(id) {
                let was = [r.bold, r.italic, r.bold_complex, r.italic_complex, r.caps, r.small_caps];
                over_run(&mut r, &s.run);
                let own_run = [&mut r.bold, &mut r.italic, &mut r.bold_complex, &mut r.italic_complex, &mut r.caps, &mut r.small_caps];
                let set = [s.run.bold, s.run.italic, s.run.bold_complex, s.run.italic_complex, s.run.caps, s.run.small_caps];
                for ((to, was), v) in own_run.into_iter().zip(was).zip(set) {
                    *to = v.map(|v| on(was.unwrap_or(false), v)).or(was);
                }
                own.apply(&s.run_toggles, on);
            }
            let toggle = |base: Option<bool>, over: Option<bool>| over.map(|v| base.unwrap_or(false) ^ v).or(base);
            r.bold = toggle(was.bold, r.bold);
            r.italic = toggle(was.italic, r.italic);
            r.bold_complex = toggle(was.bold_complex, r.bold_complex);
            r.italic_complex = toggle(was.italic_complex, r.italic_complex);
            r.caps = toggle(was.caps, r.caps);
            r.small_caps = toggle(was.small_caps, r.small_caps);
            toggles.apply(&own, |was, v| was ^ v);
        }
        r.strike = if toggles.double_strike == Some(true) {
            Some(Strike::Double)
        } else if toggles.strike == Some(true) {
            Some(Strike::Single)
        } else if toggles.strike.is_some() || toggles.double_strike.is_some() {
            Some(Strike::None)
        } else {
            None
        };
        if let Some(strike) = direct.strike {
            toggles.strike = Some(strike == Strike::Single);
            toggles.double_strike = Some(strike == Strike::Double);
        }
        if let Some(xml) = direct_xml {
            toggles.apply(&RunToggles::read(xml), |_, v| v);
        }
        over_run(&mut r, direct);
        r.style = direct.style.clone();
        // A file without a theme of its own (some tools write none) has Office's, as in Word.
        static OFFICE: std::sync::OnceLock<Theme> = std::sync::OnceLock::new();
        if let Some(theme) = theme.or_else(|| Some(OFFICE.get_or_init(Theme::office))) {
            for f in [&mut r.font, &mut r.font_east_asian, &mut r.font_complex] {
                if let Some(name) = f.as_deref().and_then(|t| theme.font(t)) {
                    *f = Some(name.to_string());
                }
            }
        }
        ResolvedRun { props: r, toggles }
    }
}

fn parse_style(el: &Element) -> Option<Style> {
    let kind = match el.attr_ns(ns::W, "type").unwrap_or("paragraph") {
        "paragraph" => StyleKind::Paragraph,
        "character" => StyleKind::Character,
        "table" => StyleKind::Table,
        "numbering" => StyleKind::Numbering,
        _ => return None,
    };
    let child_val = |local: &str| el.child(ns::W, local).and_then(val).map(str::to_string);
    let ppr = el.child(ns::W, "pPr");
    Some(Style {
        id: el.attr_ns(ns::W, "styleId")?.to_string(),
        name: child_val("name").unwrap_or_default(),
        kind,
        based_on: child_val("basedOn"),
        next: child_val("next"),
        default: el.attr_ns(ns::W, "default").and_then(office_core::units::parse_bool).unwrap_or(false),
        para: ppr.map(read_para_props).unwrap_or_default(),
        run: el.child(ns::W, "rPr").map(read_run_props).unwrap_or_default(),
        run_toggles: el.child(ns::W, "rPr").map(RunToggles::read).unwrap_or_default(),
        num_id: ppr.and_then(|p| p.path(ns::W, &["numPr", "numId"])).and_then(val).map(str::to_string),
        quick: el.child(ns::W, "qFormat").is_some(),
    })
}

pub fn over_run(base: &mut RunProps, over: &RunProps) {
    base.overlay(over);
}

pub fn over_para(base: &mut ParaProps, over: &ParaProps) {
    base.overlay(over);
}

/// The styles Word has built in, as Word 2016 and later define them, for documents that use
/// one without defining it (a converted workbook's sheet names are Heading 1).
pub fn builtin(id: &str) -> Option<Element> {
    if let Some(level) = id.strip_prefix("Heading").and_then(|l| l.parse::<u8>().ok()).filter(|l| (1..=6).contains(l)) {
        let (before, size) = [(240, 32), (40, 26), (40, 24), (40, 0), (40, 0), (40, 0)][level as usize - 1];
        let (color, shade) = if matches!(level, 3 | 6) { ("1F3763", "7F") } else { ("2F5496", "BF") };
        let italic = if level == 4 { "<w:i/><w:iCs/>" } else { "" };
        let size = if size > 0 { format!(r#"<w:sz w:val="{size}"/><w:szCs w:val="{size}"/>"#) } else { String::new() };
        let look = format!(
            r#"<w:next w:val="Normal"/><w:uiPriority w:val="9"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="{before}" w:after="0"/><w:outlineLvl w:val="{}"/></w:pPr><w:rPr><w:rFonts w:asciiTheme="majorHAnsi" w:eastAsiaTheme="majorEastAsia" w:hAnsiTheme="majorHAnsi" w:cstheme="majorBidi"/>{italic}<w:color w:val="{color}" w:themeColor="accent1" w:themeShade="{shade}"/>{size}</w:rPr>"#,
            level - 1
        );
        return Some(style(id, "paragraph", &format!("heading {level}"), "Normal", &look));
    }
    if let Some(level) = id.strip_prefix("TOC").and_then(|l| l.parse::<u8>().ok()).filter(|l| (1..=9).contains(l)) {
        let indent = if level > 1 { format!(r#"<w:ind w:left="{}"/>"#, 220 * u32::from(level - 1)) } else { String::new() };
        let look = format!(r#"<w:next w:val="Normal"/><w:uiPriority w:val="39"/><w:pPr><w:spacing w:after="100"/>{indent}</w:pPr>"#);
        return Some(style(id, "paragraph", &format!("toc {level}"), "Normal", &look));
    }
    let (kind, name, base, look) = match id {
        "Title" => (
            "paragraph",
            "Title",
            "Normal",
            concat!(
                r#"<w:next w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/><w:contextualSpacing/></w:pPr>"#,
                r#"<w:rPr><w:rFonts w:asciiTheme="majorHAnsi" w:eastAsiaTheme="majorEastAsia" w:hAnsiTheme="majorHAnsi" w:cstheme="majorBidi"/>"#,
                r#"<w:spacing w:val="-10"/><w:kern w:val="28"/><w:sz w:val="56"/><w:szCs w:val="56"/></w:rPr>"#,
            ),
        ),
        "Subtitle" => (
            "paragraph",
            "Subtitle",
            "Normal",
            concat!(
                r#"<w:next w:val="Normal"/><w:qFormat/>"#,
                r#"<w:rPr><w:color w:val="5A5A5A" w:themeColor="text1" w:themeTint="A5"/><w:spacing w:val="15"/></w:rPr>"#,
            ),
        ),
        "ListParagraph" => {
            ("paragraph", "List Paragraph", "Normal", r#"<w:qFormat/><w:pPr><w:ind w:left="720"/><w:contextualSpacing/></w:pPr>"#)
        }
        "Quote" => (
            "paragraph",
            "Quote",
            "Normal",
            concat!(
                r#"<w:next w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:before="200" w:after="160"/><w:ind w:left="864" w:right="864"/><w:jc w:val="center"/></w:pPr>"#,
                r#"<w:rPr><w:i/><w:iCs/><w:color w:val="404040" w:themeColor="text1" w:themeTint="BF"/></w:rPr>"#,
            ),
        ),
        "FootnoteText" => (
            "paragraph",
            "footnote text",
            "Normal",
            concat!(
                r#"<w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr>"#,
                r#"<w:rPr><w:sz w:val="20"/><w:szCs w:val="20"/></w:rPr>"#,
            ),
        ),
        "EndnoteText" => (
            "paragraph",
            "endnote text",
            "Normal",
            concat!(
                r#"<w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr>"#,
                r#"<w:rPr><w:sz w:val="20"/><w:szCs w:val="20"/></w:rPr>"#,
            ),
        ),
        "FootnoteReference" => {
            ("character", "footnote reference", "DefaultParagraphFont", r#"<w:rPr><w:vertAlign w:val="superscript"/></w:rPr>"#)
        }
        "EndnoteReference" => {
            ("character", "endnote reference", "DefaultParagraphFont", r#"<w:rPr><w:vertAlign w:val="superscript"/></w:rPr>"#)
        }
        "TOCHeading" => (
            "paragraph",
            "TOC Heading",
            "Heading1",
            r#"<w:next w:val="Normal"/><w:uiPriority w:val="39"/><w:qFormat/><w:pPr><w:numPr><w:numId w:val="0"/></w:numPr><w:outlineLvl w:val="9"/></w:pPr>"#,
        ),
        "TableofFigures" => (
            "paragraph",
            "table of figures",
            "Normal",
            r#"<w:next w:val="Normal"/><w:uiPriority w:val="99"/><w:pPr><w:spacing w:after="0"/></w:pPr>"#,
        ),
        "Hyperlink" => (
            "character",
            "Hyperlink",
            "DefaultParagraphFont",
            r#"<w:rPr><w:color w:val="0563C1" w:themeColor="hyperlink"/><w:u w:val="single"/></w:rPr>"#,
        ),
        "Strong" => ("character", "Strong", "DefaultParagraphFont", r#"<w:qFormat/><w:rPr><w:b/><w:bCs/></w:rPr>"#),
        "Emphasis" => ("character", "Emphasis", "DefaultParagraphFont", r#"<w:qFormat/><w:rPr><w:i/><w:iCs/></w:rPr>"#),
        "TableGrid" => (
            "table",
            "Table Grid",
            "TableNormal",
            concat!(
                r#"<w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr>"#,
                r#"<w:tblPr><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="auto"/>"#,
                r#"<w:left w:val="single" w:sz="4" w:space="0" w:color="auto"/>"#,
                r#"<w:bottom w:val="single" w:sz="4" w:space="0" w:color="auto"/>"#,
                r#"<w:right w:val="single" w:sz="4" w:space="0" w:color="auto"/>"#,
                r#"<w:insideH w:val="single" w:sz="4" w:space="0" w:color="auto"/>"#,
                r#"<w:insideV w:val="single" w:sz="4" w:space="0" w:color="auto"/></w:tblBorders></w:tblPr>"#,
            ),
        ),
        _ => return None,
    };
    Some(style(id, kind, name, base, look))
}

fn style(id: &str, kind: &str, name: &str, base: &str, look: &str) -> Element {
    word_markup(&format!(
        r#"<w:style w:type="{kind}" w:styleId="{id}"><w:name w:val="{name}"/><w:basedOn w:val="{base}"/>{look}</w:style>"#
    ))
}

/// Adds the built-in styles in `ids` that the style sheet doesn't have; returns whether it
/// added any.
pub fn add_missing(styles: &mut XmlDoc, ids: &[String]) -> bool {
    let have: Vec<String> =
        styles.root.children_named(ns::W, "style").filter_map(|s| s.attr_ns(ns::W, "styleId")).map(str::to_string).collect();
    let mut added = false;
    for id in ids {
        if have.contains(id) {
            continue;
        }
        if let Some(el) = builtin(id) {
            styles.root.push(el);
            added = true;
        }
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_core::xml::parse;

    const STYLES: &str = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme="minorHAnsi"/><w:sz w:val="22"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160"/></w:pPr></w:pPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:before="240" w:after="0"/></w:pPr><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Heading1"/><w:rPr><w:sz w:val="26"/></w:rPr></w:style>
<w:style w:type="character" w:styleId="Strong"><w:name w:val="Strong"/><w:rPr><w:b/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Loop"><w:name w:val="Loop"/><w:basedOn w:val="Loop"/></w:style>
</w:styles>"#;

    #[test]
    fn resolves_like_word() {
        let s = Styles::parse(&parse(STYLES.as_bytes()).unwrap());
        assert_eq!(s.by_name("Heading 2").unwrap().id, "Heading2");
        assert_eq!(s.chain("Heading2").iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["Normal", "Heading1", "Heading2"]);
        assert_eq!(s.chain("Loop").len(), 1, "a style based on itself stops");

        let h2 = ParaProps { style: Some("Heading2".into()), ..Default::default() };
        let p = s.resolve_para(&h2);
        assert_eq!(p.space_before, Some(office_core::units::Emu::from_twips(240)));
        assert_eq!(p.space_after, Some(office_core::units::Emu(0)));
        let theme = Theme::office();
        let r = s.resolve_run(&h2, &RunProps::default(), Some(&theme));
        assert_eq!((r.bold, r.size, r.font.as_deref()), (Some(true), Some(office_core::units::FontSize(1300)), Some("Calibri")));
        // Strong's bold on a bold heading toggles it off; direct bold is bold whatever.
        let strong = RunProps { style: Some("Strong".into()), ..Default::default() };
        assert_eq!(s.resolve_run(&h2, &strong, None).bold, Some(false));
        let direct = RunProps { style: Some("Strong".into()), bold: Some(true), ..Default::default() };
        assert_eq!(s.resolve_run(&h2, &direct, None).bold, Some(true));
        // A style's own setting takes the place of the one it's based on: Word shows World Bank
        // clauses, in a style that takes its parent's bold off, as plain.
        let plain = STYLES.replace(r#"<w:rPr><w:sz w:val="26"/></w:rPr>"#, r#"<w:rPr><w:b w:val="0"/></w:rPr>"#);
        let plain = Styles::parse(&parse(plain.as_bytes()).unwrap());
        assert_eq!(plain.resolve_run(&h2, &RunProps::default(), None).bold, Some(false));
        assert_eq!(plain.resolve_run(&h2, &strong, None).bold, Some(true));
        // A paragraph without a style is Normal's.
        assert_eq!(s.resolve_para(&ParaProps::default()).style.as_deref(), Some("Normal"));
        assert_eq!(s.resolve_run(&ParaProps::default(), &RunProps::default(), None).size, Some(office_core::units::FontSize(1100)));
    }

    #[test]
    fn adds_built_in_styles() {
        let mut doc = parse(STYLES.as_bytes()).unwrap();
        assert!(add_missing(&mut doc, &["Heading1".into(), "Heading3".into(), "Title".into(), "Nonsense".into()]));
        let s = Styles::parse(&doc);
        assert_eq!(s.styles.iter().filter(|s| s.id == "Heading1").count(), 1, "the document's own stays");
        assert_eq!(s.get("Heading3").unwrap().based_on.as_deref(), Some("Normal"));
        assert_eq!(s.get("Title").unwrap().run.size, Some(office_core::units::FontSize(2800)));
        assert!(s.get("Nonsense").is_none());
        assert!(!add_missing(&mut doc, &["Heading3".into()]));
    }
}
