//! APA, sixth edition.

use super::*;

/// Names one after another, with "&" before the last. More than seven leave out the ones in the middle.
fn names(all: &[String]) -> String {
    match all {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] if all.len() > 7 => format!("{}, . . . {last}", first[..6].join(", ")),
        [first @ .., last] => format!("{}, & {last}", first.join(", ")),
    }
}

fn inverted(people: &[Person]) -> Vec<String> {
    people.iter().map(|p| p.inverted(true)).collect()
}

fn straight(people: &[Person]) -> Vec<String> {
    people.iter().map(|p| p.straight(true)).collect()
}

fn count<'a>(n: usize, one: &'a str, many: &'a str) -> &'a str {
    if n == 1 {
        one
    } else {
        many
    }
}

/// Who else had a part in it, each with what that was: "(E. Hemingway, Ed., & J. Austen, Trans.)".
fn helpers(s: &Source, roles: &[(&str, &str, &str)], also: &str) -> Rich {
    let groups: Vec<(Vec<String>, &str)> = roles
        .iter()
        .map(|(role, one, many)| (straight(s.people(role)), count(s.people(role).len(), one, many)))
        .filter(|g| !g.0.is_empty())
        .collect();
    let total = groups.iter().map(|g| g.0.len()).sum::<usize>() + usize::from(!also.is_empty());
    if let ([(all, what)], "") = (&groups[..], also) {
        return format!("({}, {what})", names(all)).into();
    }
    let (mut out, mut at) = (Vec::new(), 0);
    let mut and = |name: &str| {
        at += 1;
        if at == total && total > 1 {
            format!("& {name}")
        } else {
            name.to_string()
        }
    };
    for (all, what) in &groups {
        out.extend(all.iter().map(|n| and(n)));
        out.push(what.to_string());
    }
    if !also.is_empty() {
        out.push(and(also));
    }
    Rich::from(out.join(", ")).within("(", ")")
}

const EDITORS: (&str, &str, &str) = ("Editor", "Ed.", "Eds.");
const TRANSLATORS: (&str, &str, &str) = ("Translator", "Trans.", "Trans.");

fn date(s: &Source, full: bool) -> String {
    let day = list(" ", &[s.get("Month"), if s.get("Month").is_empty() { "" } else { s.get("Day") }]);
    let year = if s.get("Year").is_empty() { "n.d." } else { s.get("Year") };
    list(", ", &[year, if full && year != "n.d." { &day } else { "" }])
}

/// "Paris, Ile, France: Press."
fn place(s: &Source, publisher: &str) -> Rich {
    let at = list(", ", &[s.get("City"), s.get("StateProvince"), s.get("CountryRegion")]);
    Rich::from(list(": ", &[&at, publisher])).stop()
}

/// "Retrieved June 5, 2002, from Site: https://example.com".
fn retrieved(s: &Source) -> Rich {
    let day = list(" ", &[s.get("MonthAccessed"), if s.get("MonthAccessed").is_empty() { "" } else { s.get("DayAccessed") }]);
    let sep = if s.get("DayAccessed").is_empty() || s.get("MonthAccessed").is_empty() { " " } else { ", " };
    let when = if s.get("YearAccessed").is_empty() { String::new() } else { list(sep, &[&day, s.get("YearAccessed")]) };
    let from = list(": ", &[s.get("InternetSiteTitle"), s.get("URL")]);
    let from = if s.get("URL").is_empty() { wrap("", &from, ".") } else { from };
    match (when.is_empty(), from.is_empty()) {
        (true, true) => Rich::default(),
        (true, false) => format!("Retrieved from {from}").into(),
        (false, true) => format!("Retrieved {when}").into(),
        _ => format!("Retrieved {when}, from {from}").into(),
    }
}

