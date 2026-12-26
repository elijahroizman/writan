//! Small `.odt` and `.odp` files written here, and what's in the converted ones.

use std::io::{Cursor, Read, Write};

use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::convert_bytes;

const NAMESPACES: &str = "xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
     xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" \
     xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\" xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" \
     xmlns:svg=\"urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0\" xmlns:presentation=\"urn:oasis:names:tc:opendocument:xmlns:presentation:1.0\" \
     xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"";

const TEXT_STYLES: &str = "<office:styles>\
     <style:style style:name=\"Standard\" style:family=\"paragraph\"/>\
     <style:style style:name=\"Heading_20_1\" style:display-name=\"Heading 1\" style:family=\"paragraph\" style:parent-style-name=\"Standard\" style:default-outline-level=\"1\">\
     <style:text-properties fo:font-weight=\"bold\"/></style:style>\
     <style:style style:name=\"Strong_20_Emphasis\" style:family=\"text\"><style:text-properties fo:font-weight=\"bold\"/></style:style>\
     <text:list-style style:name=\"L1\"><text:list-level-style-number text:level=\"1\" style:num-format=\"1\" style:num-suffix=\".\">\
     <style:list-level-properties text:list-level-position-and-space-mode=\"label-alignment\"><style:list-level-label-alignment text:label-followed-by=\"listtab\" fo:margin-left=\"1in\" fo:text-indent=\"-0.25in\"/></style:list-level-properties>\
     </text:list-level-style-number></text:list-style></office:styles>";

/// The parts of a converted file, by name.
struct Parts(ZipArchive<Cursor<Vec<u8>>>);

impl Parts {
    fn of(format: &str, content: &str, styles: &str) -> Parts {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, root, inner) in [("content.xml", "document-content", content), ("styles.xml", "document-styles", styles)] {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            write!(zip, "<office:{root} {NAMESPACES}>{inner}</office:{root}>").unwrap();
        }
        let file = zip.finish().unwrap().into_inner();
        Parts(ZipArchive::new(Cursor::new(convert_bytes(file, format).unwrap())).unwrap())
    }

    fn odt(content: &str) -> Parts {
        Parts::of("odt", &format!("<office:body><office:text>{content}</office:text></office:body>"), TEXT_STYLES)
    }

    fn get(&mut self, name: &str) -> String {
        let mut out = String::new();
        self.0.by_name(name).unwrap_or_else(|_| panic!("no {name}")).read_to_string(&mut out).unwrap();
        out
    }
}

fn assert_has(xml: &str, wanted: &[&str]) {
    for w in wanted {
        assert!(xml.contains(w), "{w:?} is missing from {xml}");
    }
}

/// What a document says, with a mark at each paragraph's end.
fn words(xml: &str) -> String {
    let text = |p: &str| p.split("<w:t xml:space=\"preserve\">").skip(1).map(|t| t.split('<').next().unwrap()).collect::<String>();
    xml.split("</w:p>").map(text).collect::<Vec<_>>().join("¶")
}

#[test]
fn white_space_counts_once_and_not_at_the_start() {
    let xml =
        Parts::odt("<text:p>\n  Two   words<text:span> </text:span> here<text:s text:c=\"2\"/> and\n there </text:p><text:p>Next</text:p>")
            .get("word/document.xml");
    assert_eq!(words(&xml), "Two words here   and there ¶Next¶");
}

#[test]
fn a_heading_is_words_own() {
    let mut parts = Parts::odt("<text:h text:style-name=\"Heading_20_1\" text:outline-level=\"1\">Plan <text:span text:style-name=\"Strong_20_Emphasis\">now</text:span></text:h>");
    assert_has(&parts.get("word/styles.xml"), &["w:styleId=\"Heading1\"><w:name w:val=\"heading 1\"/>", "<w:outlineLvl w:val=\"0\"/>"]);
    // Bold on bold would come out plain in Word.
    assert_has(
        &parts.get("word/document.xml"),
        &["<w:pStyle w:val=\"Heading1\"/>", "<w:rStyle w:val=\"StrongEmphasis\"/><w:b/>".replace("StrongEmphasis", "Strong").as_str()],
    );
}

#[test]
fn a_list_goes_on_or_starts_again_as_it_says() {
    let item = |more: &str| {
        format!("<text:list text:style-name=\"L1\"{more}><text:list-item><text:p>One</text:p><text:p>More</text:p></text:list-item></text:list>")
    };
    let mut parts = Parts::odt(&[item(""), item(" text:continue-numbering=\"true\""), item("")].concat());
    let xml = parts.get("word/document.xml");
    let numbers: Vec<&str> = xml.split("<w:numId w:val=\"").skip(1).map(|n| n.split('"').next().unwrap()).collect();
    assert_eq!(numbers, ["1", "1", "2"]);
    // The text that goes on under a number lines up with it.
    assert_has(&xml, &["<w:ind w:left=\"1440\" w:firstLine=\"0\"/>"]);
    assert_has(
        &parts.get("word/numbering.xml"),
        &["<w:lvlText w:val=\"%1.\"/>", "w:left=\"1440\" w:hanging=\"360\"", "<w:startOverride w:val=\"1\"/>"],
    );
}

