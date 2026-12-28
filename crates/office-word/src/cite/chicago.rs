//! Chicago, sixteenth edition, with authors and dates, and Turabian, sixth edition, which has the dates at the end.

use super::*;

/// "Edited by Ina Edit and Jo Edit".
fn did(s: &Source, what: &str, role: &str) -> Rich {
    wrap(&format!("{what} "), &straight_names(s, role, false, " and "), "").into()
}

fn names(s: &Source, author_date: bool) -> Rich {
    let role = lead(s);
    let people = s.people(role);
    let all: Vec<String> = people.iter().enumerate().map(|(i, p)| if i == 0 { p.inverted(false) } else { p.straight(false) }).collect();
    let most = if author_date { 10 } else { 7 };
    let all = match &all[..] {
        [] => s.group(role).to_string(),
        [one] => one.clone(),
        all if all.len() > most => format!("{}, et al.", all[..if author_date { 7 } else { 1 }].join(", ")),
        [first @ .., last] => format!("{}, and {last}", first.join(", ")),
    };
    let with = match s.kind.as_str() {
        "Interview" => wrap("interview by ", &straight_names(s, "Interviewer", false, " and "), ""),
        _ if edited(s) => if people.len() == 1 { "ed." } else { "eds." }.to_string(),
        _ => String::new(),
    };
    Rich::from(list(", ", &[&all, &with])).stop()
}

fn quoted(title: &str) -> Rich {
    Rich::from(title).stop().within("“", "”")
}

