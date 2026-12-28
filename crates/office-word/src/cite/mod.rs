//! What citations and bibliographies say, in each of the styles Word has.
//!
//! The rules are worked out from what Word writes for some hundred sources of every kind (see `tests`), not from
//! Word's own style files. The words in them are English, whatever the document's language.

mod apa;
mod chicago;
mod harvard;
mod ieee;
mod iso;
mod mla;
#[cfg(test)]
mod tests;

use std::cmp::Ordering;
use std::collections::BTreeMap;

use crate::collate;

/// Formatting on part of what a style writes.
pub const ITALIC: u8 = 1;
pub const BOLD: u8 = 2;
pub const UNDERLINE: u8 = 4;

/// Text with formatting on parts of it. A line break is `\n`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rich(pub Vec<(String, u8)>);

impl Rich {
    pub fn text(&self) -> String {
        self.0.iter().map(|r| r.0.as_str()).collect()
    }

    fn is_empty(&self) -> bool {
        self.0.iter().all(|r| r.0.is_empty())
    }

    /// Adds text with some formatting.
    fn put(mut self, text: impl AsRef<str>, look: u8) -> Rich {
        let text = text.as_ref();
        match self.0.last_mut() {
            Some((last, l)) if *l == look => last.push_str(text),
            _ if text.is_empty() => {}
            _ => self.0.push((text.into(), look)),
        }
        self
    }

    fn add(mut self, other: impl Into<Rich>) -> Rich {
        for (text, look) in other.into().0 {
            self = self.put(text, look);
        }
        self
    }

    /// Ends it with a mark, unless it ends with one that does.
    fn stop(self) -> Rich {
        let look = self.0.last().map_or(0, |r| r.1);
        if self.is_empty() || ends(&self.text()) {
            self
        } else {
            self.put(".", look)
        }
    }

    /// The same between two others, or nothing when it's empty.
    fn within(self, before: &str, after: &str) -> Rich {
        if self.is_empty() {
            self
        } else {
            Rich::from(before).add(self).add(after)
        }
    }
}

impl From<&str> for Rich {
    fn from(s: &str) -> Rich {
        Rich(if s.is_empty() { Vec::new() } else { vec![(s.into(), 0)] })
    }
}

impl From<String> for Rich {
    fn from(s: String) -> Rich {
        s.as_str().into()
    }
}

impl From<&String> for Rich {
    fn from(s: &String) -> Rich {
        s.as_str().into()
    }
}

fn italic(s: impl AsRef<str>) -> Rich {
    Rich::default().put(s, ITALIC)
}

fn bold(s: impl AsRef<str>) -> Rich {
    Rich::default().put(s, BOLD)
}

/// Whether text ends as a sentence does.
fn ends(s: &str) -> bool {
    s.ends_with(['.', '!', '?'])
}

/// The ones that say something, with `sep` between them.
fn join(sep: &str, parts: impl IntoIterator<Item = Rich>) -> Rich {
    let mut out = Rich::default();
    for part in parts.into_iter().filter(|p| !p.is_empty()) {
        if !out.is_empty() {
            out = out.add(sep);
        }
        out = out.add(part);
    }
    out
}

/// Text between two others, or nothing when there's none.
fn wrap(before: &str, s: &str, after: &str) -> String {
    if s.is_empty() {
        String::new()
    } else {
        format!("{before}{s}{after}")
    }
}