/// Who it's by, and that they're its editors when they are.
fn by(s: &Source) -> Rich {
    let role = s.main();
    let people = inverted(s.people(role));
    if s.kind == "Film" {
        let roles = [("ProducerName", "Producer"), ("Writer", "Writer"), ("Director", "Director")];
        let all: Vec<String> = roles
            .iter()
            .flat_map(|(role, what)| {
                let people = inverted(s.people(role));
                let what = format!("({what}{})", if people.len() > 1 { "s" } else { "" });
                let last = people.len().saturating_sub(1);
                people.into_iter().enumerate().map(move |(i, p)| if i == last { format!("{p} {what}") } else { p }).collect::<Vec<_>>()
            })
            .collect();
        return Rich::from(names(&all)).stop();
    }
    if people.is_empty() {
        return Rich::from(s.group(role)).stop();
    }
    let what = match (s.kind.as_str(), role) {
        (_, "Editor") => count(people.len(), "(Ed.)", "(Eds.)"),
        ("Performance", "Director") => count(people.len(), "(Director)", "(Directors)"),
        _ => "",
    };
    Rich::from(list(" ", &[&names(&people), what])).stop()
}

/// What a periodical's volume and issue say after its name: "Journal, 7(2)".
fn volume(name: &str, volume: &str, issue: &str) -> Rich {
    italic(list(", ", &[name, volume])).add(wrap("(", issue, ")"))
}

pub fn entry(s: &Source) -> Rich {
    let title = s.get("Title");
    let kind = s.kind.as_str();
    if kind == "Case" {
        let when = date(s, true);
        let when = when.strip_prefix(s.get("Year")).map_or("", |d| d.trim_start_matches(", "));
        let day = list(if s.get("Day").is_empty() { " " } else { ", " }, &[when, s.get("Year")]);
        let court = list(" ", &[s.get("Court"), &day]);
        return Rich::from(list(" ", &[&list(", ", &[title, s.get("CaseNumber")]), &wrap("(", &court, ")")])).stop();
    }
    let by = by(s);
    let full = !matches!(kind, "Book" | "BookSection" | "ConferenceProceedings" | "Report" | "Art" | "SoundRecording" | "Film");
    let when = Rich::from(format!("({}).", date(s, full)));
    // A work of its own is in italics, and part of one isn't.
    let whole = matches!(kind, "Book" | "Report" | "InternetSite" | "DocumentFromInternetSite" | "Performance" | "Film" | "Misc" | "Art")
        && (!matches!(kind, "Art" | "Misc") || (kind == "Art" && s.get("PublicationTitle").is_empty()));
    let named = |title: &str| if whole { italic(title) } else { Rich::from(title) };
    if by.is_empty() && kind != "Patent" {
        return join(" ", [named(title).stop(), when, rest(s, Rich::default())]);
    }
    join(" ", [by, when, rest(s, named(title))])
}

