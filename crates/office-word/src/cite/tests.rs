//! What each style says of the same sources, next to what Word does.

use super::*;

#[path = "word.rs"]
mod word;

fn source(tag: &str, kind: &str, names: &[(&str, &[&str])], fields: &[(&str, &str)]) -> Source {
    let person = |p: &&str| {
        let mut parts = p.split(',').map(str::to_string);
        let mut next = || parts.next().unwrap_or_default();
        Person { last: next(), first: next(), middle: next() }
    };
    let names = names.iter().map(|(role, all)| {
        let group = all.first().and_then(|n| n.strip_prefix('='));
        (role.to_string(), group.map_or_else(|| Names::People(all.iter().map(person).collect()), |g| Names::Group(g.into())))
    });
    let fields = fields.iter().map(|(k, v)| (k.to_string(), v.to_string()));
    Source { tag: tag.into(), kind: kind.into(), names: names.collect(), fields: fields.collect() }
}

#[rustfmt::skip]
fn sources() -> Vec<Source> {
    let us = ("CountryRegion", "United States");
    vec![
        source("BkA1", "Book", &[("Author", &["Baker,Anna"])], &[("Title", "The Art of Pizza"), ("Year", "2010"), ("City", "Naples"), ("Publisher", "Forno Press")]),
        // (Another by the first of the same three, so their citations have titles.)
        source("BkA2", "Book", &[("Author", &["Smith,John", "Jones,Mary,Ann"])], &[("Title", "Dough and Fire"), ("Year", "2011"), ("City", "London"), ("Publisher", "Crust Books")]),
        source("BkA3", "Book", &[("Author", &["Smith,John", "Jones,Mary,Ann", "Patel,Ravi"])], &[("Title", "Three Cheeses"), ("Year", "2012"), ("City", "London"), ("Publisher", "Crust Books")]),
        source("BkCorp", "Book", &[("Author", &["=World Pizza Association"])], &[("Title", "Pizza Standards"), ("Year", "2016"), ("City", "Rome"), ("Publisher", "WPA Press")]),
        source("BkNone", "Book", &[], &[("Title", "Anonymous Pies"), ("Year", "2018"), ("City", "Paris"), ("Publisher", "Four")]),
        source("BkSec", "BookSection", &[("Author", &["Fisher,Paul"]), ("BookAuthor", &["Clark,Emma"]), ("Editor", &["Hall,Grace"]), ("Translator", &["Reed,Owen"])],
            &[("Title", "Tomatoes"), ("ShortTitle", "Tomatoes"), ("BookTitle", "The Garden Kitchen"), ("Year", "2008"), ("City", "Boston"), ("StateProvince", "Massachusetts"), us, ("Publisher", "Harbor House"), ("Edition", "3rd"), ("Volume", "2"), ("NumberVolumes", "3"), ("Pages", "101-120"), ("StandardNumber", "978-1-11-111111-1")]),
        source("Jour1", "JournalArticle", &[("Author", &["Lee,Daniel", "Kim,Sora"]), ("Editor", &["Ward,Lily"])],
            &[("Title", "Crust Hydration and Bake Time"), ("ShortTitle", "Crust Hydration"), ("JournalName", "Journal of Baking Science"), ("Year", "2018"), ("Month", "March"), ("Day", "14"), ("City", "Seattle"), ("Publisher", "Baking Society"), ("Volume", "12"), ("Issue", "4"), ("Pages", "233-250"), ("StandardNumber", "1234-5678")]),
        source("Per1", "ArticleInAPeriodical", &[("Author", &["Young,Sam"]), ("Editor", &["King,Ava"])],
            &[("Title", "The Slice Economy"), ("PeriodicalTitle", "Pizza Weekly"), ("Year", "2020"), ("Month", "June"), ("Day", "5"), ("City", "New York"), ("Publisher", "Weekly Media"), ("Edition", "Late"), ("Volume", "44"), ("Issue", "23"), ("Pages", "10-12"), ("StandardNumber", "9999-0000")]),
        source("Conf1", "ConferenceProceedings", &[("Author", &["Scott,Ian"]), ("Editor", &["Bell,Nora"])],
            &[("Title", "Ovens at Scale"), ("ConferenceName", "International Pizza Conference"), ("Year", "2017"), ("City", "Milan"), ("Publisher", "IPC"), ("Volume", "1"), ("Pages", "77-84"), ("StandardNumber", "978-2-22-222222-2")]),
        source("Rep1", "Report", &[("Author", &["Adams,Zoe"])],
            &[("Title", "Flour Supply in 2016"), ("Year", "2016"), ("City", "Kansas City"), ("Publisher", "GI Press"), ("Institution", "Grain Institute"), ("Department", "Department of Milling"), ("ThesisType", "Technical report"), ("Pages", "1-40"), ("StandardNumber", "TR-16-01")]),
        source("Web1", "InternetSite", &[("Author", &["Hughes,Leo"]), ("Editor", &["Price,Max"]), ("ProducerName", &["Ford,Iris"])],
            &[("Title", "Stretching Dough by Hand"), ("InternetSiteTitle", "Pizza School"), ("Year", "2021"), ("Month", "January"), ("Day", "9"), ("YearAccessed", "2022"), ("MonthAccessed", "February"), ("DayAccessed", "3"), ("ProductionCompany", "School Media"), ("Version", "2"), ("StandardNumber", "N/A"), ("URL", "https://example.com/stretching")]),
    ]
}

/// Word's text with its formatting read from the tags in it.
fn read(said: &str) -> Rich {
    let (mut out, mut look) = (Rich::default(), 0);
    let marks = [
        ("<i>", ITALIC, true),
        ("</i>", ITALIC, false),
        ("<b>", BOLD, true),
        ("</b>", BOLD, false),
        ("<u>", UNDERLINE, true),
        ("</u>", UNDERLINE, false),
    ];
    let said = said.replace("<br>", "\n");
    let mut rest = said.as_str();
    while !rest.is_empty() {
        let next = marks.iter().filter_map(|m| Some((rest.find(m.0)?, m))).min_by_key(|(at, _)| *at);
        let Some((at, (tag, flag, on))) = next else { return out.put(rest, look) };
        out = out.put(&rest[..at], look);
        look = if *on { look | flag } else { look & !flag };
        rest = &rest[at + tag.len()..];
    }
    out
}

/// What's written, and how its letters look: what's between them can be either's.
fn seen(said: &Rich) -> (String, Vec<u8>) {
    let words = said.text().split_whitespace().collect::<Vec<_>>().join(" ");
    let letters = said.0.iter().flat_map(|(t, look)| t.chars().filter(|c| c.is_alphanumeric()).map(|_| *look));
    (words, letters.collect())
}

#[test]
fn sources_read_as_word_writes_them() {
    let all = sources();
    for (name, lines) in word::WORD {
        let style = STYLES.iter().find(|s| s.name == name).unwrap();
        let tags: Vec<String> = lines.iter().map(|l| l.0.to_string()).collect();
        for (tag, cited, entry) in lines {
            let source = all.iter().find(|s| s.tag == tag).unwrap();
            // (Their numbers are among more sources there.)
            if name != "IEEE" {
                assert_eq!(style.citation(&all, &[Cited { tag, ..Default::default() }], &tags).text(), cited, "{name} {tag}");
            }
            assert_eq!(seen(&style.entry(source)), seen(&read(entry)), "{name} {tag}");
        }
    }
}
