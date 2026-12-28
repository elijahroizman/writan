//! Lists (`word/numbering.xml`): what list a paragraph is in, what its label says ("1.",
//! "a)", "•"), and making new bulleted and numbered lists.
//!
//! A paragraph's `w:numPr` (or its style's) names a `w:num`, which points at an abstract list
//! definition with nine levels: each level's number format, label text (`%1.%2.`), start value
//! and indent.

use std::collections::HashMap;

use office_core::formats::docx::val;
use office_core::symbols;
use office_core::xml::{ns, Element, Node, XmlDoc};
use serde::{Deserialize, Serialize};

/// On a paragraph's level: it's deleted, with tracking on, so the ones after it are counted without it.
pub(crate) const GONE: u8 = 0x80;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Level {
    /// `decimal`, `lowerLetter`, `upperLetter`, `lowerRoman`, `upperRoman`, `bullet`, `none`…
    pub format: String,
    /// The label, with `%1`…`%9` for each level's number: `%1.%2.`, or the bullet character.
    pub text: String,
    pub start: u32,
    /// The zero-based level that restarts this one. None means never restart.
    pub restart: Option<u8>,
    pub paragraph_style: Option<String>,
    /// Numbered in a custom format, which the labels here only come near.
    #[serde(default)]
    pub near: bool,
    /// Every number in the label in digits, whatever its level's own format (`w:isLgl`): 1.01 under
    /// Article I.
    #[serde(default)]
    pub legal: bool,
    /// What comes between the number and the text: a tab, a space or nothing (`w:suff`).
    #[serde(default)]
    pub after: Option<char>,
    /// The picture that's the bullet, by its `w:numPicBulletId`.
    #[serde(default)]
    pub picture: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Numbering {
    /// Abstract list definitions by their `w:abstractNumId`.
    pub abstracts: HashMap<String, Vec<Level>>,
    /// `w:num`s: their abstract definition and any levels that start elsewhere.
    pub nums: HashMap<String, (String, HashMap<u8, u32>)>,
    /// Fully resolved levels for each numbering instance, including full level overrides.
    pub instances: HashMap<String, Vec<Level>>,
}

impl Numbering {
    pub fn parse(doc: &XmlDoc) -> Numbering {
        let mut n = Numbering::default();
        for a in doc.root.children_named(ns::W, "abstractNum") {
            let Some(id) = a.attr_ns(ns::W, "abstractNumId") else { continue };
            let mut levels: Vec<Level> = (0..9).map(default_level).collect();
            for l in definition(&doc.root, a).children_named(ns::W, "lvl") {
                let Some(i) = l.attr_ns(ns::W, "ilvl").and_then(|v| v.parse::<usize>().ok()).filter(|i| *i < 9) else { continue };
                levels[i] = read_level(l, i as u8);
            }
            n.abstracts.insert(id.to_string(), levels);
        }
        for num in doc.root.children_named(ns::W, "num") {
            let (Some(id), Some(abs)) = (num.attr_ns(ns::W, "numId"), num.child(ns::W, "abstractNumId").and_then(val)) else { continue };
            let mut overrides = HashMap::new();
            let mut levels = n.abstracts.get(abs).cloned().unwrap_or_else(|| (0..9).map(default_level).collect());
            for o in num.children_named(ns::W, "lvlOverride") {
                let Some(i) = o.attr_ns(ns::W, "ilvl").and_then(|v| v.parse::<u8>().ok()).filter(|i| *i < 9) else { continue };
                if let Some(l) = o.child(ns::W, "lvl") {
                    levels[i as usize] = read_level(l, i);
                }
                if let Some(start) = o.child(ns::W, "startOverride").and_then(val).and_then(|v| v.parse().ok()) {
                    overrides.insert(i, start);
                    levels[i as usize].start = start;
                }
            }
            n.instances.insert(id.to_string(), levels);
            n.nums.insert(id.to_string(), (abs.to_string(), overrides));
        }
        n
    }

    pub fn levels(&self, num_id: &str) -> Option<&[Level]> {
        self.instances.get(num_id).map(Vec::as_slice).or_else(|| {
            let (abs, _) = self.nums.get(num_id)?;
            self.abstracts.get(abs).map(Vec::as_slice)
        })
    }

    /// Labels for paragraphs in document order: `(num_id, level)` for each one that's in a
    /// list, `None` for each that isn't. Counting runs through the whole document, as Word's
    /// does; `numId` 0 means "not in a list".
    pub fn labels(&self, paragraphs: impl IntoIterator<Item = Option<(String, u8)>>) -> Vec<Option<String>> {
        let mut out = Vec::new();
        self.count(&mut paragraphs.into_iter(), &mut |place| {
            out.push(place.map(|(_, _, levels, level, counts, _)| label(levels, level, counts)));
        });
        out
    }

    /// Where each paragraph stands in its list, counted as [`Numbering::labels`] counts.
    pub fn places(&self, paragraphs: impl IntoIterator<Item = Option<(String, u8)>>) -> Vec<Option<Place>> {
        let mut out = Vec::new();
        self.count(&mut paragraphs.into_iter(), &mut |place| {
            let own = |(num, list, _, level, counts, under): Counted| Place {
                num: num.into(),
                list: list.into(),
                level,
                counts: *counts,
                under: *under,
            };
            out.push(place.map(own));
        });
        out
    }

    /// A paragraph's number in its parts, each with its level: its own label, after the labels of
    /// the levels it's in that its own doesn't name. Clause (a) of 6.1 has "6.1" and "(a)". A level nothing
    /// is at between them is left out.
    /// `None` when one of them has a kind of number that isn't worked out here.
    pub fn parts(&self, place: &Place) -> Option<Vec<(usize, String)>> {
        let levels = self.levels(&place.num)?;
        let known = |l: usize| {
            let named = |k: usize| k == l || levels[l].text.contains(&format!("%{}", k + 1));
            !levels[l].near && (0..=l).all(|k| !named(k) || writes(place.counts[k], shown_format(&levels[l], &levels[k])))
        };
        let mut out = Vec::new();
        let mut level = place.level;
        loop {
            let used = place.under[level].is_some();
            if used && !known(level) {
                return None;
            }
            if used && levels[level].format != "bullet" {
                out.insert(0, (level, label(levels, level, &place.counts)));
            }
            let named = (0..level).find(|l| used && levels[level].text.contains(&format!("%{}", l + 1))).unwrap_or(level);
            if named == 0 {
                return Some(out);
            }
            level = named - 1;
        }
    }

    /// Counts through the document's paragraphs, telling `f` of each its list, level and the
    /// numbers of that level and those above it.
    fn count(&self, paragraphs: &mut dyn Iterator<Item = Option<(String, u8)>>, f: &mut dyn FnMut(Option<Counted>)) {
        // Counters by abstract definition, since lists sharing one count together.
        let mut counters: HashMap<String, [Option<u32>; 9]> = HashMap::new();
        let mut started: HashMap<String, bool> = HashMap::new();
        // The last paragraph at each level of each.
        let mut last: HashMap<String, [Option<usize>; 9]> = HashMap::new();
        for (nth, p) in paragraphs.enumerate() {
            let Some((num, level)) = p.filter(|(n, _)| n != "0") else {
                f(None);
                continue;
            };
            let Some((abs, overrides)) = self.nums.get(&num) else {
                f(None);
                continue;
            };
            let Some(levels) = self.levels(&num) else {
                f(None);
                continue;
            };
            let gone = level & GONE != 0;
            let level = ((level & !GONE) as usize).min(8);
            let before = gone.then(|| (counters.get(abs).copied(), last.get(abs).copied(), started.contains_key(&num)));
            let first_use = !started.insert(num.clone(), true).unwrap_or(false);
            let c = counters.entry(abs.clone()).or_insert([None; 9]);
            // A num with start overrides starts those levels again the first time it's used. The
            // levels above this paragraph's are at their start already.
            if first_use {
                for (l, start) in overrides {
                    if (*l as usize) < 9 {
                        c[*l as usize] = ((*l as usize) < level).then_some(*start);
                    }
                }
            }
            let start = |l: usize| overrides.get(&(l as u8)).copied().unwrap_or(levels[l].start);
            c[level] = Some(c[level].map(|n| n.saturating_add(1)).unwrap_or(start(level)));
            // A level above that nothing is at has had its first number all the same: the next there is 1.02.
            for (l, counter) in c.iter_mut().enumerate().take(level) {
                counter.get_or_insert(start(l));
            }
            let under = last.entry(abs.clone()).or_default();
            under[level] = Some(nth);
            under[level + 1..].fill(None);
            for (l, counter) in c.iter_mut().enumerate().skip(level + 1) {
                if levels[l].restart.is_some_and(|restart| level as u8 <= restart) {
                    *counter = None;
                }
            }
            let mut counts = [0; 9];
            for l in 0..=level {
                counts[l] = c[l].unwrap_or(start(l));
            }
            f(Some((&num, abs, levels, level, &counts, under)));
            if let Some((counts, under, used)) = before {
                counters.insert(abs.clone(), counts.unwrap_or_default());
                last.insert(abs.clone(), under.unwrap_or_default());
                if !used {
                    started.remove(&num);
                }
            }
        }
    }
}

/// The definition whose levels `list`, a `w:abstractNum`, uses: its own, or the one of the list
/// style it names (`w:numStyleLink`), which says so with `w:styleLink`.
pub(crate) fn definition<'a>(root: &'a Element, list: &'a Element) -> &'a Element {
    let Some(style) = list.child(ns::W, "numStyleLink").and_then(val) else { return list };
    let defines = |a: &&Element| a.child(ns::W, "styleLink").and_then(val) == Some(style);
    root.children_named(ns::W, "abstractNum").find(defines).unwrap_or(list)
}

type Counted<'a> = (&'a str, &'a str, &'a [Level], usize, &'a [u32; 9], &'a [Option<usize>; 9]);