/// What comes after who it's by and when, or after the title when nobody is known.
fn rest(s: &Source, title: Rich) -> Rich {
    let get = |f: &str| s.get(f);
    let others = if s.main() == "Editor" { &[TRANSLATORS][..] } else { &[EDITORS, TRANSLATORS] };
    let edition = wrap("", get("Edition"), " ed.");
    let vol = wrap("Vol. ", get("Volume"), "");
    let pages = |label: bool| if label { wrap(pages_label(get("Pages")), get("Pages"), "") } else { get("Pages").to_string() };
    match s.kind.as_str() {
        "Book" => {
            let about = Rich::from(list(", ", &[&edition, &vol])).within("(", ")");
            join(" ", [join(" ", [title, about]).stop(), helpers(s, others, ""), place(s, get("Publisher"))])
        }
        "BookSection" => {
            let editors = s.people("Editor");
            let who: Vec<String> = straight(s.people("BookAuthor")).into_iter().chain(straight(editors)).collect();
            let who = list(" ", &[&names(&who), if editors.is_empty() { "" } else { count(editors.len(), "(Ed.)", "(Eds.)") }]);
            let trans = straight(s.people("Translator"));
            let trans = if trans.is_empty() { String::new() } else { format!("{}, Trans.", names(&trans)) };
            let about = list(", ", &[&trans, &edition, &vol, &pages(true)]);
            let book = if get("BookTitle").is_empty() {
                Rich::default()
            } else {
                join(" ", [italic(get("BookTitle")), wrap("(", &about, ")").into()])
            };
            join(" ", [title.stop(), join(", ", [who.into(), book]).within("In ", "").stop(), place(s, get("Publisher"))])
        }
        "ConferenceProceedings" => {
            let editors = if s.main() == "Editor" { &[][..] } else { s.people("Editor") };
            let who = straight(editors);
            let who = if who.is_empty() { String::new() } else { format!("{} {}", names(&who), count(who.len(), "(Ed.)", "(Eds.)")) };
            let name = italic(get("ConferenceName"));
            let about = if get("Volume").is_empty() {
                join(" ", [name, wrap("(", &pages(true), ")").into()]).stop()
            } else {
                join(" ", [name.stop(), join(", ", [italic(get("Volume")), pages(true).into()]).stop()])
            };
            let within = if who.is_empty() { about } else { join(", ", [who.into(), about]).within("In ", "") };
            join(" ", [title.stop(), within, place(s, get("Publisher"))])
        }
        "Report" => {
            if get("Publisher").is_empty() {
                let all = list(", ", &[get("ThesisType"), get("Institution"), get("Department"), get("City")]);
                return join(" ", [title.stop(), Rich::from(all).stop()]);
            }
            let at = list(", ", &[get("Institution"), get("Department")]);
            join(" ", [title.stop(), Rich::from(at).stop(), place(s, get("Publisher"))])
        }
        "JournalArticle" | "ArticleInAPeriodical" => {
            let journal = s.kind == "JournalArticle";
            let name = get(if journal { "JournalName" } else { "PeriodicalTitle" });
            let at = join(", ", [volume(name, get("Volume"), get("Issue")), pages(!journal).into()]);
            join(" ", [title.stop(), helpers(s, &others[..others.len() - 1], ""), at.stop()])
        }
        "InternetSite" => {
            let editors = if s.main() == "Editor" { ("", "", "") } else { ("Editor", "Editor", "Editors") };
            let who = helpers(s, &[editors, ("ProducerName", "Producer", "Producers")], get("ProductionCompany"));
            join(" ", [join(", ", [title, get("Version").into()]).stop(), who, retrieved(s)])
        }
        "DocumentFromInternetSite" => join(" ", [title.stop(), helpers(s, &others[..others.len() - 1], ""), retrieved(s)]),
        "ElectronicSource" => {
            let at = volume(get("PublicationTitle"), get("Volume"), get("Edition")).stop();
            join(" ", [title.stop(), at, helpers(s, others, ""), place(s, get("Publisher"))])
        }
        "Art" => {
            let at = list(", ", &[get("Institution"), get("City"), get("StateProvince"), get("CountryRegion")]);
            join(" ", [title.stop(), italic(get("PublicationTitle")).stop(), Rich::from(at).stop()])
        }
        "SoundRecording" => {
            let by = ["Performer", "Conductor"].into_iter().find(|r| s.has(r) && *r != s.main());
            let by = by.map_or(String::new(), |r| list("", &[&names(&straight(s.people(r))), s.group(r)]));
            let title = join(" ", [title, wrap("[Recorded by ", &by, "]").into()]).stop();
            let medium = Rich::from(wrap("[", get("Medium"), "]"));
            let album = join(" ", [italic(get("AlbumTitle")).within("On ", ""), medium]).stop();
            let made = names(&straight(s.people("ProducerName")));
            join(" ", [title, album, place(s, if made.is_empty() { get("ProductionCompany") } else { &made })])
        }
        "Performance" => {
            let all = [("Director", "Director", "Directors"), ("Performer", "Performer", "Performers")];
            let all: Vec<_> = all.into_iter().filter(|r| r.0 != s.main()).collect();
            let at = list(", ", &[get("Theater"), get("City"), get("StateProvince"), get("CountryRegion")]);
            join(" ", [title.stop(), helpers(s, &all, ""), Rich::from(at).stop()])
        }
        "Film" => {
            let at = list(": ", &[get("CountryRegion"), get("Distributor")]);
            join(" ", [join(" ", [title, "[Motion Picture]".into()]).stop(), Rich::from(at).stop()])
        }
        "Interview" => {
            let who = [
                ("Interviewer", "Interviewer", "Interviewers"),
                ("Editor", "Editor", "Editors"),
                ("Translator", "Translator", "Translators"),
            ];
            if get("Broadcaster").is_empty() {
                let who: Vec<_> = who.into_iter().filter(|r| r.0 != s.main()).collect();
                let at = join(", ", [italic(get("BroadcastTitle")), get("Pages").into()]).stop();
                return join(" ", [title.stop(), at, helpers(s, &who, ""), place(s, get("Publisher"))]);
            }
            let at = list(", ", &[get("Station"), get("City")]);
            let on = [Rich::from(get("Broadcaster")).stop(), Rich::from(at).stop()];
            join(" ", [title.stop(), italic(get("BroadcastTitle")).stop(), helpers(s, &who[..1], ""), join(" ", on)])
        }
        "Patent" => italic(patent(s)).stop(),
        _ => {
            let volume = wrap("", get("Volume"), &wrap("(", get("Issue"), ")"));
            let volume = if volume.is_empty() { wrap("(", get("Issue"), ")") } else { volume };
            let name = italic(list(", ", &[get("PublicationTitle"), &volume, get("Edition")]));
            let who: Vec<_> = others.iter().copied().chain([("Compiler", "Compiler", "Compilers")]).collect();
            join(" ", [title.stop(), join(", ", [name, get("Pages").into()]).stop(), helpers(s, &who, ""), place(s, get("Publisher"))])
        }
    }
}

