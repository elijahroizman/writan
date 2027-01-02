use office_engine::measure::FixedMeasurer;
use office_engine::pos::{Path, Pos, Selection};

use super::super::tests::markup_bytes;
use super::*;

fn open(body: &str) -> WordView {
    WordView::open(&markup_bytes(body)).unwrap()
}

fn p(text: &str) -> String {
    format!("<w:p><w:r><w:t xml:space=\"preserve\">{text}</w:t></w:r></w:p>")
}

fn read(v: &mut WordView) -> Reading {
    v.reading(&mut FixedMeasurer::default()).unwrap()
}

fn caret(v: &mut WordView, path: &[u32], offset: u32) {
    v.set_selection(Selection::caret(Pos::new(Path(path.to_vec()), offset)));
}

fn says(p: &ReadPara) -> String {
    p.lines.iter().flatten().map(|p| p.text.as_str()).collect()
}

#[test]
fn only_what_is_near_the_caret_is_read() {
    let mut v = open(&(0..400).map(|i| p(&format!("Paragraph {i}"))).collect::<String>());
    for at in [0u32, 7, 200, 399] {
        caret(&mut v, &[at], 3);
        let r = read(&mut v);
        assert!(r.paragraphs.len() <= 2 * MOST + 1);
        assert_eq!(says(&r.paragraphs[r.focus.0]), format!("Paragraph {at}"));
        assert_eq!((r.focus, r.anchor), ((r.focus.0, 3), (r.focus.0, 3)));
        // The next one each way is there before the caret is.
        assert_eq!(r.focus.0 > 0, at > 0);
        assert_eq!(r.focus.0 + 1 < r.paragraphs.len(), at < 399);
    }
}

#[test]
fn lines_are_those_on_the_page() {
    let text = "The quick brown fox jumps over the lazy dog. ".repeat(12);
    let mut v = open(&p(&text));
    let mut host = FixedMeasurer::default();
    let r = read(&mut v);
    let (found, ..) = v.find_box(&mut host, &Path::top(0)).unwrap();
    assert!(found.layout.lines.len() > 2);
    let ends: Vec<u32> = r.paragraphs[0].lines.iter().map(|l| l.last().unwrap().to).collect();
    assert_eq!(ends, found.layout.lines.iter().map(|l| l.end).collect::<Vec<_>>());
    assert_eq!(says(&r.paragraphs[0]), text);
}

#[test]
fn places_count_utf16_units_and_leave_out_marks() {
    let mut v = open(
        r#"<w:p><w:r><w:t>a😀</w:t></w:r><w:bookmarkStart w:id="1" w:name="x"/><w:bookmarkEnd w:id="1"/><w:r><w:rPr><w:b/></w:rPr><w:t>é b</w:t></w:r></w:p>"#,
    );
    let text = text::flat(pos::para(v.body(), &Path::top(0)).unwrap()).text;
    caret(&mut v, &[0], text.find('b').unwrap() as u32);
    let r = read(&mut v);
    let pieces: Vec<_> = r.paragraphs[0].lines[0].iter().map(|p| (p.at, p.to, p.text.as_str())).collect();
    assert_eq!(pieces, [(0, 3, "a😀"), (5, 8, "é b")]);
    assert_eq!(r.focus, (0, 7));
}

