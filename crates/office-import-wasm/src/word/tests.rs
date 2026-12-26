//! Small documents through the whole converter, read back from the `.docx`.

use std::io::{Cursor, Read};

use crate::convert_bytes;

fn part(docx: &[u8], name: &str) -> String {
    let mut out = String::new();
    zip::ZipArchive::new(Cursor::new(docx)).unwrap().by_name(name).unwrap().read_to_string(&mut out).unwrap();
    out
}

fn rtf(body: &str) -> String {
    let head =
        "{\\rtf1\\ansi\\ansicpg1252\\deff0{\\fonttbl{\\f0\\fcharset0 Times New Roman;}{\\f1\\fcharset204 Arial;}{\\f2\\fcharset2 Symbol;}{\\f3\\fcharset136 PMingLiU;}}";
    part(&convert_bytes(format!("{head}{body}}}").into_bytes(), "rtf").unwrap(), "word/document.xml")
}

fn text(xml: &str) -> String {
    xml.split("<w:t xml:space=\"preserve\">").skip(1).filter_map(|t| t.split_once("</w:t>")).map(|t| t.0).collect()
}

#[test]
fn a_word_97_document_keeps_its_text_styles_lists_and_tables() {
    let docx = convert_bytes(include_bytes!("../../../../tests/stress/samples/legacy.doc").to_vec(), "doc").unwrap();
    let xml = part(&docx, "word/document.xml");
    assert_eq!(
        text(&xml),
        "Quarterly reportSales grew in every region this quarter, and costs fell.North: open two storesSouth: hire a manager\
         RegionSalesNorth120South95Prepared for the board."
    );
    assert!(xml.contains("<w:pStyle w:val=\"Heading1\"/>"));
    assert!(part(&docx, "word/styles.xml").contains("w:styleId=\"Heading1\"><w:name w:val=\"heading 1\"/>"));
    assert_eq!(xml.matches("<w:tr>").count(), 3);
    assert_eq!(xml.matches("<w:gridCol ").count(), 2);
    assert_eq!(xml.matches("<w:numPr>").count(), 2);
    assert!(part(&docx, "word/numbering.xml").contains("<w:numFmt w:val=\"bullet\"/>"));
}

#[test]
fn rtf_text_is_in_its_fonts_code_page_and_unicode_leaves_out_its_stand_in() {
    assert_eq!(text(&rtf("\\pard caf\\'e9 {\\f1\\'cc\\'e8\\'f0} \\u8364\\'80 {\\uc2\\u12354\\'82\\'a0}!\\par")), "café Мир € あ!");
    // Words between a character and its stand-in still count.
    assert_eq!(rtf("\\pard {\\b \\u8364\\b0 ? x}\\u8212\\par y\\par").matches("<w:p>").count(), 2);
    // A character of two bytes, whose second can look like a letter.
    assert_eq!(text(&rtf("\\pard{\\f3 \\'bc\\'d0\\'c3D}\\par")), "標題");
    // A symbol font's letters are symbols.
    assert_eq!(text(&rtf("\\pard{\\f2 a}\\par")), "\u{F061}");
}

#[test]
fn rtf_says_only_what_differs_from_the_style() {
    let xml = rtf("{\\stylesheet{\\s0\\fs24 Normal;}{\\s1\\b\\fs32\\sb240 heading 1;}}\
                   \\pard\\plain\\s1\\sb240\\b\\fs32 Same\\par\\pard\\plain\\s1\\fs32 Plain\\par");
    let mut paragraphs = xml.split("<w:p>").skip(1);
    let (same, plain) = (paragraphs.next().unwrap(), paragraphs.next().unwrap());
    assert!(same.starts_with("<w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t"), "{same}");
    // The style's bold and space are turned off where the text doesn't have them.
    assert!(plain.contains("<w:b w:val=\"0\"/>") && plain.contains("w:before=\"0\""), "{plain}");
}

#[test]
fn rtf_cells_of_different_widths_share_a_grid() {
    let xml = rtf("\\trowd\\cellx2000\\cellx6000\\pard\\intbl a\\cell b\\cell\\row\\trowd\\cellx4000\\cellx6000\\pard\\intbl c\\cell d\\cell\\row\\pard e\\par");
    assert_eq!(xml.matches("<w:gridCol w:w=\"2000\"/>").count(), 3);
    assert_eq!(xml.matches("<w:gridSpan w:val=\"2\"/>").count(), 2);
}

#[test]
fn rtf_links_notes_and_forms() {
    let xml = rtf("\\pard {\\field{\\*\\fldinst HYPERLINK \"https://example.com/a\" \\\\l \"b\"}{\\fldrslt here}}\
                   {\\super\\chftn}{\\footnote\\pard\\plain{\\super\\chftn} Note}\
                   {\\field{\\*\\fldinst FORMCHECKBOX {\\*\\formfield{\\fftype1\\ffres25\\ffdefres1}}}{\\fldrslt}}\\par");
    assert!(xml.contains("<w:hyperlink r:id=") && xml.contains("w:anchor=\"b\""));
    assert!(xml.contains("<w:footnoteReference w:id=\"1\"/>"));
    assert_eq!(text(&xml), "here☒");
}