#[test]
fn merged_cells_cover_the_ones_they_did() {
    let xml = Parts::odt(
        "<table:table><table:table-column table:number-columns-repeated=\"3\"/>\
         <table:table-row><table:table-cell table:number-rows-spanned=\"2\"><text:p>Tall</text:p></table:table-cell>\
         <table:table-cell table:number-columns-spanned=\"2\"><text:p>Wide</text:p></table:table-cell><table:covered-table-cell/></table:table-row>\
         <table:table-row><table:covered-table-cell/><table:table-cell><text:p>A</text:p></table:table-cell><table:table-cell><text:p>B</text:p></table:table-cell></table:table-row>\
         </table:table>",
    )
    .get("word/document.xml");
    let rows: Vec<&str> = xml.split("<w:tr>").skip(1).collect();
    assert_has(rows[0], &["<w:vMerge w:val=\"restart\"/>", "<w:gridSpan w:val=\"2\"/>"]);
    assert_eq!((rows[0].matches("<w:tc>").count(), rows[1].matches("<w:tc>").count()), (2, 3));
    assert_has(rows[1], &["<w:vMerge/>"]);
}

#[test]
fn a_deleted_paragraph_end_stays_a_change() {
    let xml = Parts::odt(
        "<text:tracked-changes><text:changed-region text:id=\"c1\"><text:deletion><office:change-info><dc:creator>Ann</dc:creator><dc:date>2024-05-01T10:00:00.5</dc:date></office:change-info>\
         <text:p>old</text:p><text:p>text</text:p></text:deletion></text:changed-region></text:tracked-changes>\
         <text:p>Before <text:change text:change-id=\"c1\"/> after</text:p>",
    )
    .get("word/document.xml");
    assert_has(
        &xml,
        &["w:author=\"Ann\" w:date=\"2024-05-01T10:00:00Z\"", "<w:delText xml:space=\"preserve\">old</w:delText>", ">text</w:delText>"],
    );
    assert_eq!(xml.matches("<w:p>").count(), 2);
}

/// Repeat counts and formulas in formulas can't make a small file take long.
#[test]
fn a_crafted_file_ends_soon() {
    let cells = "<table:table-row table:number-rows-repeated=\"1000000000\"><table:table-cell table:number-columns-repeated=\"1000000000\"/></table:table-row>";
    let equations: String =
        (0..5000).map(|i| format!("<draw:equation draw:name=\"f{i}\" draw:formula=\"?f{} + ?f{0}\"/>", i + 1)).collect();
    let shape = format!(
        "<draw:custom-shape svg:width=\"1in\" svg:height=\"1in\"><draw:enhanced-geometry draw:enhanced-path=\"M ?f0 0 L 5 5\">{equations}</draw:enhanced-geometry></draw:custom-shape>"
    );
    Parts::odt(&format!("<table:table>{cells}</table:table><text:p>{shape}<text:s text:c=\"4000000000\"/></text:p>"));
}

#[test]
fn a_slide_fills_its_masters_places() {
    let place = |class: &str, style: &str, inner: &str| {
        format!("<draw:frame presentation:class=\"{class}\" presentation:style-name=\"M-{style}\" svg:x=\"1in\" svg:y=\"1in\" svg:width=\"8in\" svg:height=\"2in\"><draw:text-box>{inner}</draw:text-box></draw:frame>")
    };
    let styles = format!(
        "<office:styles><style:style style:name=\"M-title\" style:family=\"presentation\"><style:text-properties fo:font-size=\"40pt\"/></style:style>\
         <style:style style:name=\"M-outline1\" style:family=\"presentation\"><style:graphic-properties><text:list-style><text:list-level-style-bullet text:level=\"1\" text:bullet-char=\"●\">\
         <style:list-level-properties text:min-label-width=\"0.5in\"/></text:list-level-style-bullet></text:list-style></style:graphic-properties><style:text-properties fo:font-size=\"30pt\"/></style:style></office:styles>\
         <office:automatic-styles><style:page-layout style:name=\"PM\"><style:page-layout-properties fo:page-width=\"10in\" fo:page-height=\"7.5in\"/></style:page-layout></office:automatic-styles>\
         <office:master-styles><style:master-page style:name=\"M\" style:page-layout-name=\"PM\">{}{}</style:master-page></office:master-styles>",
        place("title", "title", ""),
        place("outline", "outline1", "")
    );
    let content = format!(
        "<office:body><office:presentation><draw:page draw:master-page-name=\"M\">{}{}</draw:page></office:presentation></office:body>",
        place("title", "title", "<text:p>Results</text:p>"),
        place("outline", "outline1", "<text:list><text:list-item><text:p>Up</text:p></text:list-item></text:list>")
    );
    let mut parts = Parts::of("odp", &content, &styles);
    assert_has(&parts.get("ppt/presentation.xml"), &["<p:sldSz cx=\"9144000\" cy=\"6858000\"/>"]);
    assert_has(
        &parts.get("ppt/slideMasters/slideMaster1.xml"),
        &["sz=\"4000\"", "<a:lvl1pPr marL=\"457200\"", "<a:buChar char=\"•\"/>", "sz=\"3000\""],
    );
    let slide = parts.get("ppt/slides/slide1.xml");
    assert_has(&slide, &["<p:ph type=\"title\"/>", "Results", "<p:ph idx=\"1\"/>", "Up"]);
    // What the master has already isn't said again.
    assert!(!slide.contains("sz=\"") && !slide.contains("<a:buChar"), "{slide}");
}