/// The number formats [`format_number`] writes as Word does. It gives `custom` ones as decimals.
pub(crate) const FORMATS: [&str; 62] = [
    "decimal",
    "lowerLetter",
    "upperLetter",
    "lowerRoman",
    "upperRoman",
    "decimalZero",
    "ordinal",
    "cardinalText",
    "ordinalText",
    "hex",
    "ideographTraditional",
    "ideographZodiac",
    "ideographZodiacTraditional",
    "hebrew2",
    "none",
    "bullet",
    "decimalEnclosedCircle",
    "decimalEnclosedCircleChinese",
    "decimalEnclosedParen",
    "decimalEnclosedFullstop",
    "ideographEnclosedCircle",
    "decimalFullWidth",
    "decimalFullWidth2",
    "decimalHalfWidth",
    "numberInDash",
    "ideographDigital",
    "chineseCounting",
    "chineseCountingThousand",
    "chineseLegalSimplified",
    "ideographLegalTraditional",
    "taiwaneseCounting",
    "taiwaneseCountingThousand",
    "taiwaneseDigital",
    "japaneseCounting",
    "japaneseLegal",
    "japaneseDigitalTenThousand",
    "koreanDigital",
    "koreanCounting",
    "koreanLegal",
    "aiueo",
    "aiueoFullWidth",
    "iroha",
    "irohaFullWidth",
    "ganada",
    "chosung",
    "arabicAlpha",
    "arabicAbjad",
    "hindiNumbers",
    "hebrew1",
    "chicago",
    "russianLower",
    "russianUpper",
    "thaiNumbers",
    "thaiCounting",
    "hindiVowels",
    "hindiConsonants",
    "hindiCounting",
    "thaiLetters",
    "vietnameseCounting",
    "koreanDigital2",
    "bahtText",
    "dollarText",
];

