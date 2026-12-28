//! MLA, seventh edition.

use super::*;

fn names(s: &Source) -> Rich {
    let role = lead(s);
    let people = s.people(role);
    let all: Vec<String> = people.iter().enumerate().map(|(i, p)| if i == 0 { p.inverted(false) } else { p.straight(false) }).collect();
    let own = match &all[..] {
        [] => s.group(role).to_string(),
        [one] => one.clone(),
        all if all.len() > 3 => format!("{}, et al.", all[0]),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    };
    let what = if !edited(s) || own.is_empty() {
        ""
    } else if people.len() == 1 {
        "ed."
    } else {
        "eds."
    };
    Rich::from(list(", ", &[&own, what])).stop()
}

pub fn entry(s: &Source, before: Option<&Source>) -> Rich {
    let get = |f: &str| s.get(f);
    let own = if matches!(s.kind.as_str(), "Case" | "Film" | "Performance") { Rich::default() } else { names(s) };
    let own = if !own.is_empty() && before.is_some_and(|b| names(b) == own) { "—.".into() } else { own };
    let part = |f: &str| Rich::from(get(f)).stop();
    // (The period after a title in italics isn't.)
    let named = |f: &str| if get(f).is_empty() { Rich::default() } else { italic(get(f)).add(if ends(get(f)) { "" } else { "." }) };
    let quoted = || Rich::from(get("Title")).stop().within("“", "”");
    let by = |what: &str, role: &str| {
        let skip = role == lead(s) && !matches!(s.kind.as_str(), "Film" | "Performance");
        let who = if skip { String::new() } else { straight_names(s, role, false, " and ") };
        Rich::from(wrap(&format!("{what} "), &who, "")).stop()
    };
    let volume = || Rich::from(wrap("Vol. ", get("Volume"), "."));
    let volumes = || Rich::from(wrap("", get("NumberVolumes"), " vols."));
    let year = if get("Year").is_empty() { "n.d." } else { get("Year") };
    let place = |when: &str| Rich::from(list(", ", &[&list(": ", &[get("City"), get("Publisher")]), when])).stop();
    let day = || if get("Year").is_empty() { "n.d.".to_string() } else { day_first(s, true) };
    let version = || Rich::from(wrap("Vers. ", get("Version"), "")).stop();
    let read = || Rich::from(accessed(s, true)).stop();
    let url = || Rich::from(wrap("<", get("URL"), ">."));
    let producer = || Rich::from(straight_names(s, "ProducerName", false, " and ")).stop();
    let rest = match s.kind.as_str() {
        "Book" => vec![named("Title"), by("Ed.", "Editor"), by("Trans.", "Translator"), part("Edition"), volume(), place(year), volumes()],
        "BookSection" => {
            let of = s.people("BookAuthor").iter().map(|p| p.inverted(false)).collect::<Vec<_>>().join(", ");
            let book = [quoted(), Rich::from(of).stop(), named("BookTitle"), by("Ed.", "Editor"), by("Trans.", "Translator")];
            book.into_iter().chain([part("Edition"), volume(), place(year), volumes(), part("Pages")]).collect()
        }
        "JournalArticle" => {
            let number = list(" ", &[&list(".", &[get("Volume"), get("Issue")]), &format!("({year})")]);
            let at = join(" ", [italic(get("JournalName")), number.into()]);
            vec![quoted(), join(": ", [at, get("Pages").into()]).stop()]
        }
        "ArticleInAPeriodical" => {
            let when = list(", ", &[&day(), &wrap("", get("Edition"), " ed.")]);
            vec![quoted(), join(": ", [join(" ", [italic(get("PeriodicalTitle")), when.into()]), get("Pages").into()]).stop()]
        }
        "ConferenceProceedings" => vec![quoted(), named("ConferenceName"), by("Ed.", "Editor"), place(year), part("Pages")],
        "Report" => vec![named("Title"), part("ThesisType"), part("Institution"), place(year)],
        "InternetSite" => vec![named("Title"), by("Ed.", "Editor"), version(), Rich::from(day()).stop(), producer(), read(), url()],
        "DocumentFromInternetSite" => {
            vec![quoted(), version(), Rich::from(day()).stop(), named("InternetSiteTitle"), by("Ed.", "Editor"), producer(), read(), url()]
        }
        "Interview" => {
            let with = straight_names(s, "Interviewer", false, " and ");
            let title = if with.is_empty() { quoted() } else { Rich::from(format!("“{}” with {with}.", get("Title"))) };
            let at = Rich::from(list(", ", &[get("Station"), get("City")])).stop();
            vec![title, named("BroadcastTitle"), part("Broadcaster"), at, Rich::from(day()).stop()]
        }
        "Case" => {
            vec![part("Title"), part("CaseNumber"), part("Court"), Rich::from(list(": ", &[get("City"), &day()])).stop()]
        }
        "Patent" => {
            let number = list(": ", &[get("CountryRegion"), &wrap("Patent ", get("PatentNumber"), "")]);
            vec![part("Title"), by("Ed.", "Editor"), by("Trans.", "Translator"), Rich::from(number).stop(), Rich::from(day()).stop()]
        }
        "Art" => vec![named("Title"), part("Institution"), named("PublicationTitle"), place(year), part("Pages")],
        "Performance" => {
            let at = Rich::from(list(", ", &[get("Theater"), get("City")])).stop();
            vec![named("Title"), by("By", "Writer"), by("Dir.", "Director"), by("Perf.", "Performer"), at, Rich::from(day()).stop()]
        }
        "Film" => {
            let made = [by("By", "Writer"), by("Dir.", "Director"), by("Perf.", "Performer"), by("Prod.", "ProducerName")];
            let at = Rich::from(list(", ", &[get("Distributor"), year])).stop();
            [named("Title")].into_iter().chain(made).chain([at, part("Medium")]).collect()
        }
        "SoundRecording" => {
            let made = [by("Cond.", "Conductor"), by("By", "Composer"), by("Prod.", "ProducerName")];
            let at = Rich::from(list(", ", &[&list(": ", &[get("City"), get("ProductionCompany")]), year])).stop();
            [quoted(), named("AlbumTitle")].into_iter().chain(made).chain([at, part("Medium")]).collect()
        }
        kind => {
            let numbers = if kind == "Misc" { [volume(), part("Issue")] } else { [part("Edition"), volume()] };
            let made = [by("Ed.", "Editor"), by("Trans.", "Translator"), by("Comp.", "Compiler"), by("Prod.", "ProducerName")];
            let end = [place(&day()), part("Pages"), part("Medium")];
            [quoted(), named("PublicationTitle")].into_iter().chain(numbers).chain(made).chain(end).collect()
        }
    };
    join(" ", [own].into_iter().chain(rest))
}

pub fn key(s: &Source) -> Vec<String> {
    let title = s.get("Title").to_string();
    let by = if matches!(s.kind.as_str(), "Case" | "Film" | "Performance") { String::new() } else { names(s).text() };
    if by.is_empty() {
        vec![title]
    } else {
        vec![by, title]
    }
}

pub fn cite(s: &Source, c: &Cited, among: &Among) -> Rich {
    let people = s.people(lead(s));
    let last: Vec<&str> = people.iter().map(|p| p.last.as_str()).collect();
    let by = match &last[..] {
        _ if s.kind == "Case" => String::new(),
        [] => s.group(lead(s)).to_string(),
        [_] if among.namesake => people[0].straight(true),
        [one] => one.to_string(),
        [a, b] => format!("{a} and {b}"),
        [a, b, c] => format!("{a}, {b} and {c}"),
        all => format!("{}, et al.", all[0]),
    };
    let title = short_title(s, &["InternetSiteTitle"]);
    let wants = by.is_empty() || c.no_author || among.repeated;
    let own = list(", ", &[if c.no_author { "" } else { &by }, if wants && !c.no_title { &title } else { "" }]);
    list(" ", &[&own, &place_in(c, "", "")]).into()
}