fn patent(s: &Source) -> String {
    let number = wrap("Patent No. ", s.get("PatentNumber"), "");
    if number.is_empty() {
        number
    } else {
        list(" ", &[s.get("CountryRegion"), &number])
    }
}

pub fn key(s: &Source) -> Vec<String> {
    let by = if s.kind == "Case" { String::new() } else { sort_names(s, s.main()) };
    let title = s.get("Title").to_string();
    let year = if s.get("Year").is_empty() { "n.d." } else { s.get("Year") }.to_string();
    if by.is_empty() {
        vec![title, year]
    } else {
        vec![by, year, title]
    }
}

pub fn cite(s: &Source, c: &Cited, among: &Among) -> Rich {
    let people = s.people(s.main());
    let last: Vec<String> = people.iter().map(|p| p.last.clone()).collect();
    let by = match (&last[..], &people) {
        _ if s.kind == "Patent" || s.kind == "Case" => String::new(),
        ([], _) => s.group(s.main()).to_string(),
        ([_], [one]) if among.namesake => one.straight(true),
        ([a, b], _) => format!("{a} & {b}"),
        (all, _) if all.len() > 5 => format!("{}, et al.", all[0]),
        (all, _) => names(all),
    };
    let title = short_title(s, &["InternetSiteTitle"]);
    let title = if s.kind == "Patent" { patent(s) } else { title };
    let wants = by.is_empty() || c.no_author || among.repeated;
    let online = matches!(s.kind.as_str(), "InternetSite");
    let year = if s.get("Year").is_empty() && online { "n.d." } else { s.get("Year") };
    let parts = [
        if c.no_author { "" } else { &by },
        if wants && !c.no_title { &title } else { "" },
        if c.no_year { "" } else { year },
        &place_in(c, "p. ", "pp. "),
    ];
    list(", ", &parts).into()
}