/// Where a paragraph stands in its list.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub num: String,
    /// The abstract definition, which lists that count together share.
    pub list: String,
    pub level: usize,
    /// Its number at each level down to its own.
    pub counts: [u32; 9],
    /// The paragraph it's under at each level down to its own, which is itself, by which one of them all it is.
    /// `None` for a level nothing is at.
    pub under: [Option<usize>; 9],
}

fn label(levels: &[Level], level: usize, counts: &[u32; 9]) -> String {
    let own = &levels[level];
    if own.format == "bullet" {
        return bullet(&own.text);
    }
    let mut label = own.text.clone();
    for l in 0..=level {
        label = label.replace(&format!("%{}", l + 1), &format_number(counts[l], shown_format(own, &levels[l])));
    }
    label
}

/// The format `level`'s number has in `own`'s label.
fn shown_format<'a>(own: &Level, level: &'a Level) -> &'a str {
    match level.format.as_str() {
        "decimalZero" => "decimalZero",
        _ if own.legal => "decimal",
        format => format,
    }
}

/// Whether [`format_number`] writes `n` as Word does, not in digits because the format has no more
/// letters.
fn writes(n: u32, format: &str) -> bool {
    let digits = matches!(format, "decimal" | "decimalZero" | "decimalHalfWidth" | "hex" | "bahtText" | "dollarText");
    FORMATS.contains(&format) && (digits || format_number(n, format) != n.to_string())
}

fn default_level(i: u8) -> Level {
    Level {
        format: "decimal".into(),
        text: String::new(),
        start: 1,
        restart: i.checked_sub(1),
        paragraph_style: None,
        near: false,
        legal: false,
        after: Some('\t'),
        picture: None,
    }
}

pub(crate) fn read_level(l: &Element, i: u8) -> Level {
    let child = |local: &str| l.child(ns::W, local).and_then(val);
    let restart = match child("lvlRestart").and_then(|v| v.parse::<u8>().ok()) {
        Some(0) => None,
        Some(n) if n <= i => Some(n - 1),
        _ => i.checked_sub(1),
    };
    let format = child("numFmt").unwrap_or("decimal").to_string();
    let mut text = child("lvlText").unwrap_or("").to_string();
    if format == "bullet" {
        if let Some(font) = l.path(ns::W, &["rPr", "rFonts"]).and_then(|f| f.attr_ns(ns::W, "ascii")) {
            text = symbols::to_unicode(font, &text).into_owned();
        }
    }
    Level {
        format,
        text,
        start: child("start").and_then(|s| s.parse().ok()).unwrap_or(1),
        restart,
        paragraph_style: child("pStyle").map(str::to_string),
        near: l.elements().any(|e| e.local == "AlternateContent"),
        legal: l.child(ns::W, "isLgl").is_some_and(crate::on_off),
        after: follows(l),
        picture: child("lvlPicBulletId").map(str::to_string),
    }
}

/// What comes between a level's number and the text.
pub(crate) fn follows(l: &Element) -> Option<char> {
    match l.child(ns::W, "suff").and_then(val) {
        Some("nothing") => None,
        Some("space") => Some(' '),
        _ => Some('\t'),
    }
}

/// A bullet as text. A symbol font's is already what it draws; one from a font not known here gets
/// the likeliest bullet.
fn bullet(text: &str) -> String {
    match text.chars().next() {
        Some('\u{F0B7}') | Some('\u{F06C}') | None => "•".into(),
        Some('\u{F0A7}') | Some('\u{F06E}') => "▪".into(),
        Some('o') if text == "o" => "◦".into(),
        Some(c) if ('\u{F000}'..='\u{F0FF}').contains(&c) => "•".into(),
        _ => text.to_string(),
    }
}

/// The highest number written in letters (`a`…`zz`…, one more letter each 26) or Roman numerals;
/// past them a number is written in digits, so a huge start value can't make a huge label.
const MAX_LETTERS: u32 = 32767;
const MAX_ROMAN: u32 = 3999;
const MAX_HEBREW: u32 = 392;
const HEBREW_ALPHABET: [char; 22] =
    ['א', 'ב', 'ג', 'ד', 'ה', 'ו', 'ז', 'ח', 'ט', 'י', 'כ', 'ל', 'מ', 'נ', 'ס', 'ע', 'פ', 'צ', 'ק', 'ר', 'ש', 'ת'];

