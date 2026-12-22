//! A shape's text: its characters, and the records that say how they look and what they're for
//! ([MS-PPT] 2.9).

use super::records::{kind, u16_at, u32_at, Record};
use super::style::{self, Extras, Para, Runs};

/// What the text is for ([MS-PPT] 2.13.33): the number of a master's style for it.
pub mod role {
    pub const TITLE: u16 = 0;
    pub const BODY: u16 = 1;
    pub const NOTES: u16 = 2;
    pub const OTHER: u16 = 4;
    pub const CENTER_BODY: u16 = 5;
    pub const CENTER_TITLE: u16 = 6;
    pub const HALF_BODY: u16 = 7;
    pub const QUARTER_BODY: u16 = 8;
}

/// A character that stands for something worked out when it's shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    SlideNumber,
    /// Today, in one of PowerPoint's formats.
    Date(u8),
    /// The date the deck's footers are set to show.
    FooterDate,
    Header,
    Footer,
}

/// What clicking something does (`InteractiveInfoAtom`).
#[derive(Clone, Copy, Debug)]
pub struct Click {
    pub link: u32,
    pub action: u8,
    pub jump: u8,
    pub to: u8,
}

impl Click {
    /// From an `InteractiveInfo` record. One for the mouse passing over has a different instance.
    pub fn read(record: &Record) -> Option<Click> {
        let atom = record.child(kind::LINK_ATOM).filter(|_| record.kind == kind::LINK && record.instance == 0)?;
        let at = |i: usize| atom.data.get(i).copied();
        Some(Click { link: u32_at(atom.data, 4)?, action: at(8)?, jump: at(10)?, to: at(12)? })
    }
}

pub struct Text<'a> {
    pub role: u16,
    /// UTF-16, as the lengths of its runs count it. A paragraph ends at 13, and a line at 11.
    pub units: Vec<u16>,
    style: Option<&'a [u8]>,
    extras: Option<&'a [u8]>,
    /// A master's text says only its paragraphs' levels.
    levels: Vec<(u32, u16)>,
    pub languages: Vec<(u32, Option<u16>)>,
    pub marks: Vec<(u32, Mark)>,
    pub clicks: Vec<(u32, u32, Click)>,
    pub ruler: Option<[Para; 5]>,
    /// Each paragraph's own margins, for a text that has more than one for a level.
    pub margins: Option<super::modern::Margins>,
    pending: Option<Click>,
}

impl<'a> Text<'a> {
    /// Text whose header has been read, with nothing in it yet.
    pub fn new(header: &Record) -> Text<'a> {
        Text::of(u32_at(header.data, 0).map_or(role::OTHER, |t| t.min(8) as u16), Vec::new())
    }

    pub fn of(role: u16, units: Vec<u16>) -> Text<'a> {
        Text {
            role: if role == 3 { role::OTHER } else { role },
            units,
            style: None,
            extras: None,
            levels: Vec::new(),
            languages: Vec::new(),
            marks: Vec::new(),
            clicks: Vec::new(),
            ruler: None,
            margins: None,
            pending: None,
        }
    }

    /// Takes in a record that follows the text's header.
    pub fn add(&mut self, r: &Record<'a>) {
        let position = || u32_at(r.data, 0);
        let mut mark = |at: Option<u32>, mark: Mark| self.marks.extend(at.map(|at| (at, mark)));
        match r.kind {
            kind::TEXT_CHARS => self.units = r.data.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect(),
            kind::TEXT_BYTES => self.units = r.data.iter().map(|b| western(*b)).collect(),
            kind::TEXT_STYLE => self.style = Some(r.data),
            kind::TEXT_STYLE_9 => self.extras = Some(r.data),
            kind::MASTER_LEVELS => {
                self.levels = r
                    .data
                    .as_chunks::<6>()
                    .0
                    .iter()
                    .map(|b| (u32::from_le_bytes([b[0], b[1], b[2], b[3]]), u16::from_le_bytes([b[4], b[5]])))
                    .collect()
            }
            kind::LANGUAGES => self.languages = style::languages(r.data),
            kind::RULER => self.ruler = style::ruler(r.data),
            kind::NUMBER_FIELD => mark(position(), Mark::SlideNumber),
            kind::DATE_FIELD => mark(position(), Mark::Date(r.data.get(4).copied().unwrap_or(0))),
            kind::GENERIC_DATE_FIELD => mark(position(), Mark::FooterDate),
            kind::RTF_DATE_FIELD => mark(position(), Mark::Date(0)),
            kind::HEADER_FIELD => mark(position(), Mark::Header),
            kind::FOOTER_FIELD => mark(position(), Mark::Footer),
            kind::LINK => self.pending = Click::read(r).or(self.pending),
            kind::TEXT_LINK_RANGE if r.instance == 0 => {
                if let (Some(click), Some(from), Some(to)) = (self.pending.take(), u32_at(r.data, 0), u32_at(r.data, 4)) {
                    self.clicks.push((from, to, click));
                }
            }
            _ => {}
        }
    }

    pub fn is_blank(&self) -> bool {
        self.units.iter().all(|u| matches!(u, 0..=32 | 0xA0))
    }

    /// Its runs, the paragraphs' numbering among them.
    pub fn runs(&self) -> Runs {
        let mut runs = self.style.map(|s| style::runs(s, self.units.len())).unwrap_or_default();
        if runs.paras.is_empty() {
            runs.paras = self.levels.iter().map(|&(n, level)| (n, level.min(4), Para::default())).collect();
        }
        let Some(extras) = self.extras.map(Extras::read) else { return runs };
        // The newer settings go by the runs of characters: a paragraph has those of its first.
        let of_runs = extras.of_runs(&runs.chars);
        let mut chars = runs.chars.iter().zip(&of_runs);
        let (mut end, mut now) = (0u64, None);
        let mut paras = Vec::with_capacity(runs.paras.len());
        let mut left = std::mem::take(&mut runs.paras).into_iter();
        let (mut at, mut para_end, mut para) = (0u64, 0u64, None);
        // A run of paragraphs that look the same can hold some that are numbered and some not.
        for (i, unit) in self.units.iter().chain([&13]).enumerate() {
            if *unit != 13 {
                continue;
            }
            while at >= para_end {
                let Some(next) = left.next() else { break };
                para_end += next.0 as u64;
                para = Some(next);
            }
            while at >= end {
                let Some(((n, _), extra)) = chars.next() else { break };
                end += *n as u64;
                now = *extra;
            }
            let next = i as u64 + 1;
            let (_, level, own) = para.clone().unwrap_or_default();
            paras.push(((next - at) as u32, level, now.map_or(own.clone(), |extra| extra.over(&own))));
            at = next;
        }
        runs.paras = paras;
        runs
    }
}