fn list(sep: &str, parts: &[&str]) -> String {
    parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(sep)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Person {
    pub last: String,
    pub first: String,
    pub middle: String,
}

impl Person {
    /// The first letters of the names before the last, each with a period: "J.-P. A.".
    fn initials(&self) -> String {
        let one = |name: &str| {
            let parts = name.split('-').filter_map(|p| p.trim().chars().next()).map(|c| format!("{}.", c.to_uppercase()));
            parts.collect::<Vec<_>>().join("-")
        };
        self.first.split_whitespace().chain(self.middle.split_whitespace()).map(one).collect::<Vec<_>>().join(" ")
    }

    /// The names before the last, in full.
    fn given(&self) -> String {
        list(" ", &[&self.first, &self.middle])
    }

    /// "Baker, Anna", or with initials, "Baker, A.".
    fn inverted(&self, initials: bool) -> String {
        list(", ", &[&self.last, &if initials { self.initials() } else { self.given() }])
    }

    /// "Anna Baker", or with initials, "A. Baker".
    fn straight(&self, initials: bool) -> String {
        list(" ", &[&if initials { self.initials() } else { self.given() }, &self.last])
    }
}

/// Who did something for a source: people, or an organization.
#[derive(Clone, Debug, PartialEq)]
pub enum Names {
    People(Vec<Person>),
    Group(String),
}

/// A source, by Word's names for what's known about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub tag: String,
    /// `Book`, `JournalArticle` and so on.
    pub kind: String,
    pub fields: BTreeMap<String, String>,
    pub names: BTreeMap<String, Names>,
}

impl Source {
    fn get(&self, field: &str) -> &str {
        self.fields.get(field).map_or("", |s| s.trim())
    }

    fn people(&self, role: &str) -> &[Person] {
        match self.names.get(role) {
            Some(Names::People(p)) => p,
            _ => &[],
        }
    }

    fn group(&self, role: &str) -> &str {
        match self.names.get(role) {
            Some(Names::Group(name)) => name,
            _ => "",
        }
    }

    fn has(&self, role: &str) -> bool {
        !self.people(role).is_empty() || !self.group(role).is_empty()
    }

    /// Whose work it is: the first of these roles that someone has.
    fn main(&self) -> &'static str {
        let roles: &[&str] = match self.kind.as_str() {
            "BookSection" | "Report" | "Case" => &["Author"],
            "SoundRecording" => &["Composer", "Performer", "Conductor"],
            "Performance" => &["Writer", "Director", "Performer"],
            "Art" => &["Artist"],
            "Film" => &["ProducerName", "Writer", "Director"],
            "Interview" => &["Interviewee", "Editor", "Translator"],
            "Patent" => &["Inventor"],
            _ => &["Author", "Editor"],
        };
        roles.iter().find(|r| self.has(r)).copied().unwrap_or("")
    }
}

/// A source as a citation has it, and what it leaves out.
#[derive(Clone, Debug, Default)]
pub struct Cited<'a> {
    pub tag: &'a str,
    pub pages: &'a str,
    pub volume: &'a str,
    pub prefix: &'a str,
    pub suffix: &'a str,
    pub no_author: bool,
    pub no_year: bool,
    pub no_title: bool,
}

/// What tells a source apart from the others in a citation.
struct Among {
    /// Another one is by the same people.
    repeated: bool,
    /// Someone else has the same last name.
    namesake: bool,
    /// How many of its people it takes to tell it from the rest.
    people: usize,
    /// Its number, in the order they're cited.
    number: usize,
}

fn among(source: &Source, all: &[Source], cited: &[String]) -> Among {
    let common = |a: &[Person], b: &[Person]| a.iter().zip(b).take_while(|(a, b)| a == b).count();
    let own = source.people(source.main());
    let others: Vec<&[Person]> = all.iter().filter(|s| s.tag != source.tag).map(|s| s.people(s.main())).filter(|p| !p.is_empty()).collect();
    let compared = if own.len() > 3 { 3 } else { 1 };
    let repeated = !own.is_empty() && others.iter().any(|o| common(own, o) >= compared);
    let namesake = own.first().is_some_and(|a| others.iter().any(|o| o[0].last == a.last && o[0] != *a));
    let people = if repeated { 2 } else { others.iter().map(|o| common(own, o) + 1).max().unwrap_or(1) };
    Among { repeated, namesake, people, number: number(source, all, cited) }
}

/// A source's number: the ones cited come first, in that order, and then the rest as they're listed.
pub fn number(source: &Source, all: &[Source], cited: &[String]) -> usize {
    let mut seen: Vec<&str> = Vec::new();
    for tag in cited.iter().map(String::as_str).chain(all.iter().map(|s| s.tag.as_str())) {
        if !seen.iter().any(|t| t.eq_ignore_ascii_case(tag)) && all.iter().any(|s| s.tag.eq_ignore_ascii_case(tag)) {
            seen.push(tag);
        }
    }
    seen.iter().position(|t| t.eq_ignore_ascii_case(&source.tag)).unwrap_or(0) + 1
}