/// A list number in one of Word's formats.
///
/// Keep [`FORMATS`] in step.
pub fn format_number(n: u32, format: &str) -> String {
    let n_is_big = match format {
        "lowerLetter" | "upperLetter" => n > MAX_LETTERS,
        "lowerRoman" | "upperRoman" => n > MAX_ROMAN,
        _ => false,
    };
    if n_is_big {
        return n.to_string();
    }
    let letters = |n: u32, base: u8| {
        // a, b, … z, aa, bb, … as Word counts.
        let n = n.max(1) - 1;
        ((base + (n % 26) as u8) as char).to_string().repeat((n / 26 + 1) as usize)
    };
    match format {
        "lowerLetter" => letters(n, b'a'),
        "upperLetter" => letters(n, b'A'),
        "lowerRoman" => roman(n).to_lowercase(),
        "upperRoman" => roman(n),
        "decimalZero" => format!("{n:02}"),
        "ordinal" => format!("{n}{}", ordinal_suffix(n)),
        "cardinalText" => spelled(n, false),
        "ordinalText" => spelled(n, true),
        "hex" => format!("{n:X}"),
        "ideographTraditional" => ideograph(n, STEMS),
        "ideographZodiac" => ideograph(n, BRANCHES),
        // 甲子, 乙丑, … 癸亥: a stem and a branch together, sixty years round.
        "ideographZodiacTraditional" if (1..=60).contains(&n) => {
            let mut out = ideograph((n - 1) % 10 + 1, STEMS);
            out.push_str(&ideograph((n - 1) % 12 + 1, BRANCHES));
            out
        }
        "hebrew2" => hebrew_alphabet(n),
        "hebrew1" => hebrew_numeral(n),
        "decimalEnclosedCircle" | "decimalEnclosedCircleChinese" => sequence(n, "①②③④⑤⑥⑦⑧⑨⑩⑪⑫⑬⑭⑮⑯⑰⑱⑲⑳".chars()),
        "decimalEnclosedParen" => sequence(n, '⑴'..='⒇'),
        "decimalEnclosedFullstop" => sequence(n, '⒈'..='⒛'),
        "ideographEnclosedCircle" => sequence(n, "㈠㈡㈢㈣㈤㈥㈦㈧㈨㈩".chars()),
        "decimalFullWidth" | "decimalFullWidth2" => digits(n, "０１２３４５６７８９"),
        "numberInDash" => format!("- {n} -"),
        "ideographDigital" | "taiwaneseDigital" => digits(n, "〇一二三四五六七八九"),
        "japaneseDigitalTenThousand" if n < 10000 => digits(n, "〇一二三四五六七八九"),
        "chineseCounting" | "taiwaneseCounting" if n >= 100 => digits(n, "〇一二三四五六七八九"),
        "chineseCounting" | "chineseCountingThousand" | "taiwaneseCounting" | "taiwaneseCountingThousand" => {
            counting(n, "零一二三四五六七八九", "十百千", Ones::NotBeforeTen, true)
        }
        "chineseLegalSimplified" => counting(n, "零壹贰叁肆伍陆柒捌玖", "拾佰仟", Ones::Always, true),
        "ideographLegalTraditional" => counting(n, "零壹貳參肆伍陸柒捌玖", "拾佰仟", Ones::Always, true),
        "japaneseCounting" => counting(n, "〇一二三四五六七八九", "十百千", Ones::Never, false),
        "japaneseLegal" => counting(n, "〇壱弐参四伍六七八九", "拾百阡", Ones::Always, false),
        "koreanDigital" => digits(n, "영일이삼사오육칠팔구"),
        "koreanCounting" => counting(n, "영일이삼사오육칠팔구", "십백천", Ones::Never, false),
        "koreanLegal" => korean_native(n),
        "aiueo" => sequence(n, "ｱｲｳｴｵｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾅﾆﾇﾈﾉﾊﾋﾌﾍﾎﾏﾐﾑﾒﾓﾔﾕﾖﾗﾘﾙﾚﾛﾜｦﾝ".chars()),
        "aiueoFullWidth" => {
            sequence(n, "アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヲン".chars())
        }
        "iroha" => sequence(n, "ｲﾛﾊﾆﾎﾍﾄﾁﾘﾇﾙｦﾜｶﾖﾀﾚｿﾂﾈﾅﾗﾑｳヰﾉｵｸﾔﾏｹﾌｺｴﾃｱｻｷﾕﾒﾐｼヱﾋﾓｾｽﾝ".chars()),
        "irohaFullWidth" => {
            sequence(n, "イロハニホヘトチリヌルヲワカヨタレソツネナラムウヰノオクヤマケフコエテアサキユメミシヱヒモセスン".chars())
        }
        "ganada" => sequence(n, "가나다라마바사아자차카타파하".chars()),
        "chosung" => sequence(n, "ㄱㄴㄷㄹㅁㅂㅅㅇㅈㅊㅋㅌㅍㅎ".chars()),
        "russianLower" => sequence(n, "абвгдежзиклмнопрстуфхцчшщыэюя".chars()),
        "russianUpper" => sequence(n, "АБВГДЕЖЗИКЛМНОПРСТУФХЦЧШЩЫЭЮЯ".chars()),
        "arabicAlpha" => arabic(n, "أبتثجحخدذرزسشصضطظعغفقكلمنهوي"),
        "arabicAbjad" => arabic(n, "أبجدهوزحطيكلمنسعفصقرشتثخذضظغ"),
        // Word's "Hindi" digits are the ones Arabic is written with.
        "hindiNumbers" => digits(n, "٠١٢٣٤٥٦٧٨٩"),
        "thaiNumbers" => digits(n, "๐๑๒๓๔๕๖๗๘๙"),
        "thaiCounting" => thai_counting(n),
        "thaiLetters" => repeated(n, "ก ข ค ง จ ฉ ช ซ ฌ ญ ฎ ฏ ฐ ฑ ฒ ณ ด ต ถ ท ธ น บ ป ผ ฝ พ ฟ ภ ม ย ร ล ว ศ ษ ส ห ฬ อ ฮ"),
        // The names are the wrong way round in the standard, and Word follows its letters.
        "hindiVowels" => repeated(n, "क ख ग घ ङ च छ ज झ ञ ट ठ ड ढ ण त थ द ध न ऩ प फ ब भ म य र ऱ ल ळ ऴ व श ष स ह"),
        "hindiConsonants" => repeated(n, "अ आ इ ई उ ऊ ऋ ऌ ऍ ऎ ए ऐ ऑ ऒ ओ औ अं अः"),
        "hindiCounting" => hindi_counting(n),
        "vietnameseCounting" => vietnamese_counting(n),
        // Word writes nothing past 999,999.
        "koreanDigital2" if n > 999_999 => String::new(),
        "koreanDigital2" => digits(n, "零一二三四五六七八九"),
        // Footnotes: *, †, ‡, §, then each twice.
        "chicago" if (1..=40).contains(&n) => sequence((n - 1) % 4 + 1, "*†‡§".chars()).repeat((n as usize - 1) / 4 + 1),
        "none" => String::new(),
        // Word writes `bahtText` and `dollarText` in digits too.
        _ => n.to_string(),
    }
}

