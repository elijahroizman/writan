//! Citations, sources and bibliographies: what putting them in, changing them and taking them out does to the file.

use office_engine::collab;
use office_engine::measure::FixedMeasurer;
use office_engine::pos::{Path, Pos, Selection};
use serde_json::{json, Value};

use super::toc_tests::{caret, doc, para, run, saved, update};
use super::*;

fn act(v: &mut WordView, draft: Value) -> bool {
    on_demand::change_references(v, &mut FixedMeasurer::default(), &draft)
}

fn cites(v: &WordView) -> Value {
    serde_json::from_str::<Value>(&on_demand::references(v).unwrap()).unwrap()["cites"].clone()
}

/// What each paragraph shows, those in content controls too.
fn shown(v: &WordView) -> Vec<String> {
    v.body_paras().0.iter().map(|(_, p, _)| resolve::text_with_page_fields(p)).filter(|t| !t.is_empty()).collect()
}

fn part(v: &mut WordView, name: &str) -> String {
    let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    if pkg.has(name) {
        pkg.xml(name).unwrap().root.to_xml_string()
    } else {
        String::new()
    }
}

fn baker() -> Value {
    json!({
        "kind": "Book",
        "names": { "Author": [["Baker", "Anna", ""]] },
        "fields": { "Title": "The Art of Pizza", "Year": "2010", "City": "Naples", "Publisher": "Forno Press" },
    })
}

fn evans() -> Value {
    json!({
        "kind": "JournalArticle",
        "names": { "Author": [["Evans", "Ruth", ""]] },
        "fields": { "Title": "Yeast at Altitude", "JournalName": "Dough Review", "Year": "2019", "Volume": "7", "Issue": "2", "Pages": "15-29" },
    })
}

fn text() -> WordView {
    doc(&["One", "Two", "End"].map(|t| para("Normal", &run(t))).concat())
}