/// Reads the texts among some records: each starts with a header, and the rest up to the next is its.
pub fn read_all<'a>(records: impl Iterator<Item = Record<'a>>) -> Vec<Text<'a>> {
    let mut out: Vec<Text> = Vec::new();
    for r in records {
        if r.kind == kind::TEXT_HEADER {
            out.push(Text::new(&r));
            continue;
        }
        if out.is_empty() && matches!(r.kind, kind::TEXT_CHARS | kind::TEXT_BYTES) {
            // Its header is lost.
            out.push(Text::of(role::OTHER, Vec::new()));
        }
        if let Some(text) = out.last_mut() {
            text.add(&r);
        }
    }
    out
}

/// A character kept in one byte. They're the first of Unicode's, but some programs wrote Windows'
/// quotes and dashes there, where Unicode has nothing to show.
fn western(b: u8) -> u16 {
    const WINDOWS: [u16; 32] = [
        0x20AC, 0x81, 0x201A, 0x192, 0x201E, 0x2026, 0x2020, 0x2021, 0x2C6, 0x2030, 0x160, 0x2039, 0x152, 0x8D, 0x17D, 0x8F, 0x90, 0x2018,
        0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x2DC, 0x2122, 0x161, 0x203A, 0x153, 0x9D, 0x17E, 0x178,
    ];
    match b {
        0x80..=0x9F => WINDOWS[b as usize - 0x80],
        _ => b as u16,
    }
}

/// The date in one of PowerPoint's formats ([MS-PPT] 2.9.50), and DrawingML's name for it.
#[derive(Clone, Copy, Debug)]
pub struct Now {
    pub year: u32,
    /// From 1 to 12, 1 to 31, and 0 (Sunday) to 6.
    pub month: u32,
    pub day: u32,
    pub weekday: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl Now {
    pub fn text(&self, format: u8, lang: &str) -> String {
        const MONTHS: [&str; 12] =
            ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
        const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
        let Now { year, month, day, weekday, hour, minute, second } = *self;
        let short = match lang {
            "en-US" | "" => format!("{month}/{day}/{year}"),
            _ if lang.starts_with("zh") || lang.starts_with("ja") || lang.starts_with("ko") => format!("{year}/{month}/{day}"),
            _ => format!("{day:02}/{month:02}/{year}"),
        };
        let (name, weekday) = (MONTHS[(month.clamp(1, 12) - 1) as usize], DAYS[(weekday % 7) as usize]);
        let (h12, half) = ((hour + 11) % 12 + 1, if hour < 12 { "AM" } else { "PM" });
        match format {
            // Names of days and months only where they're in the text's language.
            1..=6 if !lang.starts_with("en") && !lang.is_empty() => short,
            1 => format!("{weekday}, {name} {day:02}, {year}"),
            2 => format!("{day} {name} {year}"),
            3 => format!("{name} {day:02}, {year}"),
            4 => format!("{day}-{}-{:02}", &name[..3], year % 100),
            5 => format!("{name} {:02}", year % 100),
            6 => format!("{}-{:02}", &name[..3], year % 100),
            7 => format!("{short} {h12}:{minute:02} {half}"),
            8 => format!("{short} {h12}:{minute:02}:{second:02} {half}"),
            9 => format!("{hour:02}:{minute:02}"),
            10 => format!("{hour:02}:{minute:02}:{second:02}"),
            11 => format!("{h12}:{minute:02} {half}"),
            12 => format!("{h12}:{minute:02}:{second:02} {half}"),
            _ => short,
        }
    }
}

/// The footers a slide shows (`HeadersFootersAtom` and the strings with it).
#[derive(Clone, Debug, Default)]
pub struct Footers {
    pub date: bool,
    /// The date is today's, in this format, and not `own_date`.
    pub today: Option<u8>,
    pub own_date: String,
    pub number: bool,
    pub header: String,
    pub footer: Option<String>,
}

impl Footers {
    pub fn read(record: &Record) -> Option<Footers> {
        let atom = record.child(kind::FOOTERS_ATOM)?;
        let (format, flags) = (u16_at(atom.data, 0)?, u16_at(atom.data, 2)?);
        let text = |instance: u16| {
            let found = record.children().find(|r| r.kind == kind::STRING && r.instance == instance);
            // The format allows 255 characters. Each slide gets a copy.
            found.map(|r| super::records::utf16(&r.data[..r.data.len().min(0x2000)])).unwrap_or_default()
        };
        Some(Footers {
            date: flags & 1 != 0,
            today: (flags & 2 != 0).then_some(format.min(12) as u8),
            own_date: text(0),
            number: flags & 8 != 0,
            header: text(1),
            footer: (flags & 0x20 != 0).then(|| text(2)),
        })
    }
}