/// The ten heavenly stems and the twelve earthly branches.
const STEMS: &str = "甲乙丙丁戊己庚辛壬癸";
const BRANCHES: &str = "子丑寅卯辰巳午未申酉戌亥";

/// `n` in English words as Word writes list numbers: "Twenty-One", "Twenty-First", up to
/// 999,999. Word writes American English, with no "and": One Hundred One, as its `CardText` field
/// writes "one hundred one".
fn spelled(n: u32, ordinal: bool) -> String {
    const ONES: &str = "Zero One Two Three Four Five Six Seven Eight Nine Ten Eleven Twelve Thirteen Fourteen Fifteen Sixteen \
                        Seventeen Eighteen Nineteen";
    const TENS: &str = "_ _ Twenty Thirty Forty Fifty Sixty Seventy Eighty Ninety";
    if n > 999_999 {
        return n.to_string();
    }
    fn push(out: &mut String, between: char, words: &str, i: u32) {
        if !out.is_empty() {
            out.push(between);
        }
        out.push_str(words.split(' ').nth(i as usize).unwrap_or_default());
    }
    fn under_1000(out: &mut String, n: u32) {
        if n >= 100 {
            push(out, ' ', ONES, n / 100);
            push(out, ' ', "Hundred", 0);
        }
        let (tens, ones) = (n % 100 / 10, n % 10);
        if tens >= 2 {
            push(out, ' ', TENS, tens);
            if ones > 0 {
                push(out, '-', ONES, ones);
            }
        } else if !n.is_multiple_of(100) {
            push(out, ' ', ONES, n % 100);
        }
    }
    let mut words = String::new();
    if n >= 1000 {
        under_1000(&mut words, n / 1000);
        push(&mut words, ' ', "Thousand", 0);
    }
    under_1000(&mut words, n % 1000);
    if n == 0 {
        words.push_str("Zero");
    }
    if ordinal {
        let at = words.rfind([' ', '-']).map_or(0, |i| i + 1);
        // What goes off the end, and what's put there.
        let (cut, end) = match &words[at..] {
            "One" => (3, "First"),
            "Two" => (3, "Second"),
            "Three" => (3, "ird"),
            "Five" | "Twelve" => (2, "fth"),
            "Eight" => (0, "h"),
            "Nine" => (1, "th"),
            word if word.ends_with('y') => (1, "ieth"),
            _ => (0, "th"),
        };
        words.truncate(words.len() - cut);
        words.push_str(end);
    }
    words
}

/// `n` counted in Korean's own words, as Korean legal numbering does: 하나, 둘, … 열, 열하나, …
/// 아흔아홉. There are no such words past 99.
fn korean_native(n: u32) -> String {
    const ONES: [&str; 10] = ["", "하나", "둘", "셋", "넷", "다섯", "여섯", "일곱", "여덟", "아홉"];
    const TENS: [&str; 10] = ["", "열", "스물", "서른", "마흔", "쉰", "예순", "일흔", "여든", "아흔"];
    if n == 0 || n > 99 {
        return n.to_string();
    }
    let mut out = TENS[(n / 10) as usize].to_string();
    out.push_str(ONES[(n % 10) as usize]);
    out
}

/// `n` in Thai words, up to 9999: หนึ่ง, สิบ, สิบเอ็ด, ยี่สิบ, ยี่สิบเอ็ด, หนึ่งร้อย.
fn thai_counting(n: u32) -> String {
    const DIGITS: [&str; 10] = ["ศูนย์", "หนึ่ง", "สอง", "สาม", "สี่", "ห้า", "หก", "เจ็ด", "แปด", "เก้า"];
    if n == 0 || n > 9999 {
        return n.to_string();
    }
    let mut out = String::new();
    for (place, unit) in [(1000, "พัน"), (100, "ร้อย")] {
        let digit = n / place % 10;
        if digit > 0 {
            out.push_str(DIGITS[digit as usize]);
            out.push_str(unit);
        }
    }
    let (tens, ones) = (n / 10 % 10, n % 10);
    match tens {
        0 => {}
        1 => out.push_str("สิบ"),
        2 => out.push_str("ยี่สิบ"),
        _ => {
            out.push_str(DIGITS[tens as usize]);
            out.push_str("สิบ");
        }
    }
    // A one after tens (or hundreds) is เอ็ด: สิบเอ็ด, หนึ่งร้อยเอ็ด.
    match ones {
        0 => {}
        1 if n > 10 => out.push_str("เอ็ด"),
        _ => out.push_str(DIGITS[ones as usize]),
    }
    out
}