pub fn entry(s: &Source, before: Option<&Source>, author_date: bool) -> Rich {
    let get = |f: &str| s.get(f);
    let own = names(s, author_date);
    let own = if !own.is_empty() && before.is_some_and(|b| names(b, author_date) == own) { "—.".into() } else { own };
    let year = if get("Year").is_empty() { "n.d." } else { get("Year") };
    let (first, last) = if author_date { (year, "") } else { ("", year) };
    let part = |f: &str| Rich::from(get(f)).stop();
    let edited_by = |what: &str| if edited(s) { Rich::default() } else { did(s, what, "Editor").stop() };
    let translated = || did(s, "Translated by", "Translator").stop();
    let volume = || Rich::from(wrap("Vol. ", get("Volume"), "."));
    // Where it's from, and when: a day comes with the year there, too.
    let place = |day: bool| {
        let at = list(": ", &[&list(", ", &[get("City"), get("StateProvince")]), get("Publisher")]);
        let when = list(" ", &[&if day { day_first(s, false) } else { String::new() }, last]);
        Rich::from(list(", ", &[&at, &when])).stop()
    };
    let when = || Rich::from(list(" ", &[&day_first(s, false), last])).stop();
    let online = || {
        let read = accessed(s, false);
        if author_date {
            join(" ", [wrap("Accessed ", &read, ".").into(), part("URL")])
        } else {
            Rich::from(list(" ", &[get("URL"), &wrap("(accessed ", &read, ")")])).stop()
        }
    };
    let producer = || Rich::from(straight_names(s, "ProducerName", false, " and ")).stop();
    let version = || Rich::from(wrap("Vers. ", get("Version"), "")).stop();
    let whole = || italic(get("Title")).stop();
    let rest = match s.kind.as_str() {
        "Book" => vec![
            whole(),
            part("Edition"),
            edited_by("Edited by"),
            translated(),
            volume(),
            wrap("", get("NumberVolumes"), " vols.").into(),
            place(false),
        ],
        "BookSection" => {
            let within = join(
                ", ",
                [
                    italic(get("BookTitle")).within("in ", ""),
                    did(s, "by", "BookAuthor"),
                    did(s, "edited by", "Editor"),
                    did(s, "translated by", "Translator"),
                    get("Pages").into(),
                ],
            );
            if get("Volume").is_empty() {
                let mut within = within;
                if let Some(first) = within.0.first_mut().filter(|r| r.0.starts_with("in ")) {
                    first.0.replace_range(..1, "I");
                }
                vec![quoted(get("Title")), within.stop(), place(false)]
            } else {
                let sep = if get("BookTitle").is_empty() && within.is_empty() { "." } else { ", " };
                vec![whole(), Rich::from(format!("Vol. {}{sep}", get("Volume"))).add(within).stop(), place(false)]
            }
        }
        "JournalArticle" => {
            let issue = get("Issue");
            let number = match (author_date, get("Volume")) {
                (true, volume) => list(" ", &[volume, &wrap("(", issue, ")")]),
                (false, volume) => {
                    let date = list(" ", &[get("Month"), year]);
                    list(" ", &[&list(", ", &[volume, &wrap("no. ", issue, "")]), &wrap("(", &date, ")")])
                }
            };
            let name = join(" ", [italic(get("JournalName")), wrap("(", get("Publisher"), ")").into(), number.into()]);
            vec![quoted(get("Title")), edited_by("Edited by"), join(": ", [name, get("Pages").into()]).stop()]
        }
        "ArticleInAPeriodical" => {
            let when = list(" ", &[&day_first(s, false), last]);
            let name = join(", ", [italic(get("PeriodicalTitle")), when.into(), wrap("", get("Edition"), " ed.").into()]);
            vec![quoted(get("Title")), join(": ", [name, get("Pages").into()]).stop()]
        }
        "ConferenceProceedings" => {
            vec![quoted(get("Title")), edited_by("Edited by"), italic(get("ConferenceName")).stop(), place(false), part("Pages")]
        }
        "Report" => {
            let at = list(
                ", ",
                &[
                    get("ThesisType"),
                    get("Department"),
                    get("Institution"),
                    &list(": ", &[get("City"), get("Publisher")]),
                    last,
                    get("Pages"),
                ],
            );
            vec![whole(), Rich::from(at).stop()]
        }
        "InternetSite" => vec![whole(), edited_by("Edited by"), version(), producer(), when(), online()],
        "DocumentFromInternetSite" => {
            vec![
                quoted(get("Title")),
                version(),
                italic(get("InternetSiteTitle")).stop(),
                edited_by("Edited by"),
                producer(),
                when(),
                online(),
            ]
        }
        "Interview" => {
            let at = Rich::from(list(", ", &[get("Station"), get("City")])).stop();
            vec![quoted(get("Title")), italic(get("BroadcastTitle")).stop(), part("Broadcaster"), at, when()]
        }
        "Case" => {
            let court = list(" ", &[&list(", ", &[get("Court"), get("City")]), &day_first(s, false), last]);
            let title = join(" ", [whole(), Rich::from(first).stop()]);
            return join(" ", [title, Rich::from(list(" ", &[get("CaseNumber"), &wrap("(", &court, ")")])).stop()]);
        }
        "Patent" => {
            let number = list(" ", &[get("CountryRegion"), &wrap("Patent ", get("PatentNumber"), "")]);
            vec![part("Title"), Rich::from(number).stop(), when()]
        }
        "Art" => vec![quoted(get("Title")), part("Institution"), italic(get("PublicationTitle")).stop(), place(false)],
        "Film" | "Performance" => {
            let by = |what: &str, role: &str| if role == lead(s) { Rich::default() } else { did(s, what, role).stop() };
            let made = if s.kind == "Film" { by("Produced by", "ProducerName") } else { Rich::default() };
            let at =
                Rich::from(list(", ", &[get("Theater"), get("City"), get("Distributor"), if s.kind == "Film" { last } else { "" }])).stop();
            let when = if s.kind == "Film" { Rich::default() } else { when() };
            vec![whole(), part("Medium"), by("Directed by", "Director"), made, by("Performed by", "Performer"), at, when]
        }
        "SoundRecording" => {
            let by = |what: &str, role: &str| if role == lead(s) { Rich::default() } else { did(s, what, role).stop() };
            let title = [quoted(get("Title")), italic(get("AlbumTitle")).stop(), by("Cond.", "Conductor"), by("Comp.", "Composer")];
            title.into_iter().chain([part("RecordingNumber"), Rich::from(last).stop(), part("Medium")]).collect()
        }
        "ElectronicSource" => {
            let made = did(s, "Prod.", "ProducerName").stop();
            let title = [quoted(get("Title")), italic(get("PublicationTitle")).stop(), part("Edition"), volume(), part("Medium")];
            title.into_iter().chain([edited_by("Edited by"), translated(), made, place(true)]).collect()
        }
        _ => {
            let title = [quoted(get("Title")), italic(get("PublicationTitle")).stop(), volume(), wrap("no. ", get("Issue"), ".").into()];
            let compiled = did(s, "Compiled by", "Compiler").stop();
            title.into_iter().chain([edited_by("Edited by"), translated(), compiled, place(true), part("Pages")]).collect()
        }
    };
    join(" ", [own, Rich::from(first).stop()].into_iter().chain(rest))
}

pub fn key(s: &Source) -> Vec<String> {
    let title = s.get("Title").to_string();
    let by = if s.kind == "Case" { String::new() } else { sort_names(s, lead(s)) };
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
        [] => s.group(lead(s)).to_string(),
        [_] if among.namesake => people[0].straight(true),
        [one] => one.to_string(),
        [a, b] => format!("{a} and {b}"),
        [a, b, c] => format!("{a}, {b} and {c}"),
        [a, b, c, ..] if among.people > 2 => format!("{a}, {b} and {c}, et al."),
        all => format!("{}, et al.", all[..among.people.max(1)].join(", ")),
    };
    let title = short_title(s, &["InternetSiteTitle"]);
    let wants = by.is_empty() || c.no_author || among.repeated;
    let year = if s.get("Year").is_empty() { "n.d." } else { s.get("Year") };
    let own = list(", ", &[if c.no_author { "" } else { &by }, if wants && !c.no_title { &title } else { "" }]);
    list(", ", &[&list(" ", &[&own, if c.no_year { "" } else { year }]), &place_in(c, "", "")]).into()
}
