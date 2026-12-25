use super::*;

const WORD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="w14"><!-- a comment --><w:body><w:p><w:r><w:t xml:space="preserve"> Fish &amp; chips &lt;3 </w:t></w:r><w:hyperlink r:id="rId4"/></w:p><w:p/></w:body></w:document>"#;

#[test]
fn round_trips_a_part() {
    let doc = parse(WORD.as_bytes()).unwrap();
    let again = parse(&doc.to_bytes()).unwrap();
    assert_eq!(doc, again);
    // Prefixes, declarations and the comment are all still there.
    let out = String::from_utf8(doc.to_bytes()).unwrap();
    assert!(out.starts_with(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#));
    assert!(out.contains("<!-- a comment -->"));
    assert!(out.contains(r#"<w:t xml:space="preserve"> Fish &amp; chips &lt;3 </w:t>"#));
    assert!(out.contains(r#"mc:Ignorable="w14""#));
    assert!(out.contains("<w:p/>"));
}

#[test]
fn places_children_in_schema_order() {
    const ORDER: &[&[&str]] = &[&["xfrm"], &["prstGeom", "custGeom"], &["noFill", "solidFill"], &["ln"]];
    let mut sp = parse_element(&format!(r#"<a:spPr xmlns:a="{}"><a:prstGeom prst="rect"/><a:extLst/><a:ln/></a:spPr>"#, ns::A)).unwrap();
    sp.place(Element::new(ns::A, "solidFill"), ORDER);
    sp.place(Element::new(ns::A, "xfrm"), ORDER);
    let names: Vec<_> = sp.elements().map(|e| e.local.as_str()).collect();
    assert_eq!(names, ["xfrm", "prstGeom", "extLst", "solidFill", "ln"]);
    // Replacing a slot swaps the alternative in place.
    sp.place(Element::new(ns::A, "noFill"), ORDER);
    let names: Vec<_> = sp.elements().map(|e| e.local.as_str()).collect();
    assert_eq!(names, ["xfrm", "prstGeom", "extLst", "noFill", "ln"]);
    sp.clear(ns::A, &["noFill", "solidFill"]);
    assert_eq!(sp.elements().count(), 4);
}

#[test]
fn same_content_ignores_layout() {
    let a = parse_element("<a>\n  <b x=\"1\">\n  </b>\n  <t> </t>\n</a>").unwrap();
    let b = parse_element("<a><b x=\"1\"/><t> </t></a>").unwrap();
    let c = parse_element("<a><b x=\"1\"/><t></t></a>").unwrap();
    assert!(a.same_content(&b));
    assert!(!b.same_content(&c), "a space in text is text");
}

#[test]
fn characters_xml_cant_hold_are_left_out() {
    let el = Element::new("", "a").with_attr("", "v", "x\u{1}y").with_text("form\u{c}feed\u{b}");
    let back = parse_element(&el.to_xml_string()).unwrap();
    assert_eq!(back.attr("v"), Some("xy"));
    assert_eq!(back.text(), "formfeed");
}

#[test]
fn deepest_accepted_tree_can_be_cloned_and_written_on_a_small_stack() {
    std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(|| {
            let depth = super::parse::MAX_DEPTH;
            let source = format!("{}{}", "<a>".repeat(depth), "</a>".repeat(depth));
            let doc = super::parse(source.as_bytes()).unwrap();
            let copy = doc.clone();
            assert_eq!(copy.root.text(), "");
            assert!(super::parse(&copy.to_bytes()).is_ok());
        })
        .unwrap()
        .join()
        .unwrap();
}
