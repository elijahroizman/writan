//! IEEE, with the sources numbered in the order they're cited.

use super::*;

pub fn cite(c: &Cited, among: &Among) -> Rich {
    let pages = wrap(pages_label(c.pages), c.pages, "");
    list(", ", &[&among.number.to_string(), &pages]).into()
}

pub fn entry(s: &Source) -> Rich {
    let get = |f: &str| s.get(f);
    let role = s.main();
    let people = straight_names(s, role, true, " and ");
    let what = match role {
        "Editor" => {
            if s.people(role).len() == 1 {
                "Ed."
            } else {
                "Eds."
            }
        }
        "Artist" => "Artist",
        "Composer" => "Composer",
        "Interviewee" => "Interviewee",
        "Writer" => "Writer",
        _ => "",
    };
    let by = Rich::from(list(", ", &[&people, what]));
    let edition = Rich::from(wrap("", get("Edition"), " ed."));
    let volume = Rich::from(wrap("vol. ", get("Volume"), ""));
    let pages = Rich::from(wrap(pages_label(get("Pages")), get("Pages"), ""));
    let editors = straight_names(s, "Editor", true, " and ");
    let editors = Rich::from(if edited(s) || editors.is_empty() {
        String::new()
    } else {
        format!("{editors}, {}", if s.people("Editor").len() == 1 { "Ed." } else { "Eds." })
    });
    let place = Rich::from(list(": ", &[&list(", ", &[get("City"), get("StateProvince")]), get("Publisher")]));
    let quoted = |after: Vec<Rich>| {
        let title = Rich::from(wrap("“", get("Title"), ",”"));
        let after = join(", ", after);
        let title = join(", ", [by.clone(), title]);
        if after.is_empty() {
            title
        } else {
            join(" ", [title, after]).stop()
        }
    };
    let day = || Rich::from(day_first(s, true));
    match s.kind.as_str() {
        "Book" => join(", ", [by, get("Title").into(), edition, volume, editors, place, get("Year").into(), pages]).stop(),
        "BookSection" => {
            quoted(vec![italic(get("BookTitle")).within("in ", ""), edition, volume, editors, place, get("Year").into(), pages])
        }
        "JournalArticle" | "ArticleInAPeriodical" => {
            let name = italic(list("", &[get("JournalName"), get("PeriodicalTitle")]));
            quoted(vec![name, volume, wrap("no. ", get("Issue"), "").into(), pages, day()])
        }
        "ConferenceProceedings" => quoted(vec![italic(get("ConferenceName")).within("in ", ""), get("City").into(), get("Year").into()]),
        "Report" | "ElectronicSource" => quoted(vec![get("Publisher").into(), get("City").into(), get("Year").into()]),
        "InternetSite" | "DocumentFromInternetSite" => {
            let made = quoted(vec![get("ProductionCompany").into(), day()]);
            let at = Rich::from(wrap("Available: ", get("URL"), "."));
            join(" ", [made, "[Online].".into(), at, wrap("[Accessed ", &accessed(s, true), "].").into()])
        }
        "Patent" => {
            let title = Rich::from(wrap("“", get("Title"), "”"));
            let number = list(" ", &[get("CountryRegion"), &wrap("Patent ", get("PatentNumber"), "")]);
            join(" ", [join(", ", [by, title]).stop(), Rich::from(list(", ", &[&number, &day_first(s, true)])).stop()])
        }
        "Misc" => join(", ", [by, italic(get("Title")), edition, volume, editors, place, get("Year").into(), pages]).stop(),
        kind => {
            let kind = match kind {
                "SoundRecording" => "[Sound Recording].",
                "Performance" => "[Performance].",
                "Interview" => "[Interview].",
                "Film" => "[Film].",
                "Art" => "[Art].",
                _ => return join(", ", [by, italic(get("Title")), get("Year").into()]).stop(),
            };
            let by = if s.kind == "Film" { Rich::from(wrap("", &straight_names(s, "Director", true, " and "), ", Director")) } else { by };
            let at = match s.kind.as_str() {
                "Interview" => day_first(s, true),
                "SoundRecording" => list(". ", &[get("ProductionCompany"), get("Year")]),
                "Performance" => list(", ", &[get("ProductionCompany"), get("Year")]),
                "Art" => list(", ", &[get("Institution"), get("Year")]),
                _ => list(", ", &[&list(": ", &[get("CountryRegion"), get("ProductionCompany")]), get("Year")]),
            };
            join(" ", [join(", ", [by, italic(get("Title"))]).stop(), kind.into(), Rich::from(at).stop()])
        }
    }
}
