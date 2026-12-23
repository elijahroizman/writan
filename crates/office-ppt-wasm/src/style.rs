//! Character and paragraph formatting: what a file's runs, rulers and master styles set
//! ([MS-PPT] 2.9), and the DrawingML that says the same.
//!
//! Each level of formatting holds only what it sets. What a text looks like is its own formatting
//! over its master's, and what's written is only where that differs from what the converted file's
//! own masters already give it.

use std::fmt::Write;

use super::color::Color;
use super::records::{records, Bytes};
use super::xml::{emu, escape};

/// A struct whose every field is something that may or may not be set.
macro_rules! settings {
    ($(#[$doc:meta])* $name:ident { $($(#[$fdoc:meta])* $field:ident: $type:ty,)* }) => {
        $(#[$doc])*
        #[derive(Clone, Debug, Default, PartialEq)]
        pub struct $name { $($(#[$fdoc])* pub $field: Option<$type>,)* }

        impl $name {
            pub const NONE: $name = $name { $($field: None,)* };

            /// These settings, and `base`'s where there are none.
            pub fn over(&self, base: &$name) -> $name {
                $name { $($field: self.$field.clone().or_else(|| base.$field.clone()),)* }
            }
        }
    };
}

settings! {
    /// Characters (`TextCFException`). Fonts are indexes into the file's list.
    Chars {
        bold: bool,
        italic: bool,
        underline: bool,
        shadow: bool,
        emboss: bool,
        font: u16,
        east_asian: u16,
        ansi: u16,
        symbol: u16,
        size: u16,
        color: Color,
        /// Raised (or lowered) by a percentage of the size.
        position: i16,
        /// Which of the newer settings kept elsewhere apply to this run ([`Extras`]).
        extra: u16,
    }
}

settings! {
    /// Paragraphs (`TextPFException`). Lengths are in master units, 576 to an inch.
    Para {
        bullet: bool,
        bullet_has_font: bool,
        bullet_has_color: bool,
        bullet_has_size: bool,
        bullet_char: u16,
        bullet_font: u16,
        bullet_size: i16,
        bullet_color: Color,
        /// A picture for a bullet, by its index.
        bullet_picture: u16,
        /// Whether paragraphs are numbered, and how: the scheme and the first number.
        numbered: bool,
        number: (u16, i16),
        align: u16,
        line: i16,
        before: i16,
        after: i16,
        margin: i16,
        /// Where the first line starts, from the same edge as `margin`.
        indent: i16,
        tab_size: i16,
        tabs: Vec<(i16, u16)>,
        font_align: u16,
        word_wrap: bool,
        hanging: bool,
        rtl: bool,
    }
}

impl Chars {
    pub fn read(b: &mut Bytes) -> Option<Chars> {
        let mask = b.u32()?;
        let has = |bit: u32| mask & (1 << bit) != 0;
        let mut c = Chars::default();
        if mask & 0xFFFF != 0 {
            let flags = b.u16()?;
            let flag = |bit: u32| has(bit).then_some(flags & (1 << bit) != 0);
            (c.bold, c.italic, c.underline, c.shadow, c.emboss) = (flag(0), flag(1), flag(2), flag(4), flag(9));
            c.extra = (mask & 0x3C00 != 0).then_some(flags >> 10 & 15);
        }
        let mut word = |bit: u32| if has(bit) { b.u16().map(Some) } else { Some(None) };
        // 0xFFFF is no font.
        let mut font = |bit: u32| word(bit).map(|f| f.filter(|&f| f != 0xFFFF));
        c.font = font(16)?;
        c.east_asian = font(21)?;
        c.ansi = font(22)?;
        c.symbol = font(23)?;
        c.size = word(17)?.filter(|s| (1..=4000).contains(s));
        if has(18) {
            c.color = Color::of_text(b.u32()?);
        }
        if has(19) {
            c.position = Some(b.i16()?.clamp(-100, 100));
        }
        Some(c)
    }

    /// The newer settings' own copy of the structure (`TextCFException9`), which holds nothing used here.
    fn skip_9(b: &mut Bytes) -> Option<()> {
        (b.u32()? & 1 << 20 != 0).then(|| b.u32());
        Some(())
    }
}

impl Para {
    pub fn read(b: &mut Bytes) -> Option<Para> {
        let mask = b.u32()?;
        let has = |bit: u32| mask & (1 << bit) != 0;
        let mut p = Para::default();
        if mask & 0xF != 0 {
            let flags = b.u16()?;
            let flag = |bit: u32| has(bit).then_some(flags & (1 << bit) != 0);
            (p.bullet, p.bullet_has_font, p.bullet_has_color, p.bullet_has_size) = (flag(0), flag(1), flag(2), flag(3));
        }
        let mut word = |bit: u32| if has(bit) { b.u16().map(Some) } else { Some(None) };
        p.bullet_char = word(7)?;
        p.bullet_font = word(4)?;
        p.bullet_size = word(6)?.map(|v| v as i16);
        if has(5) {
            p.bullet_color = Color::of_text(b.u32()?);
        }
        let mut word = |bit: u32| if has(bit) { b.u16().map(Some) } else { Some(None) };
        let signed = |v: Option<u16>| v.map(|v| v as i16);
        p.align = word(11)?;
        p.line = signed(word(12)?);
        p.before = signed(word(13)?);
        p.after = signed(word(14)?);
        p.margin = signed(word(8)?);
        p.indent = signed(word(10)?);
        p.tab_size = signed(word(15)?);
        if has(20) {
            p.tabs = Some(tab_stops(b)?);
        }
        let mut word = |bit: u32| if has(bit) { b.u16().map(Some) } else { Some(None) };
        p.font_align = word(16)?;
        if mask & 0xE_0000 != 0 {
            let flags = b.u16()?;
            p.word_wrap = has(18).then_some(flags & 2 != 0);
            p.hanging = has(19).then_some(flags & 4 != 0);
        }
        if has(21) {
            p.rtl = Some(b.u16()? == 1);
        }
        Some(p)
    }

    /// Numbering and picture bullets, which PowerPoint 2000 added (`TextPFException9`).
    fn read_9(b: &mut Bytes) -> Option<Para> {
        let mask = b.u32()?;
        let has = |bit: u32| mask & (1 << bit) != 0;
        Some(Para {
            bullet_picture: if has(23) { Some(b.u16()?) } else { None }.filter(|&n| n != 0xFFFF),
            numbered: if has(25) { Some(b.u16()? != 0) } else { None },
            number: if has(24) { Some((b.u16()?, b.i16()?)) } else { None },
            ..Para::default()
        })
    }
}

fn tab_stops(b: &mut Bytes) -> Option<Vec<(i16, u16)>> {
    let n = b.u16()? as usize;
    // PowerPoint allows 32 to a paragraph.
    let stops = b.take(n * 4)?.as_chunks::<4>().0.iter().take(64);
    Some(stops.map(|s| (i16::from_le_bytes([s[0], s[1]]), u16::from_le_bytes([s[2], s[3]]))).collect())
}

/// The formatting of a text's five outline levels.
pub type Levels = [(Para, Chars); 5];

/// Reads a master's style for one type of text (`TextMasterStyleAtom`), from the outermost level in:
/// each level has what it sets, and what the levels outside it do.
pub fn master_style(data: &[u8], kind: u16, below: &Levels) -> Levels {
    let mut out = below.clone();
    let mut b = Bytes(data);
    let count = b.u16().unwrap_or(0).min(5);
    let mut own = (Para::default(), Chars::default());
    for at in 0..5 {
        let read = (at < count).then(|| {
            if kind >= 5 {
                b.u16()?;
            }
            Some((Para::read(&mut b)?, Chars::read(&mut b)?))
        });
        if let Some((para, chars)) = read.flatten() {
            own = (para.over(&own.0), chars.over(&own.1));
        }
        let level = &mut out[at as usize];
        *level = (own.0.over(&level.0), own.1.over(&level.1));
    }
    out
}

/// Adds the numbering a master sets for one type of text (`TextMasterStyle9Atom`) to its style.
pub fn master_style_9(data: &[u8], kind: u16, levels: &mut Levels) {
    let mut b = Bytes(data);
    let count = b.u16().unwrap_or(0).min(5);
    for level in levels.iter_mut().take(count as usize) {
        if kind >= 5 && b.u16().is_none() {
            return;
        }
        let Some(para) = Para::read_9(&mut b) else { return };
        level.0 = para.over(&level.0);
        if Chars::skip_9(&mut b).is_none() {
            return;
        }
    }
}

/// A text's own ruler: its tabs, and each level's margins (`TextRuler`).
pub fn ruler(data: &[u8]) -> Option<[Para; 5]> {
    let mut b = Bytes(data);
    let mask = b.u32()?;
    let has = |bit: usize| mask & (1 << bit) != 0;
    if has(1) {
        b.u16()?;
    }
    let tab_size = if has(0) { Some(b.i16()?) } else { None };
    let tabs = if has(2) { Some(tab_stops(&mut b)?) } else { None };
    let mut out: [Para; 5] = Default::default();
    for (i, level) in out.iter_mut().enumerate() {
        (level.tab_size, level.tabs) = (tab_size, tabs.clone());
        level.margin = if has(3 + i) { Some(b.i16()?) } else { None };
        level.indent = if has(8 + i) { Some(b.i16()?) } else { None };
    }
    Some(out)
}

/// The formatting of a text's runs: how many characters each covers, and for paragraphs the level.
#[derive(Default)]
pub struct Runs {
    pub paras: Vec<(u32, u16, Para)>,
    pub chars: Vec<(u32, Chars)>,
}

/// Reads a text's runs (`StyleTextPropAtom`), up to anything it can't read. `len` is the text's
/// length, which the runs cover with one more for the mark at its end.
pub fn runs(data: &[u8], len: usize) -> Runs {
    let mut out = Runs::default();
    let mut b = Bytes(data);
    let mut covered = 0;
    while covered <= len {
        let mut read = || Some((b.u32()?, b.u16()?.min(4), Para::read(&mut b)?));
        let Some(run) = read() else { return out };
        covered = covered.saturating_add(run.0 as usize);
        out.paras.push(run);
    }
    covered = 0;
    while covered <= len {
        let mut read = || Some((b.u32()?, Chars::read(&mut b)?));
        let Some(run) = read() else { return out };
        covered = covered.saturating_add(run.0 as usize);
        out.chars.push(run);
    }
    out
}

/// A text's newer paragraph settings (`StyleTextProp9Atom`), in the order its runs use them.
pub struct Extras(Vec<Para>);

impl Extras {
    pub fn read(data: &[u8]) -> Extras {
        let mut b = Bytes(data);
        let mut out = Vec::new();
        while let Some(para) = Para::read_9(&mut b) {
            out.push(para);
            if Chars::skip_9(&mut b).is_none() || skip_language(&mut b).is_none() {
                break;
            }
        }
        Extras(out)
    }

    /// For each run, the settings it uses. A run names them by the last four bits of their index, and
    /// runs next to each other with the same bits share one.
    pub fn of_runs(&self, runs: &[(u32, Chars)]) -> Vec<Option<&Para>> {
        let mut next = 0;
        let mut last = None;
        runs.iter()
            .map(|(_, chars)| {
                let bits = chars.extra.unwrap_or(0) as usize;
                if last.is_none_or(|(seen, _)| seen != bits) {
                    let at = next + (bits + 16 - next % 16) % 16;
                    next = at + 1;
                    last = Some((bits, at));
                }
                last.and_then(|(_, at)| self.0.get(at))
            })
            .collect()
    }
}

/// Reads a run's language (`TextSIException`): the one its text is in, if it says.
fn language(b: &mut Bytes) -> Option<Option<u16>> {
    let mask = b.u32()?;
    let has = |bit: u32| mask & (1 << bit) != 0;
    if has(0) {
        b.u16()?;
    }
    let (lang, other) = (if has(1) { b.u16()? } else { 0 }, if has(2) { b.u16()? } else { 0 });
    if has(6) {
        b.u16()?;
    }
    if has(5) {
        b.u32()?;
    }
    if has(9) {
        let n = b.u32()? as usize;
        b.take(n.checked_mul(4)?)?;
    }
    // 0 is no language, and 0x400 the reader's own.
    Some([lang, other].into_iter().find(|&l| l != 0 && l != 0x400))
}

fn skip_language(b: &mut Bytes) -> Option<()> {
    language(b).map(|_| ())
}

/// The languages of a text's runs (`TextSpecialInfoAtom`).
pub fn languages(data: &[u8]) -> Vec<(u32, Option<u16>)> {
    let mut b = Bytes(data);
    let mut out: Vec<(u32, Option<u16>)> = Vec::new();
    while let Some((len, language)) = b.u32().and_then(|len| Some((len, language(&mut b)?))) {
        match out.last_mut() {
            // Two that differ only in their spelling.
            Some(last) if last.1 == language => last.0 = last.0.saturating_add(len),
            _ => out.push((len, language)),
        }
    }
    out
}

pub fn default_language(data: &[u8]) -> Option<u16> {
    language(&mut Bytes(data)).flatten()
}

/// Windows' number for a language as a tag. Only those with decks in them: others have none.
pub fn language_tag(id: u16) -> Option<&'static str> {
    Some(match id {
        0x0401 => "ar-SA",
        0x0402 => "bg-BG",
        0x0403 => "ca-ES",
        0x0404 => "zh-TW",
        0x0405 => "cs-CZ",
        0x0406 => "da-DK",
        0x0407 => "de-DE",
        0x0408 => "el-GR",
        0x0409 => "en-US",
        0x040A | 0x0C0A => "es-ES",
        0x040B => "fi-FI",
        0x040C => "fr-FR",
        0x040D => "he-IL",
        0x040E => "hu-HU",
        0x040F => "is-IS",
        0x0410 => "it-IT",
        0x0411 => "ja-JP",
        0x0412 => "ko-KR",
        0x0413 => "nl-NL",
        0x0414 => "nb-NO",
        0x0415 => "pl-PL",
        0x0416 => "pt-BR",
        0x0418 => "ro-RO",
        0x0419 => "ru-RU",
        0x041A => "hr-HR",
        0x041B => "sk-SK",
        0x041C => "sq-AL",
        0x041D => "sv-SE",
        0x041E => "th-TH",
        0x041F => "tr-TR",
        0x0420 => "ur-PK",
        0x0421 => "id-ID",
        0x0422 => "uk-UA",
        0x0423 => "be-BY",
        0x0424 => "sl-SI",
        0x0425 => "et-EE",
        0x0426 => "lv-LV",
        0x0427 => "lt-LT",
        0x0429 => "fa-IR",
        0x042A => "vi-VN",
        0x042D => "eu-ES",
        0x0436 => "af-ZA",
        0x0439 => "hi-IN",
        0x043E => "ms-MY",
        0x0456 => "gl-ES",
        0x0801 => "ar-IQ",
        0x0804 => "zh-CN",
        0x0807 => "de-CH",
        0x0809 => "en-GB",
        0x080A => "es-MX",
        0x080C => "fr-BE",
        0x0813 => "nl-BE",
        0x0814 => "nn-NO",
        0x0816 => "pt-PT",
        0x0C01 => "ar-EG",
        0x0C04 => "zh-HK",
        0x0C07 => "de-AT",
        0x0C09 => "en-AU",
        0x0C0C => "fr-CA",
        0x1009 => "en-CA",
        0x100C => "fr-CH",
        0x1409 => "en-NZ",
        0x1809 => "en-IE",
        0x1C09 => "en-ZA",
        _ => return None,
    })
}

#[derive(Default)]
pub struct Fonts(Vec<Font>);

pub struct Font {
    name: String,
    charset: u8,
    pitch: u8,
}

impl Fonts {
    pub fn read(collection: &[u8]) -> Fonts {
        let mut fonts = Fonts::default();
        for r in records(collection).filter(|r| r.kind == super::records::kind::FONT) {
            let name = super::records::utf16(r.data.get(..64).unwrap_or(r.data));
            let of = |at: usize| r.data.get(at).copied().unwrap_or(0);
            // An entry's instance is its index. They're in order.
            let at = r.instance as usize;
            if at <= 4096 && at >= fonts.0.len() {
                fonts.0.resize_with(at + 1, || Font { name: String::new(), charset: 0, pitch: 0 });
                fonts.0[at] = Font { name, charset: of(64), pitch: of(67) };
            }
        }
        fonts
    }

    pub fn name(&self, index: Option<u16>) -> Option<&str> {
        self.get(index).map(|f| f.name.as_str())
    }

    /// Whether a font's letters are pictures (Symbol, Wingdings).
    pub fn is_symbol(&self, index: Option<u16>) -> bool {
        self.get(index).is_some_and(|f| f.charset == 2)
    }

    fn get(&self, index: Option<u16>) -> Option<&Font> {
        self.0.get(index? as usize).filter(|f| !f.name.is_empty())
    }

    fn write(&self, out: &mut String, tag: &str, index: Option<u16>) {
        if let Some(f) = self.get(index) {
            let _ = write!(out, "<a:{tag} typeface=\"{}\"", escape(&f.name));
            // The spacing in the lower half, up to 2, and the family in the upper, up to 5.
            if f.pitch != 0 && f.pitch & 0xF <= 2 && f.pitch >> 4 <= 5 {
                let _ = write!(out, " pitchFamily=\"{}\"", f.pitch);
            }
            // 0 is Western, and 1 is none in particular.
            if f.charset > 1 {
                let _ = write!(out, " charset=\"{}\"", f.charset as i8);
            }
            out.push_str("/>");
        }
    }
}

/// `a:rPr` and its like: `tag` with what `now` sets that `base` doesn't. `inner` is what goes last
/// inside it (a link).
pub fn write_chars(out: &mut String, fonts: &Fonts, tag: &str, lang: Option<&str>, now: &Chars, base: &Chars, inner: &str) {
    fn new<'a, T: PartialEq>(a: &'a Option<T>, b: &Option<T>) -> Option<&'a T> {
        a.as_ref().filter(|_| a != b)
    }
    let _ = write!(out, "<a:{tag}");
    if let Some(lang) = lang {
        let _ = write!(out, " lang=\"{lang}\"");
    }
    if let Some(v) = new(&now.size, &base.size) {
        let _ = write!(out, " sz=\"{}\"", *v as u32 * 100);
    }
    for (name, v) in [("b", new(&now.bold, &base.bold)), ("i", new(&now.italic, &base.italic))] {
        if let Some(&v) = v {
            let _ = write!(out, " {name}=\"{}\"", v as u8);
        }
    }
    if let Some(&v) = new(&now.underline, &base.underline) {
        out.push_str(if v { " u=\"sng\"" } else { " u=\"none\"" });
    }
    if let Some(v) = new(&now.position, &base.position) {
        let _ = write!(out, " baseline=\"{}\"", *v as i32 * 1000);
    }
    let start = out.len();
    out.push('>');
    if let Some(v) = new(&now.color, &base.color) {
        v.write_fill(out);
    }
    if let Some(&v) = new(&now.shadow, &base.shadow) {
        // The shadow PowerPoint gives letters.
        out.push_str(if v {
            r#"<a:effectLst><a:outerShdw blurRad="38100" dist="38100" dir="2700000" algn="tl"><a:srgbClr val="000000"><a:alpha val="43137"/></a:srgbClr></a:outerShdw></a:effectLst>"#
        } else {
            "<a:effectLst/>"
        });
    }
    // The font Latin letters are in, and the one for the rest where the file doesn't name another.
    let latin = |c: &Chars| c.ansi.or(c.font);
    if new(&now.font, &base.font).is_some() || new(&now.ansi, &base.ansi).is_some() || new(&now.east_asian, &base.east_asian).is_some() {
        fonts.write(out, "latin", latin(now));
        fonts.write(out, "ea", now.east_asian.or(now.font));
        fonts.write(out, "cs", now.font);
    }
    if new(&now.symbol, &base.symbol).is_some() && fonts.is_symbol(now.symbol) {
        fonts.write(out, "sym", now.symbol);
    }
    out.push_str(inner);
    if out.len() == start + 1 {
        out.pop();
        out.push_str("/>");
    } else {
        let _ = write!(out, "</a:{tag}>");
    }
}

/// The paragraph settings `now` has that `base` doesn't: what goes in `a:pPr`'s tag, and inside it.
pub fn para_xml(fonts: &Fonts, now: &Para, base: &Para, picture: &mut dyn FnMut(u16) -> Option<String>) -> (String, String) {
    let (mut attrs, mut inner) = (String::new(), String::new());
    if now.margin != base.margin || now.indent != base.indent {
        // DrawingML counts the first line from the margin. It takes no negative margin.
        let most = 51_206_400;
        let margin = now.margin.unwrap_or(0).max(0) as i32;
        let indent = emu(now.indent.unwrap_or(0) as i32 - margin).clamp(-most, most);
        let _ = write!(attrs, " marL=\"{}\" indent=\"{indent}\"", emu(margin).min(most));
    }
    if let Some(v) = now.align.filter(|_| now.align != base.align) {
        let _ = write!(attrs, " algn=\"{}\"", ["l", "ctr", "r", "just", "dist", "thaiDist", "justLow"].get(v as usize).unwrap_or(&"l"));
    }
    if let Some(v) = now.tab_size.filter(|v| now.tab_size != base.tab_size && *v > 0) {
        let _ = write!(attrs, " defTabSz=\"{}\"", emu(v as i32));
    }
    if let Some(v) = now.rtl.filter(|_| now.rtl != base.rtl) {
        let _ = write!(attrs, " rtl=\"{}\"", v as u8);
    }
    if let Some(v) = now.word_wrap.filter(|_| now.word_wrap != base.word_wrap) {
        let _ = write!(attrs, " eaLnBrk=\"{}\"", v as u8);
    }
    if let Some(v) = now.font_align.filter(|_| now.font_align != base.font_align) {
        let _ = write!(attrs, " fontAlgn=\"{}\"", ["base", "t", "ctr", "b"].get(v as usize).unwrap_or(&"base"));
    }
    if let Some(v) = now.hanging.filter(|_| now.hanging != base.hanging) {
        let _ = write!(attrs, " hangingPunct=\"{}\"", v as u8);
    }
    for (tag, now, base) in [("lnSpc", now.line, base.line), ("spcBef", now.before, base.before), ("spcAft", now.after, base.after)] {
        match now.filter(|_| now != base) {
            // A share of a line, or a length in master units: 576 to an inch, so 8 to a point.
            Some(v @ 0..) => _ = write!(inner, "<a:{tag}><a:spcPct val=\"{}\"/></a:{tag}>", v.min(13_200) as i32 * 1000),
            Some(v) => _ = write!(inner, "<a:{tag}><a:spcPts val=\"{}\"/></a:{tag}>", (((v as i32).abs() * 25 + 1) / 2).min(158_400)),
            None => {}
        }
    }
    bullet_xml(&mut inner, fonts, now, base, picture);
    if let Some(tabs) = now.tabs.as_ref().filter(|_| now.tabs != base.tabs) {
        inner.push_str("<a:tabLst>");
        for (at, kind) in tabs {
            let _ = write!(
                inner,
                "<a:tab pos=\"{}\" algn=\"{}\"/>",
                emu(*at as i32),
                ["l", "ctr", "r", "dec"].get(*kind as usize).unwrap_or(&"l")
            );
        }
        inner.push_str("</a:tabLst>");
    }
    (attrs, inner)
}

const SCHEMES: [&str; 41] = [
    "alphaLcPeriod",
    "alphaUcPeriod",
    "arabicParenR",
    "arabicPeriod",
    "romanLcParenBoth",
    "romanLcParenR",
    "romanLcPeriod",
    "romanUcPeriod",
    "alphaLcParenBoth",
    "alphaLcParenR",
    "alphaUcParenBoth",
    "alphaUcParenR",
    "arabicParenBoth",
    "arabicPlain",
    "romanUcParenBoth",
    "romanUcParenR",
    "ea1ChsPlain",
    "ea1ChsPeriod",
    "circleNumDbPlain",
    "circleNumWdWhitePlain",
    "circleNumWdBlackPlain",
    "ea1ChtPlain",
    "ea1ChtPeriod",
    "arabic1Minus",
    "arabic2Minus",
    "hebrew2Minus",
    "ea1JpnKorPlain",
    "ea1JpnKorPeriod",
    "arabicDbPlain",
    "arabicDbPeriod",
    "thaiAlphaPeriod",
    "thaiAlphaParenR",
    "thaiAlphaParenBoth",
    "thaiNumPeriod",
    "thaiNumParenR",
    "thaiNumParenBoth",
    "hindiAlphaPeriod",
    "hindiNumPeriod",
    "ea1JpnChsDbPeriod",
    "hindiNumParenR",
    "hindiAlpha1Period",
];

fn bullet_xml(out: &mut String, fonts: &Fonts, now: &Para, base: &Para, picture: &mut dyn FnMut(u16) -> Option<String>) {
    let on = |p: &Para| p.bullet == Some(true);
    if !on(now) {
        if on(base) {
            out.push_str("<a:buNone/>");
        }
        return;
    }
    // A bullet's color, size and font count only while a flag says so; else they're the text's.
    let color = |p: &Para| p.bullet_color.filter(|_| on(p) && p.bullet_has_color == Some(true));
    if color(now) != color(base) {
        match color(now) {
            Some(c) => {
                out.push_str("<a:buClr>");
                c.write(out, None);
                out.push_str("</a:buClr>");
            }
            None => out.push_str("<a:buClrTx/>"),
        }
    }
    let size = |p: &Para| p.bullet_size.filter(|_| on(p) && p.bullet_has_size == Some(true));
    if size(now) != size(base) {
        match size(now) {
            Some(v @ 25..=400) => _ = write!(out, "<a:buSzPct val=\"{}\"/>", v as i32 * 1000),
            Some(v @ -4000..=-1) => _ = write!(out, "<a:buSzPts val=\"{}\"/>", v as i32 * -100),
            _ => out.push_str("<a:buSzTx/>"),
        }
    }
    let font = |p: &Para| p.bullet_font.filter(|_| on(p) && p.bullet_has_font == Some(true));
    if font(now) != font(base) {
        match font(now) {
            Some(f) => fonts.write(out, "buFont", Some(f)),
            None => out.push_str("<a:buFontTx/>"),
        }
    }
    let mark = |p: &Para| (on(p), p.bullet_char, p.bullet_picture, p.numbered == Some(true), p.number);
    if mark(now) == mark(base) {
        return;
    }
    if let Some(id) = now.bullet_picture.and_then(picture) {
        let _ = write!(out, "<a:buBlip><a:blip r:embed=\"{id}\"/></a:buBlip>");
    } else if now.numbered == Some(true) {
        let (scheme, start) = now.number.unwrap_or((3, 1));
        let _ = write!(out, "<a:buAutoNum type=\"{}\"", SCHEMES.get(scheme as usize).unwrap_or(&"arabicPeriod"));
        if start > 1 {
            let _ = write!(out, " startAt=\"{start}\"");
        }
        out.push_str("/>");
    } else {
        // Symbol fonts keep their characters at U+F000 on, and DrawingML names them without that.
        let c = now.bullet_char.filter(|&c| c >= 0x20).unwrap_or(0x2022) as u32;
        let c = if (0xF020..=0xF0FF).contains(&c) { c - 0xF000 } else { c };
        let c = char::from_u32(c).unwrap_or('\u{2022}').to_string();
        let _ = write!(out, "<a:buChar char=\"{}\"/>", escape(&c));
    }
}

/// `a:lvl1pPr` and on: what each of `now`'s levels sets that `base`'s doesn't.
pub fn write_levels(
    out: &mut String,
    fonts: &Fonts,
    now: &Levels,
    base: &Levels,
    count: usize,
    picture: &mut dyn FnMut(u16) -> Option<String>,
) {
    for i in 0..count {
        // Files have five levels, and DrawingML nine.
        let (n, b) = (&now[i.min(4)], &base[i.min(4)]);
        if n == b {
            continue;
        }
        let (attrs, inner) = para_xml(fonts, &n.0, &b.0, picture);
        let _ = write!(out, "<a:lvl{}pPr{attrs}>{inner}", i + 1);
        write_chars(out, fonts, "defRPr", None, &n.1, &b.1, "");
        let _ = write!(out, "</a:lvl{}pPr>", i + 1);
    }
}