/// `n` in Hindi words, up to 999,999: एक, … निन्यानबे, एक सौ, एक हज़ार, एक लाख. Every number under
/// 100 has a word of its own.
fn hindi_counting(n: u32) -> String {
    const WORDS: &str = "शून्य एक दो तीन चार पाँच छः सात आठ नौ \
                         दस ग्यारह बारह तेरह चौदह पन्द्रह सोलह सत्रह अठारह उन्नीस \
                         बीस इक्कीस बाईस तेईस चौबीस पच्चीस छब्बीस सत्ताईस अट्ठाईस उनतीस \
                         तीस इकतीस बत्तीस तैंतीस चौंतीस पैंतीस छत्तीस सैंतीस अड़तीस उनतालीस \
                         चालीस इकतालीस बयालीस तैंतालीस चौवालीस पैंतालीस छियालीस सैंतालीस अड़तालीस उनचास \
                         पचास इक्यावन बावन तिरेपन चौवन पचपन छप्पन सत्तावन अट्ठावन उनसठ \
                         साठ इकसठ बासठ तिरेसठ चौंसठ पैंसठ छियासठ सड़सठ अड़सठ उनहत्तर \
                         सत्तर इकहत्तर बहत्तर तिहत्तर चौहत्तर पचहत्तर छिहत्तर सतहत्तर अठहत्तर उनासी \
                         अस्सी इक्यासी बयासी तिरासी चौरासी पचासी छियासी सत्तासी अट्ठासी नवासी \
                         नब्बे इक्यानबे बानबे तिरानबे चौरानबे पंचानबे छियानबे सत्तानबे अट्ठानबे निन्यानबे";
    if n > 999_999 {
        return n.to_string();
    }
    let word = |n: u32| WORDS.split(' ').nth(n as usize).unwrap_or_default();
    let mut out = Vec::new();
    for (count, unit) in [(n / 100_000, "लाख"), (n / 1000 % 100, "हज़ार"), (n / 100 % 10, "सौ")] {
        if count > 0 {
            out.extend([word(count), unit]);
        }
    }
    if n == 0 || !n.is_multiple_of(100) {
        out.push(word(n % 100));
    }
    out.join(" ")
}

/// `n` in Vietnamese words, up to 999,999: một, mười lăm, hai mươi mốt, một trăm linh hai, một ngàn
/// không trăm linh một.
fn vietnamese_counting(n: u32) -> String {
    const DIGITS: [&str; 10] = ["không", "một", "hai", "ba", "bốn", "năm", "sáu", "bảy", "tám", "chín"];
    if n > 999_999 {
        return n.to_string();
    }
    if n == 0 {
        return DIGITS[0].into();
    }
    /// `hundreds`: say them even when there are none, as after a thousand.
    fn under_1000(out: &mut Vec<&str>, n: u32, hundreds: bool) {
        let (hundred, ten, one) = (n / 100, n / 10 % 10, n % 10);
        let hundreds = hundreds || hundred > 0;
        if hundreds {
            out.extend([DIGITS[hundred as usize], "trăm"]);
        }
        match ten {
            0 if hundreds && one > 0 => out.push("linh"),
            0 => {}
            1 => out.push("mười"),
            _ => out.extend([DIGITS[ten as usize], "mươi"]),
        }
        match one {
            0 => {}
            1 if ten > 1 => out.push("mốt"),
            5 if ten > 0 => out.push("lăm"),
            _ => out.push(DIGITS[one as usize]),
        }
    }
    let mut out = Vec::new();
    if n >= 1000 {
        under_1000(&mut out, n / 1000, false);
        out.push("ngàn");
    }
    if !n.is_multiple_of(1000) {
        under_1000(&mut out, n % 1000, n >= 1000);
    }
    out.join(" ")
}

/// The `n`th of `letters`, which have spaces between them. After the last they start again, each
/// written once more: ก, … ฮ, กก, ขข.
fn repeated(n: u32, letters: &str) -> String {
    if n == 0 || n > MAX_LETTERS {
        return n.to_string();
    }
    let letters: Vec<&str> = letters.split(' ').collect();
    let i = n as usize - 1;
    letters[i % letters.len()].repeat(i / letters.len() + 1)
}

fn hebrew_alphabet(n: u32) -> String {
    let n = (n.max(1) - 1) % MAX_HEBREW;
    let len = HEBREW_ALPHABET.len() as u32;
    format!("\u{200f}{}{}", "ת".repeat((n / len) as usize), HEBREW_ALPHABET[(n % len) as usize])
}

fn ideograph(n: u32, chars: &str) -> String {
    sequence(n, chars.chars())
}

/// The `n`th of a finite sequence, or digits after its last.
fn sequence(n: u32, mut chars: impl Iterator<Item = char>) -> String {
    n.checked_sub(1).and_then(|i| chars.nth(i as usize)).map(|c| c.to_string()).unwrap_or_else(|| n.to_string())
}

