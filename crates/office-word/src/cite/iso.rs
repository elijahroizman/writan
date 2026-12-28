//! ISO 690, with the first element and the date, or with numbers. China's GB7714 is written the same way in Word.

use super::*;

fn names(s: &Source) -> String {
    let role = main(s);
    let all: Vec<String> = s.people(role).iter().map(|p| p.inverted(false)).collect();
    let own = match &all[..] {
        [] => s.group(role).to_string(),
        [one] => one.clone(),
        all if all.len() > 3 => format!("{}, et al.", all[0]),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    };
    list(", ", &[&own, if role == "Editor" { "[ed.]" } else { "" }])
}

/// Word names some by others here.
fn main(s: &Source) -> &'static str {
    let first = match s.kind.as_str() {
        "SoundRecording" => "Artist",
        "Film" => "Director",
        _ => return s.main(),
    };
    if s.has(first) {
        first
    } else {
        s.main()
    }
}

/// What comes first in an entry when that isn't who it's by.
fn title_first(s: &Source) -> bool {
    matches!(s.kind.as_str(), "JournalArticle" | "ConferenceProceedings")
}

pub fn entry(s: &Source, before: Option<&Source>, dated: bool) -> Rich {
    let get = |f: &str| s.get(f);
    let own = names(s);
    let own = if !own.is_empty() && before.is_some_and(|b| !title_first(b) && b.names.get(main(b)) == s.names.get(main(s))) {
        "—".into()
    } else {
        own
    };
    let part = |f: &str| Rich::from(get(f)).stop();
    let named = |f: &str| italic(get(f)).stop();
    let by = |what: &str, role: &str| {
        let who = if role == main(s) { String::new() } else { straight_names(s, role, false, " and ") };
        Rich::from(wrap(&format!("[{what}] "), &who, "")).stop()
    };
    let helpers = || join(" ", [by("ed.", "Editor"), by("compl.", "Compiler"), by("trans.", "Translator")]);
    let when = || if get("Month").is_empty() { get("Year").to_string() } else { day_first(s, true) };
    let place = |at: &[&str], by: &[&str]| list(" : ", &[&list(", ", at), &list(", ", by)]);
    let all = [get("City"), get("StateProvince"), get("CountryRegion")];
    let volume = wrap("Vol. ", get("Volume"), "");
    let pages = wrap(pages_label(get("Pages")), get("Pages"), "");
    let first = bold(Rich::from(list(". ", &[own.trim_end_matches('.'), if dated { get("Year") } else { "" }])).stop().text());
    let line = |parts: &[&str]| Rich::from(list(", ", parts)).stop();
    let publisher = get("Publisher");
    if title_first(s) {
        let journal = s.kind == "JournalArticle";
        let rest = if journal {
            vec![line(&[get("Issue"), &place(&[get("City")], &[publisher, &when()]), get("JournalName"), &volume, &pages])]
        } else {
            vec![line(&[&place(&[get("City")], &[publisher, get("Year")])]), part("ConferenceName"), line(&[&volume, &pages])]
        };
        return join(" ", [named("Title"), first, by("ed.", "Editor")].into_iter().chain(rest).chain([part("StandardNumber")]));
    }
    let rest = match s.kind.as_str() {
        "Book" => vec![
            named("Title"),
            helpers(),
            part("Edition"),
            line(&[&place(&[get("City")], &[publisher, get("Year")])]),
            Rich::from(pages).stop(),
            line(&[&volume, get("Comments")]),
            part("StandardNumber"),
        ],
        "BookSection" => vec![
            part("Title"),
            by("book auth.", "BookAuthor"),
            helpers(),
            named("BookTitle"),
            part("Edition"),
            line(&[&place(&[get("City")], &[publisher, get("Year")]), &volume, &pages]),
        ],
        "ArticleInAPeriodical" => {
            vec![part("Title"), helpers(), named("PeriodicalTitle"), line(&[get("Edition"), &when(), &volume, get("Issue"), &pages])]
        }
        "Report" => vec![
            named("Title"),
            line(&[get("Department"), get("Institution")]),
            line(&[&place(&[get("City")], &[publisher, get("Year")])]),
            line(&[&pages, get("ThesisType")]),
            part("StandardNumber"),
        ],
        "InternetSite" | "DocumentFromInternetSite" => vec![
            part("Title"),
            named("InternetSiteTitle"),
            "[Online]".into(),
            line(&[get("Version"), get("ProductionCompany"), &when()]),
            wrap("[Cited: ", &accessed(s, true), ".]").into(),
            part("URL"),
            part("StandardNumber"),
        ],
        "ElectronicSource" => vec![
            named("Title"),
            wrap("[", get("Medium"), "]").into(),
            helpers(),
            by("prod.", "ProducerName"),
            line(&[get("Edition"), &place(&all, &[publisher, get("ProductionCompany"), &when()])]),
            line(&[get("PublicationTitle"), &volume]),
            part("StandardNumber"),
        ],
        "Art" => vec![named("Title"), line(&[&place(&[&[get("Institution")][..], &all].concat(), &[publisher, get("Year")])])],
        "Patent" => vec![
            italic(list(" ", &[Rich::from(get("Title")).stop().text().as_str(), get("PatentNumber")])),
            helpers(),
            line(&[get("CountryRegion"), &when()]),
            part("Type"),
        ],
        "Case" => vec![
            named("Title"),
            line(&[get("CaseNumber"), get("AbbreviatedCaseNumber")]),
            by("counsl.", "Counsel"),
            line(&[&place(&[get("City")], &[get("Court"), &when()])]),
            part("Reporter"),
        ],
        "Interview" => vec![
            part("Title"),
            by("interv.", "Interviewer"),
            named("BroadcastTitle"),
            line(&[&place(&[get("Station"), get("City")], &[get("Broadcaster"), &when()])]),
            Rich::from(pages).stop(),
            part("StandardNumber"),
        ],
        "SoundRecording" => vec![
            part("Title"),
            by("perf.", "Performer"),
            by("comps.", "Composer"),
            by("cond.", "Conductor"),
            by("prod.", "ProducerName"),
            named("AlbumTitle"),
            wrap("[", get("Medium"), "]").into(),
            line(&[&place(&[get("City")], &[get("ProductionCompany"), get("Year")])]),
            part("StandardNumber"),
        ],
        "Performance" => vec![
            named("Title"),
            by("dir.", "Director"),
            by("perf.", "Performer"),
            by("prod.", "ProducerName"),
            line(&[&place(&[&[get("Theater")][..], &all].concat(), &[get("ProductionCompany"), &when()])]),
            part("StandardNumber"),
        ],
        "Film" => vec![
            named("Title"),
            wrap("[", get("Medium"), "].").into(),
            by("writ.", "Writer"),
            by("perf.", "Performer"),
            by("prod.", "ProducerName"),
            line(&[&list("; ", &[get("ProductionCompany"), get("Distributor")]), get("Year")]),
            part("StandardNumber"),
        ],
        _ => vec![
            part("Title"),
            get("Edition").into(),
            helpers(),
            named("PublicationTitle"),
            wrap("[", get("Medium"), "].").into(),
            line(&[&place(&all, &[publisher, &when()])]),
            line(&[&volume, get("Issue"), &pages]),
            part("StandardNumber"),
        ],
    };
    join(" ", [first].into_iter().chain(rest))
}

pub fn key(s: &Source) -> Vec<String> {
    let title = s.get("Title").to_string();
    if title_first(s) || !s.has(main(s)) {
        vec![title]
    } else {
        vec![names(s), title]
    }
}

pub fn cite(s: &Source, c: &Cited, _: &Among) -> Rich {
    let role = main(s);
    let by = match s.people(role) {
        _ if title_first(s) => s.get("Title").to_string(),
        [] => s.group(role).to_string(),
        [one] => one.last.clone(),
        all => format!("{}, et al.", all[0].last),
    };
    let own = list(", ", &[if c.no_author { "" } else { &by }, if c.no_year { "" } else { s.get("Year") }]);
    list(" ", &[&own, &place_in(c, "p. ", "pp. ")]).into()
}

pub fn cite_number(c: &Cited, among: &Among) -> Rich {
    list(" ", &[&among.number.to_string(), &place_in(c, "p. ", "pp. ")]).into()
}