/// A style: Word's name for it, its file's, and its version's.
pub struct Style {
    pub name: &'static str,
    pub file: &'static str,
    pub version: &'static str,
    look: Look,
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Apa,
    Chicago,
    Turabian,
    Harvard,
    Ieee,
    Iso { numbered: bool },
    Mla,
}

include!("styles.in");

/// How a bibliography is laid out.
pub enum Listed {
    /// Paragraphs, their later lines indented for `hanging`.
    Paragraphs { hanging: bool, entries: Vec<Rich> },
    /// A table with each one's number.
    Table(Vec<(Rich, Rich)>),
}

impl Style {
    /// What a citation of some sources says. `cited` is every tag the document cites, in order.
    pub fn citation(&self, all: &[Source], these: &[Cited], cited: &[String]) -> Rich {
        let mut parts = Vec::new();
        for c in these {
            let Some(source) = all.iter().find(|s| s.tag.eq_ignore_ascii_case(c.tag)) else { continue };
            let among = among(source, all, cited);
            let said = match self.look {
                Look::Apa => apa::cite(source, c, &among),
                Look::Chicago => chicago::cite(source, c, &among),
                Look::Turabian => chicago::cite(source, c, &among),
                Look::Harvard => harvard::cite(source, c, &among),
                Look::Ieee => ieee::cite(c, &among),
                Look::Iso { numbered: true } => iso::cite_number(c, &among),
                Look::Iso { .. } => iso::cite(source, c, &among),
                Look::Mla => mla::cite(source, c, &among),
            };
            let (before, after) = if self.look == Look::Ieee { ("", "") } else { (c.prefix, c.suffix) };
            parts.push(Rich::from(before).add(said).add(after));
        }
        let said = match self.look {
            Look::Ieee => join(", ", parts),
            Look::Chicago | Look::Turabian => join(", ", parts),
            _ => join("; ", parts),
        };
        // (One that knows nothing to say of a source says its tag.)
        let said = match these {
            [one] if said.is_empty() && !one.no_author && !one.no_year => one.tag.into(),
            _ => said,
        };
        let (open, close) = if self.look == Look::Ieee { ("[", "]") } else { ("(", ")") };
        Rich::from(open).add(said).add(close)
    }

    /// The entries of a bibliography of all the sources, in order.
    pub fn bibliography(&self, all: &[Source], cited: &[String]) -> Listed {
        let mut sorted: Vec<&Source> = all.iter().collect();
        let numbered = matches!(self.look, Look::Ieee | Look::Iso { numbered: true });
        if numbered {
            sorted.sort_by_key(|s| number(s, all, cited));
        } else {
            sorted.sort_by(|a, b| self.order(a, b));
        }
        if self.look == Look::Ieee {
            return Listed::Table(sorted.iter().enumerate().map(|(i, s)| (format!("[{}] ", i + 1).into(), ieee::entry(s))).collect());
        }
        let mut entries: Vec<Rich> = Vec::new();
        for (i, s) in sorted.iter().enumerate() {
            let before = i.checked_sub(1).map(|i| sorted[i]);
            entries.push(match self.look {
                Look::Apa => apa::entry(s),
                Look::Chicago => chicago::entry(s, before, true),
                Look::Turabian => chicago::entry(s, before, false),
                Look::Harvard => harvard::entry(s),
                Look::Iso { numbered: true } => Rich::from(format!("{}. ", i + 1)).add(iso::entry(s, before, false)),
                Look::Iso { .. } => iso::entry(s, before, true),
                Look::Mla => mla::entry(s, before),
                Look::Ieee => Rich::default(),
            });
        }
        let hanging = matches!(self.look, Look::Apa | Look::Chicago | Look::Turabian | Look::Mla);
        Listed::Paragraphs { hanging, entries }
    }

