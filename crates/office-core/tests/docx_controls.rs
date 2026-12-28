//! Content controls are read open and saved as they were.

use office_core::formats::docx::controls;
use office_core::model::{Block, Body, Inline};
use office_core::opc::Package;
use office_core::xml::{ns, Element};
use office_core::{Compiler, Kind};

fn package(body: &str) -> Vec<u8> {
    let blank = office_core::model::Document::new(Kind::Word);
    let mut pkg = Package::read(&Compiler::new().write(&blank, Kind::Word).unwrap()).unwrap();
    let xml = format!(
        r#"<w:document xmlns:w="{}" xmlns:w14="{}" xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml" xmlns:m="{}"><w:body>{body}</w:body></w:document>"#,
        ns::W,
        ns::W14,
        ns::M
    );
    pkg.replace("word/document.xml", xml.into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

fn body_of(bytes: &[u8]) -> Element {
    Package::read(bytes).unwrap().xml("word/document.xml").unwrap().root.child(ns::W, "body").unwrap().clone()
}

fn round_trip(body: &str, change: impl FnOnce(&mut Vec<Block>)) -> (Element, Element) {
    let bytes = package(body);
    let mut doc = Compiler::new().read(&bytes, Some("a.docx")).unwrap();
    let Body::Flow { blocks } = &mut doc.body else { unreachable!() };
    change(blocks);
    (body_of(&bytes), body_of(&Compiler::new().write(&doc, Kind::Word).unwrap()))
}

fn r(t: &str) -> String {
    format!("<w:r><w:t>{t}</w:t></w:r>")
}
fn p(inside: &str) -> String {
    format!("<w:p>{inside}</w:p>")
}
fn sdt(pr: &str, inside: &str) -> String {
    format!("<w:sdt><w:sdtPr>{pr}</w:sdtPr><w:sdtEndPr/><w:sdtContent>{inside}</w:sdtContent></w:sdt>")
}
const BOUND: &str = r#"<w:showingPlcHdr/><w:dataBinding w:xpath="/a" w:storeItemID="{1}"/><w:text/>"#;

#[test]
fn controls_at_every_level_come_back_as_they_were() {
    let cell = |t: &str| format!("<w:tc><w:tcPr/>{}</w:tc>", p(&r(t)));
    let date = r#"<w:id w:val="-5"/><w:date w:fullDate="2020-01-02T00:00:00Z"><w:dateFormat w:val="d/M/yyyy"/></w:date>"#;
    let link = format!(r#"<w:hyperlink w:anchor="x">{}</w:hyperlink>"#, r("linked"));
    let cases = [
        p(&(r("a") + &sdt(BOUND, &(r("b") + &sdt(date, &r("c")))) + &r("d"))),
        p(&(sdt("", &r("one")) + &sdt("", &r("two")) + &sdt("", ""))),
        p(&(link.clone() + &sdt("<w:text/>", &link) + &link)),
        sdt(
            "<w:alias w:val=\"A\"/>",
            &(p(&r("x")) + &sdt("", &p(&r("y"))) + r#"<w:bookmarkStart w:id="1" w:name="b"/><w:bookmarkEnd w:id="1"/>"# + &p(&r("z"))),
        ) + &sdt("", &p(&r("next"))),
        format!(
            "<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"9\"/><w:gridCol w:w=\"9\"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl>",
            sdt(date, &cell("in")),
            cell("out")
        ) + &p(""),
        format!(
            "<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"9\"/></w:tblGrid><w:tr>{}</w:tr></w:tbl>",
            sdt("", &sdt(date, &format!("<w:tc><w:tcPr/>{}</w:tc>", sdt("", &p(&r("deep"))))))
        ) + &p(""),
        r#"<w:customXml w:element="part"><w:customXmlPr/>"#.to_string() + &p(&r("custom")) + "</w:customXml>",
        p(&sdt("<w:citation/>", &r("(Doe)"))),
        sdt(r#"<w:docPartObj><w:docPartGallery w:val="Table of Contents"/></w:docPartObj>"#, &p(&r("Contents"))),
        p(&sdt("", "<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>")),
    ];
    for case in cases {
        let (was, now) = round_trip(&case, |_| {});
        assert_eq!(was.to_xml_string(), now.to_xml_string());
    }
}

#[test]
fn an_edited_control_lets_go_of_what_it_was_copied_from() {
    let type_in = |blocks: &mut Vec<Block>| {
        let Block::Paragraph(p) = &mut blocks[0] else { unreachable!() };
        p.content.iter_mut().for_each(|i| {
            if let Inline::Text(t) = i {
                t.text = "typed".into()
            }
        });
    };
    for case in [p(&sdt(BOUND, &r("prompt"))), sdt(BOUND, &p(&r("prompt")))] {
        let (_, now) = round_trip(&case, type_in);
        let pr = now.descendant(ns::W, "sdtPr").unwrap();
        assert_eq!(pr.elements().map(|e| &*e.local).collect::<Vec<_>>(), ["text"]);
        assert_eq!(now.descendant(ns::W, "sdtContent").unwrap().text(), "typed");
    }
}

#[test]
fn text_in_a_control_is_text_and_blocks_say_which_they_are_in() {
    let bytes = package(&(p(&(r("a") + &sdt("<w:text/>", &r("b")))) + &sdt("", &(p(&r("x")) + &p(&r("y")))) + &p(&r("z"))));
    let doc = Compiler::new().read(&bytes, Some("a.docx")).unwrap();
    let Body::Flow { blocks } = &doc.body else { unreachable!() };
    let Block::Paragraph(first) = &blocks[0] else { unreachable!() };
    assert_eq!(first.plain_text(), "ab");
    let start = first.content.iter().find_map(controls::starts).unwrap();
    assert_eq!(first.content.iter().find_map(controls::ends), controls::key(start));
    let held: Vec<Vec<_>> = blocks.iter().map(|b| controls::held(b).filter_map(controls::key).collect()).collect();
    assert_eq!(held, [vec![], vec!["2"], vec!["2"], vec![]]);
}

#[test]
fn a_mark_that_was_sent_reads_the_same() {
    let mut el = Element::new(ns::W, "sdt").with_child(Element::new(ns::W, "sdtPr"));
    controls::set_key(&mut el, "1");
    let sent = el.to_xml_string();
    assert_eq!(office_core::xml::parse_element(&sent).unwrap().to_xml_string(), sent);
}

#[test]
fn a_check_box_says_what_its_markup_is_wherever_it_is() {
    let check = r#"<w14:checkbox><w14:checked w14:val="0"/></w14:checkbox>"#;
    for case in
        [p(&sdt(check, &r("x"))), format!("<w:tbl><w:tblPr/><w:tr>{}</w:tr></w:tbl>", sdt(check, &format!("<w:tc>{}</w:tc>", p(&r("x")))))]
    {
        let xml =
            office_core::xml::parse_element(&format!(r#"<w:hdr xmlns:w="{}" xmlns:w14="{}">{case}</w:hdr>"#, ns::W, ns::W14)).unwrap();
        let mut root = Element { attrs: Vec::new(), ..xml };
        office_core::formats::docx::declare_para_ids(&mut root);
        assert_eq!(root.attr_ns(ns::MC, "Ignorable"), Some("w14"), "{case}");
    }
}