#[test]
fn a_source_is_cited_and_listed_as_word_does() {
    let mut v = text();
    let before = saved(&mut v);
    v.set_selection(caret(0, 3));
    assert!(act(&mut v, json!({ "do": "cite", "cited": [{ "pages": "50" }], "source": baker() })));
    assert_eq!(shown(&v)[0], "One(Baker, 2010, p. 50)");
    let xml = saved(&mut v);
    assert!(xml.contains(r#"<w:sdt><w:sdtPr><w:citation/></w:sdtPr><w:sdtContent>"#), "{xml}");
    assert!(xml.contains(r#" CITATION Bak10 \p 50 \l 1033 </w:instrText>"#), "{xml}");
    let sources = part(&mut v, "customXml/item1.xml");
    assert!(sources.contains(r#"SelectedStyle="\APASixthEditionOfficeOnline.xsl" StyleName="APA" Version="6""#), "{sources}");
    assert!(sources.contains("<b:Tag>Bak10</b:Tag>") || sources.contains("<Tag>Bak10</Tag>"), "{sources}");
    assert!(part(&mut v, "customXml/itemProps1.xml").contains("schemaRef"));
    let rels = part(&mut v, "customXml/_rels/item1.xml.rels") + &part(&mut v, "word/_rels/document.xml.rels");
    assert!(rels.contains("relationships/customXmlProps\"") && rels.contains("../customXml/item1.xml"), "{rels}");
    // One step, with its source.
    v.undo();
    assert_eq!((saved(&mut v), &cites(&v)["sources"]), (before, &json!([])));
    v.redo();
    assert_eq!(cites(&v)["sources"][0]["text"], "Baker, A. (2010). The Art of Pizza. Naples: Forno Press.");

    // Another source, and both in one citation; then a bibliography under a title.
    assert!(act(&mut v, json!({ "do": "source", "source": evans() })));
    v.set_selection(caret(1, 3));
    assert!(act(&mut v, json!({ "do": "cite", "cited": [{ "tag": "Eva19" }, { "tag": "Bak10", "prefix": "see " }] })));
    assert_eq!(shown(&v)[1], "Two(Evans, 2019; see Baker, 2010)");
    v.set_selection(caret(2, 3));
    assert!(act(&mut v, json!({ "do": "bibliography", "title": "References" })));
    let listed = [
        "References",
        "Baker, A. (2010). The Art of Pizza. Naples: Forno Press.",
        "Evans, R. (2019). Yeast at Altitude. Dough Review, 7(2), 15-29.",
    ];
    assert_eq!(shown(&v)[3..], listed);

    // Saved, opened again and brought up to date, nothing changes.
    let mut v = WordView::open(&v.save().unwrap()).unwrap();
    let xml = saved(&mut v);
    let done = update(&mut v);
    assert_eq!((done.citations, done.bibliographies, done.skipped), (0, 1, 0));
    assert_eq!(saved(&mut v), xml);

    // A source that changes, changes everywhere.
    let mut new = baker();
    new["fields"]["Year"] = "2011".into();
    assert!(act(&mut v, json!({ "do": "source", "source": new, "change": "Bak10" })));
    assert_eq!(shown(&v)[1], "Two(Evans, 2019; see Baker, 2011)");
    assert!(shown(&v)[4].contains("(2011)"));

    // Other styles: one with numbers in a table, and back.
    assert!(act(&mut v, json!({ "do": "citeStyle", "name": "IEEE" })));
    assert_eq!((shown(&v)[0].as_str(), shown(&v)[1].as_str()), ("One[1, p. 50]", "Two[2, 1]"));
    let xml = saved(&mut v);
    assert!(xml.contains("<w:tbl>") && xml.contains("[2] ") && xml.contains("Forno Press, 2011"), "{xml}");
    let mut v = WordView::open(&v.save().unwrap()).unwrap();
    assert_eq!(cites(&v)["style"], "IEEE");
    assert_eq!((update(&mut v).bibliographies, saved(&mut v)), (1, xml));
    assert!(act(&mut v, json!({ "do": "citeStyle", "name": "MLA" })));
    assert_eq!(shown(&v)[1], "Two(Evans; see Baker)");
    assert!(!saved(&mut v).contains("<w:tbl>"));

    // The caret at a citation has it to change or take out. A source that's cited stays.
    let end = office_engine::text::len(pos::para(v.body(), &Path::top(1)).unwrap());
    v.set_selection(caret(1, end));
    assert_eq!(cites(&v)["citation"][1]["prefix"], "see ");
    assert!(!act(&mut v, json!({ "do": "removeSource", "tag": "Eva19" })));
    assert!(act(&mut v, json!({ "do": "cite", "cited": [{ "tag": "Bak10", "noAuthor": true }], "change": true })));
    assert_eq!(shown(&v)[1], "Two(The Art of Pizza)");
    assert!(act(&mut v, json!({ "do": "removeSource", "tag": "Eva19" })));
    assert!(!shown(&v).iter().any(|l| l.contains("Evans")));
    assert!(act(&mut v, json!({ "do": "removeCitation" })));
    assert_eq!(shown(&v)[1], "Two");
    let block = v.body().iter().position(|b| matches!(b, Block::Raw { .. })).unwrap();
    assert!(v.remove_table(&mut FixedMeasurer::default(), block));
    assert_eq!(shown(&v), ["One(Baker 50)", "Two", "End"]);
}

/// The parts Word keeps sources in, for a document with this in its text.
fn with_sources(style: &str, body: &str) -> WordView {
    let mut v = doc(body);
    let b = "http://schemas.openxmlformats.org/officeDocument/2006/bibliography";
    let xml = format!(
        r#"<b:Sources xmlns:b="{b}" xmlns="{b}" {style}><b:Source><b:Tag>Ver70</b:Tag><b:SourceType>Book</b:SourceType><b:Guid>{{838DB7C0-CBED-4602-855F-AC93E135B746}}</b:Guid><b:Title>Twenty Thousand Leagues Under the Sea</b:Title><b:Year>1870</b:Year><b:Author><b:Author><b:NameList><b:Person><b:Last>Verne</b:Last><b:Middle>Gabriel</b:Middle><b:First>Jules</b:First></b:Person></b:NameList></b:Author></b:Author><b:RefOrder>1</b:RefOrder></b:Source></b:Sources>"#
    );
    let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    pkg.put_xml("customXml/item3.xml", &office_core::xml::parse(xml.as_bytes()).unwrap(), "application/xml");
    let main = pkg.main_part().unwrap();
    pkg.relate(&main, "customXml", "customXml/item3.xml").unwrap();
    WordView::open(&pkg.to_bytes().unwrap()).unwrap()
}

fn citation(instr: &str, says: &str) -> String {
    let mark = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    let code = format!(r#"<w:r><w:instrText xml:space="preserve"> {instr} </w:instrText></w:r>"#);
    let content = [mark("begin"), code, mark("separate"), run(says), mark("end")].concat();
    para("Normal", &format!("<w:sdt><w:sdtPr><w:citation/></w:sdtPr><w:sdtContent>{content}</w:sdtContent></w:sdt>"))
}

#[test]
fn sources_from_word_keep_what_isnt_shown() {
    let body = citation(r"CITATION Ver70 \l 1033", "(old)") + &citation("CITATION Else99", "(Elsewhere, 1999)");
    let mut v = with_sources(r#"SelectedStyle="\APA.XSL" StyleName="APA""#, &body);
    // One to a source that isn't in the file keeps what it says.
    let done = update(&mut v);
    assert_eq!((done.citations, done.skipped), (1, 1));
    assert_eq!(shown(&v), ["(Verne, 1870)", "(Elsewhere, 1999)"]);
    let source = &cites(&v)["sources"][0];
    assert_eq!((&source["names"], &source["cited"]), (&json!({ "Author": [["Verne", "Jules", "Gabriel"]] }), &json!(true)));
    let mut new = source.clone();
    new["fields"]["City"] = "Paris".into();
    assert!(act(&mut v, json!({ "do": "source", "source": new, "change": "Ver70" })));
    let xml = part(&mut v, "customXml/item3.xml");
    assert!(xml.contains("838DB7C0") && xml.contains("RefOrder>1<") && xml.contains("City>Paris<"), "{xml}");
    assert!(xml.contains(r#"SelectedStyle="\APA.XSL" StyleName="APA""#) && !xml.contains("Version="), "{xml}");
    assert!(part(&mut v, "customXml/item1.xml").is_empty());

    // A tag in other letters is the same source's.
    let mut v = with_sources(r#"SelectedStyle="\APA.XSL" StyleName="APA""#, &citation("CITATION VER70", "(old)"));
    v.set_selection(caret(0, 3));
    let mut now = cites(&v)["citation"].clone();
    assert_eq!(now[0]["tag"], "Ver70");
    now[0]["pages"] = "9".into();
    assert!(act(&mut v, json!({ "do": "cite", "cited": now, "change": true })));
    assert_eq!(shown(&v), ["(Verne, 1870, p. 9)"]);

    // A style that isn't followed: nothing changes.
    let mut v = with_sources(r#"SelectedStyle="\GostName.XSL" StyleName="GOST - Name Sort""#, &body);
    assert_eq!((cites(&v)["style"].clone(), update(&mut v).skipped), (Value::Null, 2));
    assert_eq!(shown(&v)[0], "(old)");
    v.set_selection(caret(0, 0));
    assert!(!act(&mut v, json!({ "do": "cite", "cited": [{ "tag": "Ver70" }] })));
}

#[test]
fn a_tracked_citation_can_be_rejected() {
    let mut v = text();
    v.set_tracking(true);
    v.set_selection(caret(0, 3));
    assert!(act(&mut v, json!({ "do": "cite", "cited": [{}], "source": baker() })));
    assert_eq!(shown(&v)[0], "One(Baker, 2010)");
    assert!(saved(&mut v).contains("<w:ins "));
    let mut v = WordView::open(&v.save().unwrap()).unwrap();
    assert_eq!(cites(&v)["sources"][0]["cited"], true);
    v.resolve_revisions(false);
    assert_eq!(shown(&v)[0], "One");
}

#[test]
fn people_cite_sources_at_once() {
    let bytes = text().save().unwrap();
    let mut room = collab::TestRoom::from_views((0..2).map(|_| WordView::open(&bytes).unwrap()).collect());
    for (i, source) in [baker(), evans()].into_iter().enumerate() {
        room.views[i].set_selection(Selection::caret(Pos::new(Path::top(i as u32), 3)));
        assert!(act(&mut room.views[i], json!({ "do": "cite", "cited": [{}], "source": source })));
    }
    room.sync();
    for v in &mut room.views {
        assert_eq!(shown(v), ["One(Baker, 2010)", "Two(Evans, 2019)", "End"]);
        assert_eq!(cites(v)["sources"].as_array().unwrap().len(), 2);
    }
    let (a, b) = (part(&mut room.views[0], "customXml/item1.xml"), part(&mut room.views[1], "customXml/item1.xml"));
    assert_eq!(a, b);
    // Different works that Word would call the same.
    for (i, title) in ["Dough", "Crust"].iter().enumerate() {
        let mut source = baker();
        (source["fields"]["Title"], source["fields"]["Year"]) = ((*title).into(), "1999".into());
        assert!(act(&mut room.views[i], json!({ "do": "source", "source": source })));
    }
    room.sync();
    for v in &mut room.views {
        let titles: Vec<String> = cites(v)["sources"].as_array().unwrap().iter().map(|s| s["fields"]["Title"].to_string()).collect();
        assert!(titles.len() == 4 && titles.contains(&"\"Dough\"".into()) && titles.contains(&"\"Crust\"".into()), "{titles:?}");
    }
    // Two fields of one source, changed at once.
    let change = |v: &mut WordView, field: &str, to: &str| {
        let mut new = cites(v)["sources"][0].clone();
        new["fields"][field] = to.into();
        let tag = new["tag"].clone();
        assert!(act(v, json!({ "do": "source", "source": new, "change": tag })));
    };
    change(&mut room.views[0], "Year", "2001");
    change(&mut room.views[1], "City", "Rome");
    room.sync();
    for v in &mut room.views {
        let fields = cites(v)["sources"][0]["fields"].clone();
        assert_eq!((&fields["Year"], &fields["City"]), (&json!("2001"), &json!("Rome")));
    }
    // One that someone has cited stays when whoever added it takes that back.
    let kept =
        cites(&room.views[1])["sources"].as_array().unwrap().iter().find(|s| s["fields"]["Title"] == "Dough").unwrap()["tag"].clone();
    room.views[1].set_selection(Selection::caret(Pos::new(Path::top(2), 3)));
    assert!(act(&mut room.views[1], json!({ "do": "cite", "cited": [{ "tag": kept }] })));
    room.sync();
    // (The change before this comes first.)
    room.views[0].undo();
    room.views[0].undo();
    room.sync();
    for v in &mut room.views {
        assert!(cites(v)["sources"].as_array().unwrap().iter().any(|s| s["tag"] == kept && s["cited"] == true), "{}", cites(v));
    }
}

#[test]
fn citations_in_boxes_and_beside_text_are_told_apart() {
    let of = |tag: &str| citation(&format!("CITATION {tag}"), "(old)");
    let boxed = |tag: &str| {
        let content = super::drawing_tests::shape(super::drawing_tests::BOX, &super::drawing_tests::boxed(&of(tag)), "");
        super::drawing_tests::anchored("", &super::drawing_tests::at(("column", 20), ("paragraph", 0)), (100, 50), &content)
    };
    let mut v =
        with_sources(r#"SelectedStyle="\APA.XSL" StyleName="APA""#, &(boxed("Ver70") + &boxed("Else99") + &para("Normal", &run("End"))));
    let done = update(&mut v);
    assert_eq!((done.citations, done.skipped), (1, 1));
    let xml = saved(&mut v);
    let (first, second) = xml.split_once("CITATION Else99").unwrap();
    assert!(first.contains("(Verne, 1870)") && second.contains("(old)"), "{xml}");

    // One that's in a longer insertion is brought up to date there, and isn't taken for all of it.
    let inside = of("Ver70")
        .replace("<w:sdt>", &format!(r#"<w:ins w:id="5" w:author="Bo">{}<w:sdt>"#, run("Before ")))
        .replace("</w:sdt>", "</w:sdt></w:ins>");
    let mut v = with_sources(r#"SelectedStyle="\APA.XSL" StyleName="APA""#, &inside);
    v.set_selection(caret(0, office_engine::text::len(pos::para(v.body(), &Path::top(0)).unwrap())));
    assert!(!act(&mut v, json!({ "do": "removeCitation" })));
    assert_eq!(update(&mut v).citations, 1);
    assert_eq!(shown(&v), ["Before (Verne, 1870)"]);
    let mut v = with_sources(r#"SelectedStyle="\APA.XSL" StyleName="APA""#, &inside.replace(&run("Before "), "<w:r><w:tab/></w:r>"));
    v.set_selection(caret(0, office_engine::text::len(pos::para(v.body(), &Path::top(0)).unwrap())));
    assert!(!act(&mut v, json!({ "do": "removeCitation" })));

    // One whose deletion is still to be accepted counts as cited.
    let mut v = with_sources(r#"SelectedStyle="\APA.XSL" StyleName="APA""#, &of("Ver70"));
    v.set_selection(caret(0, office_engine::text::len(pos::para(v.body(), &Path::top(0)).unwrap())));
    v.set_tracking(true);
    assert!(act(&mut v, json!({ "do": "removeCitation" })));
    assert!(!act(&mut v, json!({ "do": "removeSource", "tag": "Ver70" })));
}

#[test]
fn a_bibliography_without_a_title_goes_whole() {
    let mut v = text();
    assert!(act(&mut v, json!({ "do": "source", "source": baker() })));
    let before = v.body().len();
    v.set_selection(caret(1, 3));
    assert!(act(&mut v, json!({ "do": "cite", "cited": [{ "tag": "Bak10", "pages": "\"" }] })));
    assert_eq!(cites(&v)["citation"][0]["tag"], "Bak10");
    assert!(act(&mut v, json!({ "do": "bibliography", "title": "" })));
    let block = v.body().iter().position(|b| matches!(b, Block::Raw { .. })).unwrap();
    assert!(v.remove_table(&mut FixedMeasurer::default(), block));
    assert!(v.body().iter().all(|b| matches!(b, Block::Paragraph(_))) && v.body().len() <= before + 1);
}

#[test]
fn what_cant_be_cited_changes_nothing() {
    let mut v = text();
    let before = saved(&mut v);
    let mut bad = baker();
    bad["fields"]["Tag"] = "Other".into();
    for draft in [
        json!({ "do": "cite", "cited": [{ "tag": "None" }], "source": baker(), "style": "IEEE" }),
        json!({ "do": "cite", "cited": [{}], "source": bad, "style": "IEEE" }),
        json!({ "do": "cite", "cited": [{}], "source": baker(), "change": true, "style": "IEEE" }),
    ] {
        assert!(!act(&mut v, draft));
        assert_eq!((saved(&mut v), &cites(&v)["style"]), (before.clone(), &json!("APA")));
    }
}
