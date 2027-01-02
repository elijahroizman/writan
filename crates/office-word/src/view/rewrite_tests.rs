//! Rewriting paragraphs: what goes, what stays and how it looks, tracked, undone, shared and saved.

use office_core::model::{Block, Inline};
use office_core::xml::{ns, Element};
use office_engine::collab::TestRoom;
use office_engine::measure::FixedMeasurer;
use office_engine::pos::{Path, Pos, Selection};

use super::super::{layout_tests::with_notes, on_demand};
use super::*;

const LINKED: &str = r#"<w:hyperlink w:anchor="sign">"#;

fn r(t: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{t}</w:t></w:r>"#)
}

fn b(t: &str) -> String {
    format!(r#"<w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">{t}</w:t></w:r>"#)
}

fn p(inside: &str) -> String {
    format!("<w:p>{inside}</w:p>")
}

fn link(t: &str) -> String {
    format!("{LINKED}{}</w:hyperlink>", r(t))
}

fn note(id: u32) -> String {
    format!(r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r>"#)
}

fn field(code: &str, says: &str) -> String {
    let mark = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    let code = format!(r#"<w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r>"#);
    format!("{}{code}{}{}{}", mark("begin"), mark("separate"), r(says), mark("end"))
}

fn bookmark(id: u32, inside: &str) -> String {
    format!(r#"<w:bookmarkStart w:id="{id}" w:name="_Ref{id}"/>{inside}<w:bookmarkEnd w:id="{id}"/>"#)
}

fn open(body: &str) -> WordView {
    let sect = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr>"#;
    let mut v = WordView::open(&with_notes(body, &[("1", "One."), ("2", "Two."), ("3", "Three.")], sect)).unwrap();
    v.layout(&mut FixedMeasurer::default());
    v
}

fn tracked(v: &mut WordView) {
    v.set_tracking(true);
    v.set_author("Ann");
    v.set_now("2026-12-01T09:30:00Z");
}

/// What an agent reads for the object characters of a paragraph (`described` in `word.ts`).
fn objects(v: &WordView, path: &Path) -> Vec<String> {
    let says = |alt: serde_json::Value| alt.as_str().map_or("[picture]".to_string(), str::to_string);
    v.alt_texts(path).into_iter().map(|all| all.into_iter().map(says).collect()).collect()
}

/// What an agent reads of some paragraphs, a line for each.
fn reads(v: &WordView, container: &[u32], from: u32, to: u32) -> String {
    let mut lines = Vec::new();
    for i in from..=to {
        let path = Path([container, &[i]].concat());
        let p = pos::para(v.body(), &path).unwrap();
        let mut things = objects(v, &path).into_iter();
        let mut line = String::new();
        for (i, c) in p
            .content
            .iter()
            .filter(|i| !unseen(i))
            .map(|i| (i, text::flat(&Paragraph { content: vec![i.clone()], ..Default::default() }).text))
        {
            match i {
                Inline::Text(_) => line += &c,
                Inline::Break { .. } => line += "[page break]",
                _ => line += &things.next().unwrap(),
            }
        }
        lines.push(line);
    }
    lines.join("\n")
}

fn read(v: &WordView) -> String {
    reads(v, &[], 0, v.body().len() as u32 - 1)
}

fn draft(v: &WordView, from: u32, to: u32, text: &str) -> Rewrite {
    let shown = (from..=to).map(|i| objects(v, &Path::top(i))).collect();
    let lines = text.split('\n').map(|t| Line { text: t.into(), styled: false }).collect();
    Rewrite { container: Vec::new(), from, to, shown, lines }
}

fn rewrite(v: &mut WordView, from: u32, to: u32, text: &str) -> Result<Rewritten, Refusal> {
    let d = draft(v, from, to, text);
    v.rewrite(&d)
}

/// The body as saved: bold in `*`, a link in `<>`, a field in `{}`, a bookmark in `()`, a control in `«»`, a note `^1`,
/// what's inserted in `[+]` and deleted in `[-]`, and `|` at each paragraph's end.
fn shown(v: &mut WordView) -> String {
    fn walk(e: &Element, out: &mut String) {
        for c in e.elements() {
            let around = |out: &mut String, a: &str, b: &str| {
                out.push_str(a);
                walk(c, out);
                out.push_str(b);
            };
            match &*c.local {
                "p" => {
                    let gone = c.path(ns::W, &["pPr", "rPr", "del"]).is_some();
                    let new = c.path(ns::W, &["pPr", "rPr", "ins"]).is_some();
                    around(
                        out,
                        "",
                        if gone {
                            "[-|]"
                        } else if new {
                            "[+|]"
                        } else {
                            "|"
                        },
                    )
                }
                "r" if c.path(ns::W, &["rPr", "b"]).is_some() => around(out, "*", "*"),
                "hyperlink" => around(out, "<", ">"),
                "ins" => around(out, "[+", "]"),
                "del" => around(out, "[-", "]"),
                "bookmarkStart" => out.push('('),
                "bookmarkEnd" => out.push(')'),
                "sdt" => around(out, "«", "»"),
                "fldChar" => match c.attr_ns(ns::W, "fldCharType") {
                    Some("begin") => out.push('{'),
                    Some("end") => out.push('}'),
                    _ => out.push(':'),
                },
                "footnoteReference" => *out += &format!("^{}", c.attr_ns(ns::W, "id").unwrap()),
                "t" | "delText" => *out += &c.text(),
                "br" => out.push('/'),
                "tbl" => around(out, "#", "#"),
                name if name.ends_with("Pr") || name == "instrText" => {}
                _ => walk(c, out),
            }
        }
    }
    let bytes = v.save().unwrap();
    let root = office_core::opc::Package::read(&bytes).unwrap().xml("word/document.xml").unwrap().root.clone();
    let mut out = String::new();
    walk(root.child(ns::W, "body").unwrap(), &mut out);
    out.replace("**", "").replace("><", "")
}

/// Rewrites the document's paragraphs, and checks what an agent reads then, undo and redo, and that it's the same
/// opened again.
fn becomes(v: &mut WordView, text: &str, says: &str) -> Rewritten {
    let (was, last) = (shown(v), v.body().len() as u32 - 1);
    let done = rewrite(v, 0, last, text).unwrap();
    assert_eq!(shown(v), says);
    let mut again = WordView::open(&v.save().unwrap()).unwrap();
    assert_eq!(shown(&mut again), says, "opened again");
    assert!(v.undo());
    assert_eq!(shown(v), was, "one undo takes it back");
    assert!(v.redo());
    assert_eq!(shown(v), says, "and redo does it again");
    done
}

fn terms() -> String {
    p(&[
        &r("The "),
        &b("total cost"),
        &r(" is due within 30 days"),
        &note(1),
        &r(" of "),
        &link("signing"),
        &r(", as section "),
        &field("REF _Ref1 \\r \\h", "4.2"),
        &r(" says, on delivery."),
    ]
    .map(String::as_str)
    .concat())
}

const TERMS: &str = "The total cost is due within 30 days[footnote 1] of signing, as section 4.2 says, on delivery.";

#[test]
fn only_the_words_that_differ_change() {
    let mut v = open(&terms());
    assert_eq!(read(&v), TERMS);
    let new = TERMS.replace("30", "45").replace("on d", "after d");
    let done = becomes(&mut v, &new, "The *total cost* is due within 45 days^1 of <signing>, as section {:4.2} says, after delivery.|");
    assert_eq!((read(&v), done.kept, done.gone), (new, vec![], vec![]));

    let mut v = open(&terms());
    tracked(&mut v);
    let new = TERMS.replace("30", "45").replace("on d", "after d");
    becomes(
        &mut v,
        &new,
        "The *total cost* is due within [-30][+45] days^1 of <signing>, as section {:4.2} says, [-on][+after] delivery.|",
    );
    assert_eq!(read(&v), new, "what's deleted isn't read");
    // The next rewrite goes by what's read: its own words go, others stay deleted.
    becomes(
        &mut v,
        &new.replace("45", "60"),
        "The *total cost* is due within [-30][+60] days^1 of <signing>, as section {:4.2} says, [-on][+after] delivery.|",
    );
    // Saying the same changes nothing.
    let was = v.revision;
    assert!(rewrite(&mut v, 0, 0, &new.replace("45", "60")).is_ok());
    assert_eq!(v.revision, was);
}

#[test]
fn new_words_look_like_the_ones_around_them() {
    for (body, new, says) in [
        // In place of bold words, and of words in a link.
        (p(&[r("Pay "), b("total cost"), r(" now")].concat()), "Pay full cost now", "Pay *full cost* now|"),
        (p(&[r("See "), link("our site"), r(" for more")].concat()), "See the page for more", "See <the page> for more|"),
        (p(&[r("See "), link("our old site"), r(" for more")].concat()), "See our new site for more", "See <our new site> for more|"),
        // Beside them, like the rest of the text.
        (p(&[b("Note:"), r(" the cost")].concat()), "Note: all the cost", "*Note:* all the cost|"),
        (p(&[r("The whole cost is "), b("5")].concat()), "The whole cost is 5 euros", "The whole cost is *5* euros|"),
        (p(&[r("Our long site is "), link("here")].concat()), "Our long site is here now", "Our long site is <here> now|"),
        // Within them, like both sides.
        (p(&[b("Total cost"), r(" of it")].concat()), "Total yearly cost of it", "*Total yearly cost* of it|"),
        // Most of what's replaced wasn't bold.
        (p(&[r("It "), b("is"), r(" expected"), r(" soon")].concat()), "It comes soon", "It comes soon|"),
        // Changes beside a link aren't part of its words, and its own are.
        (
            p(&[r("Send it to "), link("Bob Jones"), r(" by Friday.")].concat()),
            "Send it to Ann Smith by Monday.",
            "Send it to <Ann Smith> by Monday.|",
        ),
        (
            p(&[r("Read "), link("the guide"), r(" before signing.")].concat()),
            "Read our manual before you sign.",
            "Read <our manual> before you sign.|",
        ),
        // A link that's moved takes its address along.
        (
            p(&[link("The site"), r(" has more about all this.")].concat()),
            "More about all this is on The site",
            "More about all this is on <The site>|",
        ),
    ] {
        let mut v = open(&body);
        becomes(&mut v, new, says);
    }
}

#[test]
fn markup_that_isnt_read_goes_with_the_look() {
    let shaded =
        |t: &str| format!(r#"<w:r><w:rPr><w:shd w:val="clear" w:fill="FFEE00"/></w:rPr><w:t xml:space="preserve">{t}</w:t></w:r>"#);
    let mut v = open(&p(&shaded("Due in May or so")));
    rewrite(&mut v, 0, 0, "Due in June or so").unwrap();
    let Block::Paragraph(p) = &v.body()[0] else { panic!() };
    assert!(p.runs().all(|r| r.origin.get().is_some_and(|o| o.path(ns::W, &["rPr", "shd"]).is_some())), "{p:?}");
}

#[test]
fn a_new_text_reads_as_one_change() {
    let old = "We were asked to look at the roof of the old mill before the winter.";
    let new = "Nobody has seen the minutes, so the board will vote again in the spring.";
    let mut v = open(&p(&r(old)));
    tracked(&mut v);
    rewrite(&mut v, 0, 0, new).unwrap();
    let says = shown(&mut v);
    assert!(says.matches("[+").count() <= 2 && says.matches("[-").count() <= 2, "{says}");
    assert_eq!(read(&v), new);

    // Words beside each other change together, and far ones don't.
    let mut v = open(&p(&r("The quick brown fox jumps over the lazy dog today")));
    tracked(&mut v);
    becomes(
        &mut v,
        "The slow red fox jumps over the lazy cat today",
        "The [-quick brown][+slow red] fox jumps over the lazy [-dog][+cat] today|",
    );

    // What stands out stays in one that's all new.
    let mut v = open(&p(&[r("In short, the "), b("total cost"), r(" went up a lot")].concat()));
    becomes(&mut v, "Nobody expected a total cost like this one", "Nobody expected a *total cost* like this one|");
}

#[test]
fn what_the_new_text_leaves_out_stays_where_its_place_is_certain() {
    let body = p(&[r("It costs more"), note(1), r(" in June. We pay later."), note(2), r(" That is all.")].concat());
    for (new, says, kept, gone) in [
        // Beside a word that stays, or at the end of what's replaced.
        ("It costs more in July. We pay later. That is all.", "It costs more^1 in July. We pay later.^2 That is all.|", 2, 0),
        ("It costs less in June. We pay later. That is all.", "It costs less^1 in June. We pay later.^2 That is all.|", 2, 0),
        // Its sentence goes.
        ("It costs more[footnote 1] in June. That is all.", "It costs more^1 in June. That is all.|", 0, 1),
        // Nothing else is left out.
        ("It costs more[footnote 1] in June. We pay later. That is all.", "It costs more^1 in June. We pay later. That is all.|", 0, 1),
        ("", "|", 0, 2),
    ] {
        let mut v = open(&body);
        let done = becomes(&mut v, new, says);
        assert_eq!((done.kept.len(), done.gone.len()), (kept, gone), "{new}: {done:?}");
    }
    // A note that's deleted with tracking on is there until that's accepted.
    let mut v = open(&body);
    tracked(&mut v);
    becomes(&mut v, "It costs more[footnote 1] in June. That is all.", "It costs more^1 in June. [-We pay later.][-^2][- ]That is all.|");
    assert_eq!(read(&v), "It costs more[footnote 1] in June. That is all.");
}

#[test]
fn the_page_is_told_what_was_done_or_why_not() {
    let mut v = open(&terms());
    let draft = |text: &str| {
        let shown = objects(&open(&terms()), &Path::top(0));
        serde_json::json!({ "container": [], "from": 0, "to": 0, "shown": [shown], "lines": [{ "text": text }] })
    };
    let told = on_demand::rewrite_paragraphs(&mut v, &draft(&TERMS.replace("4.2", "5")));
    assert_eq!(told, serde_json::json!({ "why": "words", "what": "4.2" }));
    let told = on_demand::rewrite_paragraphs(&mut v, &draft(&TERMS.replace("30", "45").replace("[footnote 1]", "")));
    let says = serde_json::json!({ "lines": [[0, 0, false]], "end": 0, "kept": ["[footnote 1]"], "floating": [], "gone": [] });
    assert_eq!(told, says);
    assert!(read(&v).contains("45 days[footnote 1]"));
    assert_eq!(on_demand::rewrite_paragraphs(&mut v, &serde_json::json!({ "from": -1 })), serde_json::Value::Null);
}

#[test]
fn what_goes_beside_something_that_stays_goes() {
    for (body, new, says) in [
        (vec![r("Costs rose"), note(1), r(", then fell.")], "Costs rose then fell.", "Costs rose^1 then fell.|"),
        (vec![r("Cost ("), note(1), r(") rose")], "Cost rose", "Cost ^1rose|"),
        (vec![r("Figure "), field("SEQ a", "3"), r(".1 shows it")], "Figure 3.2 shows it", "Figure {:3}.2 shows it|"),
        (vec![r("Put [picture] here")], "Insert your own [picture] somewhere nice", "Insert your own [picture] somewhere nice|"),
    ] {
        becomes(&mut open(&p(&body.concat())), new, says);
    }
    let paged = "<w:p><w:pPr><w:pageBreakBefore/></w:pPr>";
    becomes(&mut open(&format!("{paged}{}</w:p>", r("- Chapter"))), "Chapter", "Chapter|");
    // So does the end of a paragraph, and the lines after it know where they are.
    let body = [p(&[r("Costs rose"), note(1)].concat()), p(&r(" and fell")), p(&r("The end"))].concat();
    let done = becomes(&mut open(&body), "Costs rose and dropped\nThe end", "Costs rose^1 and dropped|The end|");
    assert_eq!(done.lines, [Some((0, 0, false)), Some((1, 1, false))]);
}

#[test]
fn what_cant_be_kept_is_refused() {
    let sdt = |pr: &str, inside: &str| format!("<w:sdt><w:sdtPr>{pr}</w:sdtPr><w:sdtContent>{inside}</w:sdtContent></w:sdt>");
    let noted = p(&[r("The costs"), note(1), r(" rise now"), note(2), r(".")].concat());
    let named = p(&[r("Client: "), sdt(r#"<w:id w:val="5"/>"#, &r("Bob Jones")), r(" of Leeds")].concat());
    let unfilled = p(&[r("Client: "), sdt(r#"<w:id w:val="5"/><w:showingPlcHdr/>"#, &r("Your name")), r(" of Leeds")].concat());
    for (body, new, why) in [
        (&noted, "Our expenses climb today[footnote 2].", Refusal::Place("[footnote 1]".into())),
        (&noted, "The costs[footnote 2] rise now[footnote 1].", Refusal::Moved("[footnote 1]".into())),
        (&noted, "The costs[footnote 1] rise now[footnote 1][footnote 2].", Refusal::Moved("[footnote 1]".into())),
        (&noted, "The costs[footnote 1] rise[footnote 3] now[footnote 2].", Refusal::Unknown("[footnote 3]".into())),
        (&terms(), &TERMS.replace("4.2", "5"), Refusal::Words("4.2".into())),
        (&terms(), &TERMS.replace("of signing, as", "from then, as"), Refusal::Within("signing".into())),
        (&named, "Our other customer is from Leeds", Refusal::Within("Bob Jones".into())),
        (&unfilled, "Client: Ann of Leeds", Refusal::Prompt("Your name".into())),
        (&format!("{}{}", p(&note(1)), p(&r("An old mill"))), "Somewhere else", Refusal::Place("[footnote 1]".into())),
    ] {
        let mut v = open(body);
        let was = (shown(&mut v), v.revision);
        let last = v.body().len() as u32 - 1;
        let got = rewrite(&mut v, 0, last, new);
        // (Which of two notes moved is a matter of taste.)
        let same = matches!((&got, &why), (Err(Refusal::Moved(_)), Refusal::Moved(_))) || got == Err(why.clone());
        assert!(same, "{new}: {got:?}, not {why:?}");
        assert_eq!((shown(&mut v), v.revision), was, "{new}");
        assert!(!v.can_undo());
    }
    // Words in a control change, and it's a control still.
    becomes(&mut open(&named), "Client: Bob Smith of Leeds", "Client: «Bob Smith» of Leeds|");
    becomes(&mut open(&named), "Client: Ann of Leeds", "Client: «Ann» of Leeds|");
    becomes(&mut open(&named), "Client of Leeds", "Client of Leeds|");
}

#[test]
fn part_of_a_word_can_be_in_something() {
    let linked = p(&[r("See "), link("Jones"), r("'s house and the Jones's car")].concat());
    becomes(&mut open(&linked), "See Jones's house and our Jones's car", "See <Jones>'s house and our Jones's car|");
    becomes(&mut open(&linked), "See Smith's house and the Jones's car", "See <Smith>'s house and the Jones's car|");
    let held = r#"<w:sdt><w:sdtPr><w:id w:val="5"/></w:sdtPr><w:sdtContent>"#;
    let named = p(&[r("Client: "), held.into(), r("Jones"), "</w:sdtContent></w:sdt>".into(), r("'s house")].concat());
    becomes(&mut open(&named), "Client: Smith's house", "Client: «Smith»'s house|");
    let plural = p(&[r("All "), link("API"), r("s work")].concat());
    becomes(&mut open(&plural), "Some APIs work", "Some <API>s work|");
    assert_eq!(rewrite(&mut open(&plural), 0, 0, "All tools work"), Err(Refusal::Within("API".into())));
}

#[test]
fn a_field_isnt_taken_for_the_same_words_elsewhere() {
    let body = p(&[r("On page "), field("PAGEREF a", "4"), r(" we list 4 options.")].concat());
    becomes(&mut open(&body), "On page 4 we have 4 options.", "On page {:4} we have 4 options.|");
    assert_eq!(rewrite(&mut open(&body), 0, 0, "We list 4 options."), Err(Refusal::Words("4".into())));
    becomes(&mut open(&body), "On page we list 4 options.", "On page we list 4 options.|");
}

#[test]
fn a_page_setting_isnt_text() {
    let paged = |inside: &str| format!("<w:p><w:pPr><w:pageBreakBefore/></w:pPr>{inside}</w:p>");
    let body = [p(&r("One")), paged(&r("Chapter 2"))].concat();
    for new in ["One\n[page break]Chapter two", "One\nChapter two"] {
        let done = becomes(&mut open(&body), new, "One|Chapter two|");
        assert!(done.kept.is_empty() && done.gone.is_empty() && done.floating.is_empty());
    }
    becomes(&mut open(&paged("")), "[page break]Hello", "Hello|");
    // The setting goes where the new text has it.
    let mut v = open(&body);
    becomes(&mut v, "[page break]One\nChapter 2", "One|Chapter 2|");
    let starts = |v: &WordView| v.body().iter().map(|b| matches!(b, Block::Paragraph(p) if v.starts_page(p))).collect::<Vec<_>>();
    assert_eq!(starts(&v), [true, false]);
    for tracking in [false, true] {
        for (new, says) in [("[page break]Intro\nChapter 2", [false, true, false]), ("Intro\n[page break]Chapter 2", [false, false, true])]
        {
            let mut v = open(&body);
            if tracking {
                tracked(&mut v);
            }
            rewrite(&mut v, 1, 1, new).unwrap();
            assert_eq!((read(&v).as_str(), starts(&v)), ("One\nIntro\nChapter 2", says.to_vec()), "{tracking} {new}");
            if tracking {
                v.resolve_revisions(false);
            } else {
                v.undo();
            }
            assert_eq!((read(&v).as_str(), starts(&v)), ("One\nChapter 2", vec![false, true]), "{tracking} {new}");
        }
    }
    assert_eq!(rewrite(&mut open(&body), 0, 0, "One[page break]"), Err(Refusal::Unknown("[page break]".into())));
    assert_eq!(rewrite(&mut open(&body), 0, 0, "One [picture]"), Err(Refusal::Unknown("[picture]".into())));
}

#[test]
fn a_refused_rewrite_leaves_the_change_before_it() {
    let locked = r#"<w:sdt><w:sdtPr><w:id w:val="5"/><w:lock w:val="contentLocked"/></w:sdtPr><w:sdtContent><w:p/></w:sdtContent></w:sdt>"#;
    let mut v = open(&format!("{}{locked}{}", p(&r("One")), p(&r("End"))));
    rewrite(&mut v, 0, 0, "Two").unwrap();
    let (was, refused) = (shown(&mut v), v.refused());
    rewrite(&mut v, 1, 1, "Filled").unwrap();
    assert!(v.refused() > refused);
    assert_eq!(shown(&mut v), was);
    assert!(was.starts_with("Two|"));
}

#[test]
fn marks_nobody_sees_stay() {
    let titled = p(&bookmark(1, &r("Results")));
    becomes(&mut open(&titled), "Final results", "(Final results)|");
    becomes(&mut open(&titled), "Results of May", "(Results of May)|");
    // A new paragraph beside it isn't part of it.
    becomes(&mut open(&titled), "Results\nNew one", "(Results)|New one|");
    becomes(&mut open(&titled), "New one\nResults", "New one|(Results)|");
    becomes(&mut open(&titled), "Findings\nA new paragraph", "(Findings)|A new paragraph|");
    let mut v = open(&titled);
    tracked(&mut v);
    becomes(&mut v, "Findings\nA new paragraph", "([-Results][+Findings])[+|][+A new paragraph]|");
    let body = p(&[r("See "), bookmark(1, &r("the table")), r(" below")].concat());
    becomes(&mut open(&body), "See a chart below", "See (a chart) below|");
    becomes(&mut open(&body), "See the table now below", "See (the table) now below|");
    // A field keeps its marks when text goes in right after it, and the words it's part of are still one.
    let body = p(&[r("Fig"), field("SEQ Figure", "1"), r(" shows it")].concat());
    becomes(&mut open(&body), "Fig1 here shows it", "Fig{:1} here shows it|");
    becomes(&mut open(&body), "Fig1 shows all", "Fig{:1} shows all|");
    // A field that only goes takes its marks along.
    let body = p(&[r("It works (see "), field("REF a", "Figure 1"), r(") now")].concat());
    let done = becomes(&mut open(&body), "It works now", "It works now|");
    assert_eq!(done.gone, ["Figure 1"]);
    let mut v = open(&body);
    tracked(&mut v);
    rewrite(&mut v, 0, 0, "It works now").unwrap();
    assert_eq!(read(&v), "It works now");
    // A link that's a field is text someone wrote.
    let body = p(&[r("See "), field(r#"HYPERLINK "https://example.com""#, "our old site"), r(" too")].concat());
    becomes(&mut open(&body), "See our new site too", "See {:our new site} too|");
    becomes(&mut open(&body), "See the page too", "See {:the page} too|");
}

#[test]
fn paragraphs_keep_what_is_theirs() {
    let styled = |style: &str, inside: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr>{inside}</w:p>"#);
    let body =
        [styled("Heading1", &r("Plan")), styled("Quote", &[b("Costs"), r(" went up")].concat()), p(&[r("We wait"), note(1)].concat())]
            .concat();
    let styles = |v: &WordView| {
        let of = |b: &Block| if let Block::Paragraph(p) = b { p.props.style.clone().unwrap_or_default() } else { String::new() };
        v.body().iter().map(of).collect::<Vec<_>>()
    };
    let mut v = open(&body);
    let done = becomes(&mut v, "Our plan\nCosts went down\nWe wait[footnote 1] for it", "Our plan|*Costs* went down|We wait^1 for it|");
    assert_eq!(styles(&v), ["Heading1", "Quote", ""]);
    assert_eq!(done.lines, [Some((0, 0, false)), Some((1, 1, false)), Some((2, 2, false))]);

    // One put in between, one taken out, one cut in two and two made one.
    let mut v = open(&body);
    let done = becomes(&mut v, "Plan\nCosts went up\nA new one\nWe wait[footnote 1]", "Plan|*Costs* went up|A new one|We wait^1|");
    assert_eq!(done.lines, [Some((0, 0, false)), Some((1, 1, false)), Some((2, 2, true)), Some((3, 3, false))]);
    assert_eq!(styles(&v), ["Heading1", "Quote", "Quote", ""]);
    let mut v = open(&body);
    becomes(&mut v, "Plan\nWe wait[footnote 1]", "Plan|We wait^1|");
    assert_eq!(styles(&v), ["Heading1", ""]);
    becomes(
        &mut open(&body),
        "Plan\nCosts\nwent up\nWe wait[footnote 1]",
        "Plan|*Costs*| went up|We wait^1|".replace("| went", "|went").as_str(),
    );
    becomes(&mut open(&body), "Plan\nCosts went up. We wait[footnote 1]", "Plan|*Costs* went up. We wait^1|");

    // Tracked, the paragraphs that go are still there, and the lines know where they are.
    let mut v = open(&body);
    tracked(&mut v);
    let done = becomes(&mut v, "Plan\nWe wait[footnote 1] now", "Plan[-|][-*Costs* went up]|We wait^1[+ now]|");
    assert_eq!(done.lines, [Some((0, 1, false)), Some((2, 2, false))]);

    // Ones that stay don't take the look of the one before them that goes, or of one that comes.
    let shaded = |style: &str, inside: &str| format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/><w:keepNext/></w:pPr>{inside}</w:p>"#);
    let looks = |v: &WordView| {
        let of = |b: &Block| {
            let Block::Paragraph(p) = b else { panic!() };
            let keeps = p.origin.get().is_some_and(|o| o.path(ns::W, &["pPr", "keepNext"]).is_some());
            format!("{}{}", p.props.style.clone().unwrap_or_default(), if keeps { "+" } else { "" })
        };
        v.body().iter().map(of).collect::<Vec<_>>()
    };
    let body = [styled("Quote", &r("Plan")), shaded("Heading1", &[b("Costs"), r(" went up")].concat()), p(&r("End"))].concat();
    for tracking in [false, true] {
        let mut v = open(&body);
        if tracking {
            tracked(&mut v);
        }
        let done = rewrite(&mut v, 0, 2, "Costs went up\nEnd").unwrap();
        assert_eq!(done.lines[0], Some((0, u32::from(tracking), false)));
        v.resolve_revisions(true);
        assert_eq!((read(&v), looks(&v)), ("Costs went up\nEnd".into(), vec!["Heading1+".into(), String::new()]), "{tracking}");

        let mut v = open(&body);
        if tracking {
            tracked(&mut v);
        }
        let (was, ids) = (shown(&mut v), v.paragraph_states());
        let done = rewrite(&mut v, 1, 1, "A new one\nAnd more\nCosts went up").unwrap();
        assert_eq!(done.lines.iter().map(|l| l.unwrap().2).collect::<Vec<_>>(), [true, true, false], "{tracking}");
        assert_eq!(looks(&v), ["Quote", "Heading1", "Heading1", "Heading1+", ""], "{tracking}");
        let now = v.paragraph_states();
        assert_eq!((&now[3].0, now.len()), (&ids[1].0, 5), "its id stays with its text");
        // Rejecting it leaves what there was.
        if tracking {
            v.resolve_revisions(false);
            assert_eq!((read(&v), looks(&v)), ("Plan\nCosts went up\nEnd".into(), vec!["Quote".into(), "Heading1+".into(), String::new()]));
        } else {
            v.undo();
            assert_eq!(shown(&mut v), was);
        }
    }

    // A line break in a paragraph stays one.
    let broken = p(&[r("One"), "<w:r><w:br/></w:r>".into(), r("two")].concat());
    let mut v = open(&broken);
    let done = becomes(&mut v, "One\ntwo and three", "One/two and three|");
    assert_eq!(done.lines, [Some((0, 0, false)), None]);
    // An empty one is filled.
    becomes(&mut open(&p("")), "Hello\nthere", "Hello|there|");
}

#[test]
fn comments_stay_on_their_words() {
    let mut v = open(&terms());
    for (from, says) in [(4, "total cost"), (18, "due within")] {
        let at = serde_json::json!({ "path": [0], "start": from, "end": from + says.len() });
        let note = serde_json::json!({ "do": "add", "at": at, "author": "Bo", "date": "2026-12-01T09:30:00Z", "text": "Why?" });
        assert!(v.comment(note).is_some());
    }
    // The text each is on now.
    let on = |v: &WordView| {
        let Block::Paragraph(p) = &v.body()[0] else { panic!() };
        let text: Vec<u16> = text::flat(p).text.encode_utf16().collect();
        let all = v.comments().unwrap();
        let of = |c: &serde_json::Value| {
            let at = |k: usize| c["at"][0][k].as_u64().unwrap() as usize;
            String::from_utf16(&text[at(1)..at(2)]).unwrap()
        };
        all.as_array().unwrap().iter().map(of).collect::<Vec<_>>()
    };
    assert_eq!(on(&v), ["total cost", "due within"]);
    rewrite(&mut v, 0, 0, &TERMS.replace("The", "Our whole").replace("30", "45").replace("on d", "after d")).unwrap();
    assert_eq!(on(&v), ["total cost", "due within"]);
}

#[test]
fn a_locked_control_stops_all_of_it() {
    let locked = r#"<w:sdt><w:sdtPr><w:id w:val="5"/><w:lock w:val="contentLocked"/></w:sdtPr><w:sdtContent>"#;
    let body = p(&[r("The client is "), locked.into(), r("Bob Jones"), "</w:sdtContent></w:sdt>".into(), r(" of Leeds, for now")].concat());
    let mut v = open(&body);
    let was = shown(&mut v);
    let refused = v.refused();
    rewrite(&mut v, 0, 0, "The client is Bob Smith of Leeds, for good").unwrap();
    assert!(v.refused() > refused);
    assert_eq!(shown(&mut v), was);
    // What isn't in it can change.
    becomes(&mut v, "The client is Bob Jones of York, for now", "The client is «Bob Jones» of York, for now|");
}

#[test]
fn lists_sections_and_cells_stay_what_they_are() {
    let listed = |inside: &str| format!(r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>{inside}</w:p>"#);
    let has = |v: &WordView, i: usize, name: &str| {
        let Block::Paragraph(p) = &v.body()[i] else { panic!() };
        p.origin.get().is_some_and(|o| o.path(ns::W, &["pPr", name]).is_some())
    };
    let mut v = open(&[listed(&r("Eggs")), listed(&r("Milk"))].concat());
    becomes(&mut v, "Eggs\nBread\nOat milk", "Eggs|Bread|Oat milk|");
    assert!((0..3).all(|i| has(&v, i, "numPr")));

    let ends = r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="15840" w:h="12240"/></w:sectPr></w:pPr><w:r><w:t>Wide page</w:t></w:r></w:p>"#;
    let mut v = open(&format!("{ends}{}", p(&r("After"))));
    rewrite(&mut v, 0, 0, "Wide page\nand more of it").unwrap();
    assert_eq!(read(&v), "Wide page\nand more of it\nAfter");
    assert_eq!([0, 1, 2].map(|i| has(&v, i, "sectPr")), [false, true, false]);

    let cell = format!(
        "<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"4000\"/></w:tblGrid><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>{}",
        p(&[b("Name"), r(" of it")].concat()),
        p("")
    );
    let mut v = open(&cell);
    let shown_in = vec![Vec::new()];
    let d = Rewrite {
        container: vec![0, 0, 0],
        from: 0,
        to: 0,
        shown: shown_in,
        lines: vec![Line { text: "Name of all".into(), styled: true }],
    };
    assert_eq!(v.rewrite(&d).unwrap().lines, [Some((0, 0, false))]);
    assert_eq!(shown(&mut v), "#*Name* of all|#|");
}

#[test]
fn a_long_text_is_compared_by_sentence() {
    let sentence = |i: usize| format!("Number {i} says that the {} of it all is a matter of {} taste. ", i * 7, i * 13);
    let long: String = (0..400).map(sentence).collect();
    let mut v = open(&p(&[b("First"), r(" "), r(&long)].concat()));
    let new = format!("First {}", long.replace("Number 9 says", "Number 9 thinks").replace("Number 390 says", "Number 390 thinks"));
    tracked(&mut v);
    rewrite(&mut v, 0, 0, &new).unwrap();
    assert_eq!((read(&v), v.revisions().len()), (new, 4));
}

fn room(body: &str, n: usize) -> TestRoom<WordView> {
    let bytes = open(body).save().unwrap();
    TestRoom::from_views((0..n).map(|_| WordView::open(&bytes).unwrap()).collect())
}

fn types(v: &mut WordView, after: &str, text: &str) {
    let at = (0..v.body().len() as u32).find_map(|i| {
        let Some(Block::Paragraph(p)) = v.body().get(i as usize) else { return None };
        text::flat(p).text.find(after).map(|at| Pos::new(Path::top(i), (at + after.len()) as u32))
    });
    v.set_selection(Selection::caret(at.unwrap()));
    v.insert_text(text);
}

#[test]
fn what_someone_types_between_two_changes_stays() {
    for first in [0, 1] {
        for tracking in [false, true] {
            let mut room = room(&terms(), 2);
            if tracking {
                tracked(&mut room.views[0]);
            }
            let new = TERMS.replace("30", "45").replace("on d", "after d");
            rewrite(&mut room.views[0], 0, 0, &new).unwrap();
            types(&mut room.views[1], "of ", "the ");
            room.send(first);
            room.send(1 - first);
            room.sync();
            let both = new.replace("of signing", "of the signing");
            for v in &room.views {
                assert_eq!(read(v), both, "{first} {tracking}");
                assert_eq!(v.collab_lost(), serde_json::json!([]));
            }
            let all: Vec<String> = room.views.iter_mut().map(shown).collect();
            assert_eq!(all[0], all[1]);
            // Its undo leaves what they typed.
            assert!(room.views[0].undo());
            room.sync();
            assert_eq!(read(&room.views[1]), TERMS.replace("of signing", "of the signing"), "{first} {tracking}");
        }
    }
    // Someone else changed the same words: one of the two is lost, and who made it hears.
    let mut room = room(&terms(), 2);
    rewrite(&mut room.views[0], 0, 0, &TERMS.replace("30", "45")).unwrap();
    types(&mut room.views[1], "within 3", "5");
    room.send(1);
    room.send(0);
    room.sync();
    assert_eq!(read(&room.views[0]), read(&room.views[1]));
    assert!(read(&room.views[0]).contains("350 days"));
    assert_eq!(room.views[0].collab_lost().as_array().unwrap().len(), 1);
}

#[test]
fn random_rewrites_say_what_was_asked_in_every_copy() {
    const WORDS: [&str; 12] = ["the", "cost", "of", "a", "house", "in", "May", "went", "up", "so", "we", "wait"];
    let rounds: u64 = std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(150);
    office_engine::testing::each_case(0..rounds, |seed| {
        let mut n = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut any = |of: usize| {
            n ^= n << 13;
            n ^= n >> 7;
            n ^= n << 17;
            (n >> 20) as usize % of
        };
        let mut body = String::new();
        for k in 0..3 {
            let mut inside = String::new();
            for i in 0..4 + any(8) {
                let word = format!("{}{}", WORDS[any(WORDS.len())], [" ", " ", ", "][any(3)]);
                inside += &match any(8) {
                    0 => b(&word),
                    1 => link(&word),
                    2 => bookmark(10 * k + i as u32, &r(&word)),
                    3 => field("REF x", "zq") + &r(" "),
                    _ => r(&word),
                };
            }
            let setting = ["", "<w:pPr><w:pageBreakBefore/></w:pPr>", "<w:pPr><w:keepNext/></w:pPr>"][any(3)];
            body += &p(&format!("{setting}{inside}{}", note(k + 1)));
        }
        let mut room = room(&body, 2);
        if any(2) == 0 {
            tracked(&mut room.views[0]);
        }
        for _ in 0..3 {
            let v = &mut room.views[0];
            let last = v.body().len() as u32 - 1;
            // A few words of what's there changed, taken out and put in, and the marks of its notes left alone.
            let mut words: Vec<String> = office_engine::para::words(&reads(v, &[], 0, last)).into_iter().map(str::to_string).collect();
            for _ in 0..1 + any(6) {
                let at = any(words.len());
                let note = matches!(&*words[at], "[" | "]" | "footnote" | "1" | "2" | "3") || at > 0 && words[at - 1] == "footnote";
                if note || words[at] == "\n" && any(4) > 0 {
                    continue;
                }
                match any(4) {
                    0 => drop(words.remove(at)),
                    1 => words.insert(at, format!("{}\n", WORDS[any(WORDS.len())])),
                    _ => words[at] = WORDS[any(WORDS.len())].to_string(),
                }
            }
            let new = words.concat();
            let was = shown(v);
            match rewrite(v, 0, last, &new) {
                Ok(done) => {
                    let now = v.body().len() as u32 - 1;
                    // (Paragraphs with a tracked deletion between them read as two here.)
                    let plain = |t: &str| t.replace('\n', "");
                    assert_eq!(plain(&reads(v, &[], 0, now)), plain(&new), "{seed}: {done:?}\n{was}");
                    assert_eq!(done.lines.len(), new.split('\n').count(), "{seed}");
                    assert!(done.lines.iter().all(Option::is_some), "{seed}: {done:?}");
                }
                Err(why) => assert_eq!(shown(v), was, "{seed}: {why:?}"),
            }
            let other = &mut room.views[1];
            let block = any(other.body().len()) as u32;
            let len = text::len(pos::para(other.body(), &Path::top(block)).unwrap());
            other.set_selection(Selection::caret(Pos::new(Path::top(block), any(len as usize + 1) as u32)));
            other.insert_text("zz ");
            let first = any(2);
            room.send(first);
            room.send(1 - first);
            room.sync();
            let all: Vec<String> = room.views.iter_mut().map(shown).collect();
            assert_eq!(all[0], all[1], "{seed}");
        }
        while room.views[0].undo() {
            room.sync();
        }
        let all: Vec<String> = room.views.iter_mut().map(shown).collect();
        assert_eq!(all[0], all[1], "{seed}");
    });
}
