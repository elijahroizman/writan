//! Harvard, as Anglia Ruskin University has it.

use super::*;

fn names(s: &Source) -> String {
    let role = s.main();
    let all: Vec<String> = s.people(role).iter().map(|p| p.inverted(true)).collect();
    let own = match &all[..] {
        [] if s.group(role).is_empty() => "Anon.".to_string(),
        [] => s.group(role).to_string(),
        [one] => one.clone(),
        all if all.len() > 4 => format!("{} et al.", all[0]),
        [first @ .., last] => format!("{} & {last}", first.join(", ")),
    };
    let what = match all.len() {
        _ if !edited(s) => "",
        1 => ", ed.",
        _ => " eds.",
    };
    format!("{own}{what}")
}

fn place(s: &Source) -> String {
    let state = wrap("(", s.get("StateProvince"), ")");
    let known = |f: &str, or: &str| if s.get(f).is_empty() { or.to_string() } else { s.get(f).to_string() };
    let sep = if s.get("City").is_empty() && s.get("Publisher").is_empty() { ":" } else { ": " };
    format!("{}{state}{sep}{}", known("City", "s.l."), known("Publisher", "s.n."))
}

pub fn entry(s: &Source) -> Rich {
    let get = |f: &str| s.get(f);
    let year = if get("Year").is_empty() { "n.d." } else { get("Year") };
    let title = italic(get("Title")).stop();
    let plain = Rich::from(get("Title")).stop();
    let edition = Rich::from(wrap("", get("Edition"), " ed."));
    let pages = || wrap(pages_label(get("Pages")), get("Pages"), "");
    let number = || match (get("Volume"), get("Issue")) {
        ("", issue) => wrap("Issue ", issue, ""),
        (volume, "") => format!("Volume {volume}"),
        (volume, issue) => format!("{volume}({issue})"),
    };
    let day = day_first(s, false);
    let rest = match s.kind.as_str() {
        "Book" | "Misc" => vec![title, edition, Rich::from(place(s)).stop()],
        "BookSection" => {
            let editors = straight_names(s, "Editor", true, " & ");
            let what = if s.people("Editor").len() == 1 { "ed." } else { "eds." };
            let editors = Rich::from(wrap("", &editors, &format!(", {what}")));
            let book = join(" ", [editors, italic(get("BookTitle")).stop()]).within("In: ", "");
            vec![plain, book, edition, Rich::from(list(", ", &[&place(s), &pages()])).stop()]
        }
        "JournalArticle" | "ArticleInAPeriodical" => {
            let name = italic(list("", &[get("JournalName"), get("PeriodicalTitle")]));
            vec![plain, join(", ", [name, day.into(), number().into(), pages().into()]).stop()]
        }
        "ConferenceProceedings" => vec![title, Rich::from(list(", ", &[get("City"), get("Publisher"), &pages()])).stop()],
        "Report" | "ElectronicSource" => {
            return join(
                ", ",
                [names(s).into(), join(" ", [Rich::from(year).stop(), join(", ", [italic(get("Title")), place(s).into()]).stop()])],
            )
        }
        "InternetSite" | "DocumentFromInternetSite" => {
            let title = if get("Title").is_empty() { italic(get("InternetSiteTitle")).stop() } else { title };
            let read = accessed(s, true);
            let mut out = join(" ", [title, "[Online]".into()]);
            if !get("URL").is_empty() {
                out = out.add(" \nAvailable at: ").put(get("URL"), UNDERLINE);
            }
            vec![if read.is_empty() { out } else { out.add(format!("\n[Accessed {read}].")) }]
        }
        "Interview" => vec![italic(get("Title")).add(" [Interview]").add(wrap(" (", &day_first(s, true), ")")).stop()],
        "Patent" => vec![title, Rich::from(list(", ", &[get("CountryRegion"), &wrap("Patent No. ", get("PatentNumber"), "")])).stop()],
        "Case" => return join(" ", [title, format!("({year})").into(), Rich::from(get("Reporter")).stop()]),
        "Art" => vec![title, "[Art]".into(), Rich::from(wrap("(", get("Institution"), ")")).stop()],
        "SoundRecording" => vec![title, "[Sound Recording]".into(), Rich::from(wrap("(", get("ProductionCompany"), ")")).stop()],
        "Performance" => vec![title, Rich::from(list(": ", &[get("City"), get("ProductionCompany")])).stop()],
        "Film" => {
            let by = wrap("Directed by ", &straight_names(s, "Director", false, " & "), ".");
            let at = list(": ", &[get("CountryRegion"), get("ProductionCompany")]);
            return join(" ", [title, format!("{year}. [Film]").into(), by.into(), Rich::from(at).stop()]);
        }
        _ => vec![title],
    };
    join(" ", [Rich::from(list(", ", &[&names(s), year])).stop()].into_iter().chain(rest))
}

pub fn key(s: &Source) -> Vec<String> {
    match s.kind.as_str() {
        "Film" | "Case" => vec![s.get("Title").into()],
        _ => vec![if s.has(s.main()) { sort_names(s, s.main()) } else { "Anon.".into() }, s.get("Year").into(), s.get("Title").into()],
    }
}

pub fn cite(s: &Source, c: &Cited, _: &Among) -> Rich {
    let role = s.main();
    let people = s.people(role);
    let by = match people {
        _ if matches!(s.kind.as_str(), "Film" | "Case") => s.get("Title").to_string(),
        [] if s.group(role).is_empty() => "Anon.".into(),
        [] => s.group(role).to_string(),
        [one] => one.last.clone(),
        [a, b] => format!("{} & {}", a.last, b.last),
        all => format!("{}, et al.", all[0].last),
    };
    let year = if s.get("Year").is_empty() { "n.d." } else { s.get("Year") };
    list(", ", &[if c.no_author { "" } else { &by }, if c.no_year { "" } else { year }, &place_in(c, "p. ", "pp. ")]).into()
}