#[test]
fn headings_lists_links_and_pictures_say_what_they_are() {
    let picture = r#"<w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><wp:extent cx="95250" cy="95250"/><wp:docPr id="1" name="P" descr="A blue square"/></wp:inline></w:drawing></w:r>"#;
    let mut v = open(&format!(
        r#"<w:p><w:pPr><w:outlineLvl w:val="1"/></w:pPr><w:r><w:t>Findings</w:t></w:r></w:p>
           <w:p><w:r><w:t xml:space="preserve">See </w:t></w:r><w:hyperlink w:anchor="x"><w:r><w:t>site</w:t></w:r></w:hyperlink><w:r><w:t>.</w:t></w:r></w:p>
           <w:p><w:r><w:t>Before</w:t></w:r>{picture}<w:r><w:t>after</w:t></w:r></w:p>{}"#,
        p("One")
    ));
    caret(&mut v, &[3], 0);
    v.list(Some(crate::ListKind::Numbers));
    let r = read(&mut v);
    assert_eq!(r.paragraphs.iter().map(|p| p.heading).collect::<Vec<_>>(), [Some(2), None, None, None]);
    assert_eq!(r.paragraphs[3].list, Some(("1.".into(), 1)));
    let links: Vec<_> = r.paragraphs[1].lines[0].iter().map(|p| (p.text.as_str(), p.link)).collect();
    assert_eq!(links, [("See ", false), ("site", true), (".", false)]);
    let pictures: Vec<_> = r.paragraphs[2].lines[0].iter().map(|p| (p.text.as_str(), p.picture)).collect();
    assert_eq!(pictures, [("Before", false), ("A blue square", true), ("after", false)]);
}

#[test]
fn cells_come_with_their_table() {
    let cell = |t: &str| format!("<w:tc>{}</w:tc>", p(t));
    let row = |a: &str, b: &str| format!("<w:tr>{}{}</w:tr>", cell(a), cell(b));
    let table = format!(
        "<w:tbl><w:tblGrid><w:gridCol w:w=\"2000\"/><w:gridCol w:w=\"2000\"/></w:tblGrid>{}{}</w:tbl>",
        row("a", "b"),
        row("c", "d")
    );
    let mut v = open(&format!("{}{table}{}", p("Before"), p("After")));
    caret(&mut v, &[1, 1, 0, 0], 1);
    let r = read(&mut v);
    assert_eq!(r.tables, [ReadTable { path: vec![1], rows: 2, columns: 2 }]);
    assert_eq!(r.paragraphs.iter().map(says).collect::<Vec<_>>(), ["Before", "a", "b", "c", "d", "After"]);
    assert_eq!(r.paragraphs[r.focus.0].path, [1, 1, 0, 0]);
}

#[test]
fn a_selection_reaching_further_ends_where_the_text_does() {
    let mut v = open(&(0..100).map(|i| p(&format!("Paragraph {i}"))).collect::<String>());
    let whole = |a: u32, b: u32| Selection { anchor: Pos::new(Path::top(a), 1), focus: Pos::new(Path::top(b), 1) };
    v.set_selection(whole(0, 90));
    assert_eq!(read(&mut v).anchor, (0, 0));
    v.set_selection(whole(90, 0));
    let r = read(&mut v);
    assert_eq!(r.anchor, (r.paragraphs.len() - 1, u32::MAX));
}

#[test]
fn a_very_long_paragraph_gives_the_lines_near_the_caret() {
    let text = "The quick brown fox jumps over the lazy dog. ".repeat(1200);
    let mut v = open(&p(&text));
    let lines = |v: &mut WordView| read(v).paragraphs.remove(0).lines;
    let middle = text.len() as u32 / 2;
    caret(&mut v, &[0], middle);
    let now = lines(&mut v);
    assert!(now.len() <= 3 * LINES);
    assert!(now[0][0].at < middle && now.last().unwrap().last().unwrap().to > middle);
    caret(&mut v, &[0], middle + 100);
    assert_eq!(now, lines(&mut v));
}

#[test]
fn a_contents_entry_has_its_tab() {
    let field = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    let mut v = open(&format!(
        r#"<w:p><w:hyperlink w:anchor="_Toc1"><w:r><w:t>First chapter</w:t><w:tab/></w:r>{}<w:r><w:instrText>PAGEREF _Toc1</w:instrText></w:r>{}<w:r><w:t>3</w:t></w:r>{}</w:hyperlink></w:p>"#,
        field("begin"),
        field("separate"),
        field("end")
    ));
    assert_eq!(says(&read(&mut v).paragraphs[0]), "First chapter\t3");
}