/// An Arabic letter. A heh on its own is written with a stroke after it, so it isn't read as a 5.
fn arabic(n: u32, letters: &str) -> String {
    sequence(n, letters.chars()).replace('ه', "هـ")
}

/// `n` with each digit written as one of `ten`.
fn digits(n: u32, ten: &str) -> String {
    let ten: Vec<char> = ten.chars().collect();
    n.to_string().bytes().map(|b| ten[(b - b'0') as usize]).collect()
}

/// Whether "one" is said before ten, hundred and thousand.
#[derive(PartialEq)]
enum Ones {
    Always,
    NotBeforeTen,
    Never,
}

/// `n` as it's counted in Chinese, Japanese or Korean, up to 9999: 二百三十一. Chinese says the zero
/// of 一百零一 (`zero`); Japanese and Korean don't.
fn counting(n: u32, ten: &str, units: &str, ones: Ones, zero: bool) -> String {
    if n == 0 || n > 9999 {
        return n.to_string();
    }
    let ten: Vec<char> = ten.chars().collect();
    let mut out = String::new();
    let mut skipped = false;
    for place in (0..4).rev() {
        let digit = n / 10u32.pow(place) % 10;
        if digit == 0 {
            skipped = !out.is_empty();
            continue;
        }
        if skipped && zero {
            out.push(ten[0]);
        }
        skipped = false;
        let quiet = place > 0 && digit == 1 && (ones == Ones::Never || (ones == Ones::NotBeforeTen && n < 20));
        if !quiet {
            out.push(ten[digit as usize]);
        }
        out.extend(place.checked_sub(1).and_then(|p| units.chars().nth(p as usize)));
    }
    out
}

/// A Hebrew numeral: letters that add up to `n`, with 15 and 16 as 9 + 6 and 9 + 7.
fn hebrew_numeral(mut n: u32) -> String {
    if n == 0 || n > 999 {
        return n.to_string();
    }
    let mut out = String::from("\u{200f}");
    for (value, letter) in [(400, 'ת'), (300, 'ש'), (200, 'ר'), (100, 'ק')] {
        while n >= value {
            out.push(letter);
            n -= value;
        }
    }
    if n == 15 || n == 16 {
        out.push('ט');
        n -= 9;
    } else if n >= 10 {
        out.push(['י', 'כ', 'ל', 'מ', 'נ', 'ס', 'ע', 'פ', 'צ'][(n / 10 - 1) as usize]);
        n %= 10;
    }
    out.extend(n.checked_sub(1).map(|i| HEBREW_ALPHABET[i as usize]));
    out
}

fn ordinal_suffix(n: u32) -> &'static str {
    match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    }
}