    /// What a bibliography says of one source, without its number.
    pub fn entry(&self, s: &Source) -> Rich {
        match self.look {
            Look::Apa => apa::entry(s),
            Look::Chicago => chicago::entry(s, None, true),
            Look::Turabian => chicago::entry(s, None, false),
            Look::Harvard => harvard::entry(s),
            Look::Ieee => ieee::entry(s),
            Look::Iso { numbered } => iso::entry(s, None, !numbered),
            Look::Mla => mla::entry(s, None),
        }
    }

    fn order(&self, a: &Source, b: &Source) -> Ordering {
        let key = |s: &Source| match self.look {
            Look::Apa => apa::key(s),
            Look::Chicago | Look::Turabian => chicago::key(s),
            Look::Harvard => harvard::key(s),
            Look::Mla => mla::key(s),
            _ => iso::key(s),
        };
        let (a, b) = (key(a), key(b));
        let parts = a.iter().zip(&b).map(|(a, b)| collate::order(a, b));
        parts.into_iter().find(|o| o.is_ne()).unwrap_or(a.len().cmp(&b.len()))
    }
}

fn many_pages(pages: &str) -> bool {
    pages.contains(['-', '\u{2013}', '\u{2014}', ','])
}

fn pages_label(pages: &str) -> &'static str {
    if many_pages(pages) {
        "pp. "
    } else {
        "p. "
    }
}

/// The place in a source a citation is to: "p. 50", "vol. 2" or, with both, "2:50".
fn place_in(c: &Cited, one: &str, many: &str) -> String {
    match (c.volume, c.pages) {
        ("", "") => String::new(),
        ("", pages) => format!("{}{pages}", if many_pages(pages) { many } else { one }),
        (volume, "") => format!("vol{}. {volume}", if many_pages(volume) { "s" } else { "" }),
        (volume, pages) => format!("{volume}:{pages}"),
    }
}

/// What a source goes by in a citation: its short title, its title, or another of its fields.
fn short_title(s: &Source, or: &[&str]) -> String {
    ["ShortTitle", "Title"].iter().chain(or).map(|f| s.get(f)).find(|t| !t.is_empty()).unwrap_or("").to_string()
}

/// Whose it is, to sort it by.
fn sort_names(s: &Source, role: &str) -> String {
    match s.people(role) {
        [] => s.group(role).to_string(),
        people => people.iter().map(|p| list(" ", &[&p.last, &p.first, &p.middle])).collect::<Vec<_>>().join(" "),
    }
}

/// Who comes first where a film goes by its writer, and a recording by who's heard on it.
fn lead(s: &Source) -> &'static str {
    let first: &[&str] = match s.kind.as_str() {
        "SoundRecording" => &["Performer", "Composer", "Conductor"],
        "Film" => &["Writer", "Director", "Performer"],
        _ => return s.main(),
    };
    first.iter().find(|r| s.has(r)).copied().unwrap_or("")
}

/// Whether a source was made by an editor, for want of an author.
fn edited(s: &Source) -> bool {
    s.main() == "Editor"
}

/// "4 May 2001", or what's known of it.
fn day_first(s: &Source, year: bool) -> String {
    let month = s.get("Month");
    list(" ", &[if month.is_empty() { "" } else { s.get("Day") }, month, if year { s.get("Year") } else { "" }])
}

/// The day a source on the internet was read: "5 June 2002", or "June 5, 2002".
fn accessed(s: &Source, day_first: bool) -> String {
    let (year, month) = (s.get("YearAccessed"), s.get("MonthAccessed"));
    let day = if month.is_empty() { "" } else { s.get("DayAccessed") };
    match (year.is_empty(), day.is_empty()) {
        (true, _) => String::new(),
        (_, true) => list(" ", &[month, year]),
        _ if day_first => format!("{day} {month} {year}"),
        _ => format!("{month} {day}, {year}"),
    }
}

/// The people of a role, as "Anna Baker, Bob Ray and Cy Dean".
fn straight_names(s: &Source, role: &str, initials: bool, and: &str) -> String {
    let all: Vec<String> = s.people(role).iter().map(|p| p.straight(initials)).collect();
    match &all[..] {
        [] => s.group(role).to_string(),
        [one] => one.clone(),
        [first @ .., last] => format!("{}{and}{last}", first.join(", ")),
    }
}