fn roman(mut n: u32) -> String {
    if n == 0 {
        return "0".into();
    }
    let table = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut s = String::new();
    for (v, r) in table {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

/// What kind of list [`add_list`] makes.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ListKind {
    /// •, ◦, ▪ by level.
    Bullets,
    /// 1., a., i. by level.
    Numbers,
}

/// Adds a list definition and a num for it to `numbering`, as Word's own bullet and number buttons
/// do, and returns the new `abstractNumId` and `numId`: the first free from the ones in `from`, if it's given.
pub fn add_list(numbering: &mut XmlDoc, kind: ListKind, from: Option<(u32, u32)>) -> (u32, u32) {
    let root = &mut numbering.root;
    let abs_id = free_id(root, "abstractNum", "abstractNumId", from.map(|f| f.0));
    let num_id = free_id(root, "num", "numId", from.map(|f| f.1));
    let w = |local: &str, attrs: &[(&str, &str)]| attrs.iter().fold(Element::new(ns::W, local), |el, (k, v)| el.with_attr(ns::W, k, *v));
    let mut abs =
        w("abstractNum", &[("abstractNumId", &abs_id.to_string())]).with_child(w("multiLevelType", &[("val", "hybridMultilevel")]));
    for l in 0..9u32 {
        let (format, text, font) = match kind {
            ListKind::Bullets => ("bullet", ["•", "◦", "▪"][l as usize % 3].to_string(), true),
            ListKind::Numbers => (["decimal", "lowerLetter", "lowerRoman"][l as usize % 3], format!("%{}.", l + 1), false),
        };
        let left = (720 * (l + 1)).to_string();
        let hanging = if format == "lowerRoman" { "180" } else { "360" };
        let mut lvl = w("lvl", &[("ilvl", &l.to_string())])
            .with_child(w("start", &[("val", "1")]))
            .with_child(w("numFmt", &[("val", format)]))
            .with_child(w("lvlText", &[("val", &text)]))
            .with_child(w("lvlJc", &[("val", if format == "lowerRoman" { "right" } else { "left" })]))
            .with_child(Element::new(ns::W, "pPr").with_child(w("ind", &[("left", &left), ("hanging", hanging)])));
        if font {
            lvl.push(Element::new(ns::W, "rPr").with_child(w("rFonts", &[("ascii", "Calibri"), ("hAnsi", "Calibri")])));
        }
        abs.push(lvl);
    }
    // Abstract definitions come before nums.
    let at = root
        .children
        .iter()
        .position(|n| matches!(n, office_core::xml::Node::Element(e) if e.is(ns::W, "num")))
        .unwrap_or(root.children.len());
    root.children.insert(at, office_core::xml::Node::Element(abs));
    add(numbering, w("num", &[("numId", &num_id.to_string())]).with_child(w("abstractNumId", &[("val", &abs_id.to_string())])));
    (abs_id, num_id)
}

/// Adds a list (`w:num`) or a picture for bullets (`w:numPicBullet`), after the others of its kind, unless one has
/// its id. Says whether it did.
pub(crate) fn add(numbering: &mut XmlDoc, el: Element) -> bool {
    let Some(id) = id_of(&el) else { return false };
    let all = &mut numbering.root.children;
    let same = |n: &Node| matches!(n, Node::Element(e) if e.is(ns::W, &el.local));
    if all.iter().any(|n| matches!(n, Node::Element(e) if same(n) && id_of(e) == Some(id))) {
        return false;
    }
    // Pictures come first of all, and lists after the definitions.
    let last = all.iter().rposition(|n| same(n) || el.local == "num" && matches!(n, Node::Element(e) if e.is(ns::W, "abstractNum")));
    all.insert(last.map_or(0, |i| i + 1), Node::Element(el.clone()));
    true
}

fn id_of(el: &Element) -> Option<&str> {
    let name = match el.local.as_str() {
        "num" => "numId",
        "numPicBullet" => "numPicBulletId",
        _ => return None,
    };
    el.attr_ns(ns::W, name)
}

/// The first id from `from`, or past the highest there is, that nothing called `local` has as its `attr`.
pub(crate) fn free_id(root: &Element, local: &str, attr: &str, from: Option<u32>) -> u32 {
    let used: std::collections::HashSet<u32> =
        root.children_named(ns::W, local).filter_map(|e| e.attr_ns(ns::W, attr)?.parse::<u32>().ok()).collect();
    if let Some(id) = from.and_then(|from| (from..u32::MAX).find(|i| !used.contains(i))) {
        return id;
    }
    let first = if local == "num" { 1 } else { 0 };
    match used.iter().max() {
        None => first,
        // The first free one when that's as high as ids go.
        Some(m) => m.checked_add(1).unwrap_or_else(|| (first..u32::MAX).find(|i| !used.contains(i)).unwrap_or(u32::MAX)),
    }
}

/// An empty `numbering.xml`.
pub fn empty() -> XmlDoc {
    let mut root = Element::new(ns::W, "numbering");
    root.declare(Some("w"), ns::W);
    XmlDoc::new(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_like_word() {
        let mut doc = empty();
        let numbers = add_list(&mut doc, ListKind::Numbers, None).1.to_string();
        let bullets = add_list(&mut doc, ListKind::Bullets, None).1.to_string();
        let n = Numbering::parse(&office_core::xml::parse(&doc.to_bytes()).unwrap());
        let p = |id: &str, l: u8| Some((id.to_string(), l));
        let labels = n.labels([
            p(&numbers, 0),
            p(&numbers, 1),
            p(&numbers, 1),
            None,
            p(&bullets, 0),
            p(&numbers, 0),
            p(&numbers, 1),
            p(&numbers, 2),
            p(&numbers, 2),
        ]);
        let got: Vec<&str> = labels.iter().map(|l| l.as_deref().unwrap_or("-")).collect();
        // Level 1 starts again under each new level-0 item; other paragraphs don't break the count.
        assert_eq!(got, ["1.", "a.", "b.", "-", "•", "2.", "a.", "i.", "ii."]);
    }

    #[test]
    fn formats_and_start_overrides() {
        assert_eq!(format_number(4, "upperRoman"), "IV");
        assert_eq!(format_number(1994, "lowerRoman"), "mcmxciv");
        assert_eq!(format_number(28, "lowerLetter"), "bb");
        assert_eq!(format_number(3, "decimalZero"), "03");
        assert_eq!(format_number(22, "ordinal"), "22nd");
        assert_eq!(format_number(4000, "upperRoman"), "4000");
        assert_eq!(format_number(u32::MAX, "lowerLetter"), u32::MAX.to_string());
        let xml = r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="Step %1:"/></w:lvl><w:lvl w:ilvl="1"><w:numFmt w:val="bullet"/><w:lvlText w:val=""/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="10"/></w:lvlOverride></w:num></w:numbering>"#;
        let n = Numbering::parse(&office_core::xml::parse(xml.as_bytes()).unwrap());
        let labels =
            n.labels([Some(("1".into(), 0)), Some(("1".into(), 1)), Some(("2".into(), 0)), Some(("2".into(), 0)), Some(("0".into(), 0))]);
        assert_eq!(labels, [Some("Step 1:".into()), Some("•".into()), Some("Step 10:".into()), Some("Step 11:".into()), None]);
    }

    #[test]
    fn bullets_in_symbol_fonts_show_what_the_font_draws() {
        let level = |font: &str, text: &str| {
            let xml = format!(
                r#"<w:lvl xmlns:w="{}"><w:numFmt w:val="bullet"/><w:lvlText w:val="{text}"/><w:rPr><w:rFonts w:ascii="{font}"/></w:rPr></w:lvl>"#,
                ns::W
            );
            label(&[read_level(&office_core::xml::parse_element(&xml).unwrap(), 0)], 0, &[1; 9])
        };
        assert_eq!(level("Wingdings", "\u{A8}"), "□");
        assert_eq!(level("Wingdings", "\u{F0D8}"), "➢");
        assert_eq!(level("Symbol", "\u{F0B7}"), "•");
        assert_eq!(level("Some Symbols", "\u{F0B7}"), "•");
        assert_eq!(level("Courier New", "o"), "◦");
    }
}
