//! Property tests for the Word layer: random editing of a document with a merged table,
//! footnotes and endnotes (layout kept up to date as it goes, tables kept whole), lists after a
//! table alone and shared, find and replace in every story, tracked changes, list numbering and
//! malformed changes from other copies.

use std::sync::mpsc;
use std::time::Duration;

use office_core::model::{Block, Body, Document, Inline};
use office_core::{Compiler, Kind};
use office_engine::measure::FixedMeasurer;
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use office_word::numbering::Numbering;
use office_word::view::{on_demand, StoryId, TableOp, Toggle, WordView};
use office_word::{ListKind, NoteKind, StoryKind, Words};
use proptest::prelude::*;
use serde_json::{json, Value};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

// ---- documents ----

fn empty_bytes() -> Vec<u8> {
    let mut doc = Document::new(Kind::Word);
    doc.body = Body::Flow { blocks: Vec::new() };
    Compiler::new().with_layer(Words).write(&doc, Kind::Word).unwrap()
}

/// A Word file with `body` (Word markup) and footnotes and endnotes: `(id, markup after the
/// note's first paragraph's own mark)`.
fn docx(body: &str, footnotes: &[(String, String)], endnotes: &[(String, String)]) -> Vec<u8> {
    let mut pkg = office_core::opc::Package::read(&empty_bytes()).unwrap();
    let xml = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    pkg.replace("word/document.xml", xml.replacen("<w:body>", &format!("<w:body>{body}"), 1).into_bytes()).unwrap();
    for (kind, notes) in [("footnote", footnotes), ("endnote", endnotes)] {
        if notes.is_empty() {
            continue;
        }
        let mut xml = format!(
            r#"<w:{kind}s xmlns:w="{W}"><w:{kind} w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:{kind}><w:{kind} w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:{kind}>"#
        );
        for (id, note) in notes {
            xml += &format!(
                r#"<w:{kind} w:id="{id}"><w:p><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:{kind}Ref/></w:r>{note}</w:p></w:{kind}>"#
            );
        }
        xml += &format!("</w:{kind}s>");
        let part = format!("word/{kind}s.xml");
        pkg.put(&part, xml.into_bytes(), &format!("application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}s+xml"));
        pkg.relate("word/document.xml", &format!("{kind}s"), &part).unwrap();
    }
    pkg.to_bytes().unwrap()
}

fn para(text: &str) -> String {
    format!(r#"<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
}

fn run(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn reference(kind: &str, id: &str) -> String {
    format!(r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:{kind}Reference w:id="{id}"/></w:r>"#)
}

/// A table `rows` by `cols` with cell `(r0, c0)` merged across `rs` rows and `cs` columns, as
/// Word writes it (`w:gridSpan`, `w:vMerge`).
#[derive(Clone, Debug)]
struct TableShape {
    rows: usize,
    cols: usize,
    merge: (usize, usize, usize, usize),
}

fn table_shape() -> impl Strategy<Value = TableShape> {
    (2usize..5, 2usize..5)
        .prop_flat_map(|(rows, cols)| (Just(rows), Just(cols), 0..rows, 0..cols))
        .prop_flat_map(|(rows, cols, r0, c0)| (Just(rows), Just(cols), Just(r0), Just(c0), 1..=rows - r0, 1..=cols - c0))
        .prop_map(|(rows, cols, r0, c0, rs, cs)| TableShape { rows, cols, merge: (r0, c0, rs, cs) })
}

fn table(shape: &TableShape) -> String {
    let (r0, c0, rs, cs) = shape.merge;
    let mut xml = String::from(r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid>"#);
    for _ in 0..shape.cols {
        xml += r#"<w:gridCol w:w="1500"/>"#;
    }
    xml += "</w:tblGrid>";
    for r in 0..shape.rows {
        xml += "<w:tr>";
        let mut c = 0;
        while c < shape.cols {
            let merged = (r0..r0 + rs).contains(&r) && c == c0;
            if merged {
                let v = match (rs > 1, r == r0) {
                    (false, _) => String::new(),
                    (true, true) => r#"<w:vMerge w:val="restart"/>"#.into(),
                    (true, false) => "<w:vMerge/>".into(),
                };
                let text = if r == r0 { format!("m{r}{c}") } else { String::new() };
                xml += &format!(r#"<w:tc><w:tcPr><w:gridSpan w:val="{cs}"/>{v}</w:tcPr>{}</w:tc>"#, para(&text));
                c += cs;
            } else {
                xml += &format!("<w:tc>{}</w:tc>", para(&format!("c{r}{c}")));
                c += 1;
            }
        }
        xml += "</w:tr>";
    }
    xml + "</w:tbl>"
}

/// Body paragraphs and tables, in the order a document has them.
fn texts(blocks: &[Block]) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(blocks: &[Block], out: &mut Vec<String>) {
        for b in blocks {
            match b {
                Block::Paragraph(p) => out.push(text::flat(p).text),
                Block::Table(t) => {
                    out.push("[table]".into());
                    for row in &t.rows {
                        for cell in row.cells.iter().filter(|c| !c.covered) {
                            walk(&cell.blocks, out);
                        }
                    }
                    out.push("[/table]".into());
                }
                Block::Raw { .. } => out.push("[raw]".into()),
            }
        }
    }
    walk(blocks, &mut out);
    out
}

fn para_paths(blocks: &[Block]) -> Vec<Path> {
    let mut out = Vec::new();
    let mut at = pos::story_start(blocks).map(|p| p.path);
    while let Some(p) = at {
        at = pos::next_para(blocks, &p);
        out.push(p);
    }
    out
}

fn pick(blocks: &[Block], i: prop::sample::Index, off: prop::sample::Index) -> Option<Pos> {
    let paths = para_paths(blocks);
    if paths.is_empty() {
        return None;
    }
    let path = paths[i.index(paths.len())].clone();
    let len = pos::para(blocks, &path).map(text::len).unwrap_or(0);
    Some(Pos::new(path, off.index(len as usize + 1) as u32))
}

/// Every grid slot of every table has exactly one cell over it: itself, or one spanning it.
fn check_grid(blocks: &[Block], at: &str) -> Result<(), TestCaseError> {
    for b in blocks {
        let Block::Table(t) = b else { continue };
        let mut count: Vec<Vec<u32>> = t.rows.iter().map(|r| vec![0; r.cells.len()]).collect();
        for (r, row) in t.rows.iter().enumerate() {
            for (c, cell) in row.cells.iter().enumerate() {
                check_grid(&cell.blocks, at)?;
                if cell.covered {
                    continue;
                }
                for rr in r..r + cell.row_span.max(1) as usize {
                    for cc in c..c + cell.col_span.max(1) as usize {
                        if let Some(n) = count.get_mut(rr).and_then(|row| row.get_mut(cc)) {
                            *n += 1;
                        }
                    }
                }
            }
        }
        let grid = |t: &office_core::model::Table| {
            t.rows
                .iter()
                .map(|r| {
                    r.cells
                        .iter()
                        .map(|c| if c.covered { "··".into() } else { format!("{}{}", c.row_span, c.col_span) })
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect::<Vec<_>>()
        };
        for (r, row) in count.iter().enumerate() {
            for (c, n) in row.iter().enumerate() {
                prop_assert_eq!(*n, 1, "slot ({}, {}) has {} owners after {}: {:?}", r, c, n, at, grid(t));
            }
        }
    }
    Ok(())
}

/// What a view paints, page by page, with each text's style number replaced by the style:
/// numbers are given out in the order styles are first met, which differs between a view
/// edited along the way and a fresh one. `table` keeps the styles the view has given out.
fn paint_all(v: &mut WordView, table: &mut Vec<Value>) -> Vec<Value> {
    fn resolve(x: &mut Value, table: &[Value]) {
        match x {
            Value::Object(o) => {
                if let Some(Value::Number(n)) = o.get("s") {
                    if let Some(style) = n.as_u64().and_then(|n| table.get(n as usize)) {
                        o.insert("s".into(), style.clone());
                    }
                }
                o.values_mut().for_each(|v| resolve(v, table));
            }
            Value::Array(a) => a.iter_mut().for_each(|v| resolve(v, table)),
            _ => {}
        }
    }
    let mut host = FixedMeasurer::default();
    v.layout(&mut host);
    let mut pages = Vec::new();
    for page in 0..v.page_count() {
        let items = serde_json::to_value(v.paint(&mut host, page).items).unwrap();
        table.extend(v.new_styles().into_iter().map(|s| serde_json::to_value(s).unwrap()));
        pages.push(items);
    }
    for p in &mut pages {
        resolve(p, table);
    }
    pages
}

/// Every page of a view paints as a fresh view of its document does.
fn same_as_fresh(v: &mut WordView, table: &mut Vec<Value>, at: &str) -> Result<(), TestCaseError> {
    let mut fresh = WordView::from_document(v.doc.clone());
    let a = paint_all(v, table);
    let b = paint_all(&mut fresh, &mut Vec::new());
    prop_assert_eq!(a.len(), b.len(), "page count after {}", at);
    for (page, (a, b)) in a.iter().zip(&b).enumerate() {
        prop_assert!(a == b, "page {} paints differently after {}:\n{}\n{}", page, at, a, b);
    }
    Ok(())
}

/// Starts editing a note on any page, if one shows.
fn enter_note(v: &mut WordView) -> bool {
    let mut host = FixedMeasurer::default();
    v.layout(&mut host);
    for page in 0..v.page_count() {
        let (_, h) = v.page_size(page);
        let mut y = h - 1.0;
        while y > 0.0 {
            if v.note_at(page, 100.0, y).is_some() {
                return v.edit_note(&mut host, page, 100.0, y);
            }
            y -= 2.0;
        }
    }
    false
}

fn layout_finishes(v: WordView) -> Result<WordView, TestCaseError> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut v = v;
        let mut host = FixedMeasurer::default();
        v.layout(&mut host);
        let _ = tx.send(v);
    });
    rx.recv_timeout(Duration::from_secs(20)).map_err(|_| TestCaseError::fail("layout never finished"))
}

// ---- random editing ----

#[derive(Clone, Debug)]
enum Act {
    Caret(prop::sample::Index, prop::sample::Index),
    Select(prop::sample::Index, prop::sample::Index, prop::sample::Index, prop::sample::Index),
    Type(String),
    Enter,
    Backspace,
    Delete,
    List(u8),
    Indent(bool),
    Style(&'static str),
    Bold,
    Table(u8),
    InsertTable(u32, u32),
    Replace(String, String),
    Tracking(bool),
    Resolve(bool),
    Undo,
    Redo,
    EmptyPath,
    Header,
    Note,
    AddNote(bool),
    /// Puts a table of contents in, updates every field, or updates or removes the first table.
    Contents(u8),
    /// Puts in, changes or takes out a caption, cross-reference, bookmark, table of figures, index entry, index, citation,
    /// source or bibliography.
    Refer(u8, prop::sample::Index),
    /// Puts in a shape, or changes one: how text goes around it, its look, its preset or its text.
    Shape(u8, prop::sample::Index),
    /// Copies the selection and pastes it at its end.
    Double,
    Exit,
    Marks,
}

fn act() -> impl Strategy<Value = Act> {
    let index = any::<prop::sample::Index>;
    prop_oneof![
        6 => (index(), index()).prop_map(|(a, b)| Act::Caret(a, b)),
        3 => (index(), index(), index(), index()).prop_map(|(a, b, c, d)| Act::Select(a, b, c, d)),
        6 => "[a-z ]{1,6}".prop_map(Act::Type),
        2 => Just(Act::Enter),
        2 => Just(Act::Backspace),
        1 => Just(Act::Delete),
        2 => (0u8..3).prop_map(Act::List),
        2 => any::<bool>().prop_map(Act::Indent),
        1 => prop::sample::select(vec!["Heading1", "Normal", "Title"]).prop_map(Act::Style),
        1 => Just(Act::Bold),
        5 => (0u8..6).prop_map(Act::Table),
        1 => (1u32..3, 1u32..3).prop_map(|(r, c)| Act::InsertTable(r, c)),
        2 => ("[a-z]{1,2}", "[xyz]{0,3}").prop_map(|(q, b)| Act::Replace(q, b)),
        1 => any::<bool>().prop_map(Act::Tracking),
        1 => any::<bool>().prop_map(Act::Resolve),
        3 => Just(Act::Undo),
        2 => Just(Act::Redo),
        1 => Just(Act::EmptyPath),
        1 => Just(Act::Header),
        1 => Just(Act::Note),
        2 => any::<bool>().prop_map(Act::AddNote),
        3 => (0u8..5).prop_map(Act::Contents),
        7 => (0u8..21, index()).prop_map(|(k, i)| Act::Refer(k, i)),
        4 => (0u8..8, index()).prop_map(|(k, i)| Act::Shape(k, i)),
        1 => Just(Act::Double),
        1 => Just(Act::Exit),
        1 => Just(Act::Marks),
    ]
}

fn apply(v: &mut WordView, a: &Act) {
    let mut host = FixedMeasurer::default();
    match a {
        Act::Caret(i, o) => {
            if let Some(p) = pick(v.current_blocks(), *i, *o) {
                v.set_selection(Selection::caret(p));
            }
        }
        Act::Select(i, o, j, p) => {
            if let (Some(a), Some(b)) = (pick(v.current_blocks(), *i, *o), pick(v.current_blocks(), *j, *p)) {
                v.set_selection(Selection { anchor: a, focus: b });
            }
        }
        Act::Type(s) => v.insert_text(s),
        Act::Enter => v.enter(),
        Act::Backspace => v.backspace(false),
        Act::Delete => v.delete_forward(false),
        Act::List(k) => v.list([None, Some(ListKind::Bullets), Some(ListKind::Numbers)][*k as usize]),
        Act::Indent(deeper) => v.indent(if *deeper { 1 } else { -1 }),
        Act::Style(id) => v.set_style(id),
        Act::Bold => v.toggle(Toggle::Bold),
        Act::Table(op) => v.table_op(match op {
            0 => TableOp::InsertRow { below: false },
            1 => TableOp::InsertRow { below: true },
            2 => TableOp::InsertColumn { right: false },
            3 => TableOp::InsertColumn { right: true },
            4 => TableOp::DeleteRow,
            _ => TableOp::DeleteColumn,
        }),
        Act::InsertTable(r, c) => v.insert_table(*r, *c),
        Act::Replace(q, by) => {
            let found = v.find(q, false, false);
            v.replace(&found, by);
        }
        Act::Tracking(on) => v.set_tracking(*on),
        Act::Resolve(accept) => {
            v.resolve_revisions(*accept);
        }
        Act::AddNote(end) => {
            v.insert_note(&mut host, if *end { NoteKind::Endnote } else { NoteKind::Footnote });
        }
        Act::Contents(what) => {
            let blocks = 0..v.body().len();
            match what {
                0 => {
                    v.insert_table_of_contents(&mut host);
                }
                1 | 2 => {
                    v.update_fields(&mut host);
                }
                3 => {
                    let _ = blocks.into_iter().any(|b| v.update_table(&mut host, b, false).tables > 0);
                }
                _ => {
                    let _ = blocks.into_iter().any(|b| v.remove_table(&mut host, b));
                }
            }
        }
        Act::Refer(kind, which) => {
            let there: Value = on_demand::references(v).map_or(Value::Null, |r| serde_json::from_str(&r).unwrap());
            let all: Vec<&Value> = there.as_object().unwrap().values().filter_map(Value::as_array).flatten().collect();
            let captions = all.iter().filter_map(|l| l["captions"].as_array()).flatten();
            let to: Vec<&Value> = all.iter().filter(|i| i["to"].is_object()).copied().chain(captions).collect();
            let to = if to.is_empty() { &Value::Null } else { &to[which.index(to.len())]["to"] };
            let draft = match kind {
                0 => json!({ "do": "caption", "label": "Figure", "text": "one" }),
                1 => {
                    json!({ "do": "caption", "label": "Table", "above": true, "numbers": { "format": "upperRoman", "chapter": 1, "between": "-" } })
                }
                2 => json!({ "do": "caption", "label": "Figure", "text": "two", "bare": true, "change": true }),
                3 => json!({ "do": "removeCaption" }),
                4 | 5 => {
                    json!({ "do": "reference", "to": to, "part": "label", "show": if *kind == 4 { "text" } else { "page" }, "link": true })
                }
                6 => json!({ "do": "reference", "to": to, "show": "place", "change": true }),
                7 => json!({ "do": "bookmark", "name": "Here" }),
                8 => json!({ "do": "removeBookmark", "name": "Here" }),
                9 => json!({ "do": "figures", "label": "Figure" }),
                10 => {
                    json!({ "do": "indexEntry", "levels": ["a", "b"], "all": which.index(2) == 0, "see": (which.index(3) == 0).then_some("See c") })
                }
                11 | 12 => {
                    let marked = there["entries"].as_array().map_or(&[][..], Vec::as_slice);
                    let nth = if marked.is_empty() { 0 } else { which.index(marked.len()) };
                    let at = json!({ "nth": nth, "levels": marked.get(nth).map_or(&Value::Null, |e| &e["levels"]).as_array().cloned().unwrap_or_default() });
                    if *kind == 11 {
                        json!({ "do": "removeIndexEntry", "entry": at })
                    } else {
                        json!({ "do": "indexEntry", "levels": ["c"], "bold": true, "change": at })
                    }
                }
                13 => {
                    json!({ "do": "index", "columns": 1 + which.index(3), "headings": which.index(2) == 0, "change": there["index"].is_object() })
                }
                14 => json!({ "do": "removeIndex" }),
                15 | 16 => {
                    let known = &there["cites"]["sources"];
                    let source = json!({ "kind": "Book", "names": { "Author": [["Baker", "Anna", ""]] }, "fields": { "Title": "a", "Year": format!("{}", 2000 + which.index(3)) } });
                    match known.as_array().filter(|k| !k.is_empty() && *kind == 16) {
                        Some(k) => {
                            json!({ "do": "cite", "cited": [{ "tag": k[which.index(k.len())]["tag"], "pages": "5" }], "change": !there["cites"]["citation"].is_null() })
                        }
                        None => json!({ "do": "cite", "cited": [{}], "source": source }),
                    }
                }
                17 => json!({ "do": "removeCitation" }),
                18 => json!({ "do": "citeStyle", "name": (["APA", "IEEE", "MLA"][which.index(3)]) }),
                19 => json!({ "do": "bibliography", "title": (["", "References"][which.index(2)]) }),
                _ => json!({ "do": "removeSource", "tag": there["cites"]["sources"][0]["tag"].as_str().unwrap_or_default() }),
            };
            on_demand::change_references(v, &mut host, &draft);
        }
        Act::Shape(kind, which) => {
            let pick = |all: &[&str]| Value::from(all[which.index(all.len())]);
            let draft = match kind {
                0 => json!({ "do": "insert" }),
                1 => json!({ "do": "insert", "preset": pick(&["ellipse", "line", "star5"]) }),
                2 | 3 => {
                    json!({ "do": "wrap", "to": pick(&["inline", "square", "tight", "topAndBottom", "behind", "inFront"]), "side": "left" })
                }
                4 => json!({ "do": "looks", "patch": { "fill": { "kind": "color", "hex": "#FF0000" }, "line": { "width": 2.0 } } }),
                5 => json!({ "do": "looks", "patch": { "effects": { "soft": 3.0 } } }),
                6 => json!({ "do": "change", "preset": pick(&["rect", "diamond"]) }),
                _ => json!({ "do": "text" }),
            };
            on_demand::change_shape(v, &mut host, &draft);
        }
        Act::Double => {
            let (text, json) = v.copy();
            v.set_selection(Selection::caret(v.selection().end().clone()));
            v.paste(&text, Some(&json));
        }
        Act::Undo => {
            v.undo();
        }
        Act::Redo => {
            v.redo();
        }
        Act::EmptyPath => v.set_selection(Selection::caret(Pos::new(Path(Vec::new()), 3))),
        Act::Header => {
            v.layout(&mut host);
            v.edit_header_footer(0, StoryKind::Header);
        }
        Act::Note => {
            enter_note(v);
        }
        Act::Exit => {
            v.leave_box(true);
            v.exit_header_footer();
        }
        Act::Marks => {
            // Find highlights, kept while the text under them changes.
            let blocks = v.body();
            let marks = para_paths(blocks)
                .into_iter()
                .enumerate()
                .map(|(k, path)| {
                    let len = pos::para(blocks, &path).map(text::len).unwrap_or(0);
                    (format!("m{k}"), Pos::new(path.clone(), len / 3), Pos::new(path, len))
                })
                .collect();
            v.set_marks("find", marks);
        }
    }
}

fn sample_doc(shape: &TableShape, tall_note: bool) -> Vec<u8> {
    let body = [
        format!("<w:p>{}{}</w:p>", run("Intro alpha"), reference("footnote", "1")),
        table(shape),
        para("Middle beta"),
        format!("<w:p>{}{}</w:p>", run("Later gamma"), reference("endnote", "2")),
        para("End delta"),
    ]
    .concat();
    let note = if tall_note { run(&" long note words".repeat(40)) } else { run(" a note") };
    docx(&body, &[("1".into(), note)], &[("2".into(), run(" an endnote"))])
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, max_shrink_iters: 2000, ..ProptestConfig::default() })]

    /// Edits of every kind, in any order: tables keep a whole grid, the selection is always
    /// somewhere, the overlay never panics, and the layout kept up as it goes is the layout a
    /// fresh view of the document makes.
    #[test]
    fn random_editing_keeps_the_document_whole(
        shape in table_shape(),
        tall in any::<bool>(),
        acts in prop::collection::vec(act(), 1..30),
    ) {
        let mut host = FixedMeasurer::default();
        let mut v = WordView::open(&sample_doc(&shape, tall)).unwrap();
        let mut styles = Vec::new();
        v.set_author("Ada");
        v.layout(&mut host);
        check_grid(v.body(), "opening")?;
        for (k, a) in acts.iter().enumerate() {
            let at = format!("step {k} {a:?}");
            apply(&mut v, a);
            prop_assert!(!v.selection().focus.path.0.is_empty() && !v.selection().anchor.path.0.is_empty(), "an empty path after {}", at);
            let _ = v.overlay(&mut host);
            check_grid(v.body(), &at)?;
            if v.story() == StoryId::Body {
                same_as_fresh(&mut v, &mut styles, &at)?;
            }
        }
    }

}

// ---- lists after a table ----

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// A list made of paragraphs after (or in) a table is made of those paragraphs; undo
    /// takes it away again; and a copy shared with someone else ends up the same.
    #[test]
    fn lists_after_a_table_change_the_selected_paragraphs(
        shape in table_shape(),
        before in 0usize..3,
        after in 1usize..4,
        a in any::<prop::sample::Index>(),
        b in any::<prop::sample::Index>(),
        kind in any::<bool>(),
        deeper in prop::collection::vec(any::<bool>(), 0..3),
    ) {
        let mut body = String::new();
        for i in 0..before {
            body += &para(&format!("before {i}"));
        }
        body += &table(&shape);
        for i in 0..after {
            body += &para(&format!("after {i}"));
        }
        let bytes = docx(&body, &[], &[]);
        let mut v = WordView::open(&bytes).unwrap();
        let mut peer = WordView::open(&bytes).unwrap();
        v.collab_start("c0");
        peer.collab_start("c1");
        let paths = para_paths(v.body());
        // Paragraphs in one container: a selection out of a table into the body covers whole
        // rows, which is a different command's business.
        let first = paths[a.index(paths.len())].clone();
        let siblings: Vec<&Path> = paths.iter().filter(|p| p.container() == first.container()).collect();
        let other = siblings[b.index(siblings.len())].clone();
        let (from, to) = (first.clone().min(other.clone()), first.max(other));
        let chosen: Vec<Path> = pos::paras_between(v.body(), &from, &to);
        v.set_selection(Selection { anchor: Pos::new(from, 0), focus: Pos::new(to, 0) });
        let labels_before = office_word::list_labels(&v.doc);
        v.list(Some(if kind { ListKind::Numbers } else { ListKind::Bullets }));
        for d in &deeper {
            v.indent(if *d { 1 } else { -1 });
        }
        for (k, path) in para_paths(v.body()).iter().enumerate() {
            let p = pos::para(v.body(), path).unwrap();
            let listed = office_word::list_of(&v.doc, p).is_some_and(|(n, _)| n != "0");
            prop_assert_eq!(listed, chosen.contains(path), "paragraph {} {:?} ({:?})", k, path, text::flat(p).text);
        }
        // Shared: the other copy gets the same lists.
        let mut seq = 0;
        sync(&mut [&mut v, &mut peer], &mut seq);
        prop_assert_eq!(texts(v.body()), texts(peer.body()));
        prop_assert_eq!(office_word::list_labels(&v.doc), office_word::list_labels(&peer.doc));
        // Undo takes every paragraph out again, here and there.
        while v.undo() {}
        prop_assert_eq!(office_word::list_labels(&v.doc), labels_before.clone());
        sync(&mut [&mut v, &mut peer], &mut seq);
        prop_assert_eq!(office_word::list_labels(&peer.doc), labels_before);
    }
}

/// Sends what each copy has to send to every copy, in the order a relay would, until quiet.
fn sync(views: &mut [&mut WordView], seq: &mut u64) {
    loop {
        let mut any = false;
        for i in 0..views.len() {
            while let Some(op) = views[i].collab_take() {
                *seq += 1;
                let msg = json!({ "seq": *seq, "client": format!("c{i}"), "id": op["id"], "base": op["base"], "steps": op["steps"] });
                for v in views.iter_mut() {
                    v.collab_receive(&msg);
                }
                any = true;
            }
        }
        if !any {
            return;
        }
    }
}

// ---- notes ----

fn note_markup() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        3 => "[a-z ]{1,40}".prop_map(|t| run(&t)),
        // Lines as short as exact spacing makes them.
        1 => Just(r#"</w:p><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="0" w:lineRule="exact"/></w:pPr>"#.to_string()),
        1 => Just(r#"</w:p><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="0" w:lineRule="exact"/></w:pPr><w:r><w:t>x</w:t></w:r>"#.to_string()),
        // A row with no height.
        1 => Just(r#"</w:p><w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:trPr><w:trHeight w:val="0" w:hRule="exact"/></w:trPr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p>"#.to_string()),
        2 => Just(run(&" tall".repeat(300))),
        // A row taller than a page, which can only be cut before or after.
        1 => Just(format!(
            r#"</w:p><w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc>{}</w:tc></w:tr></w:tbl><w:p>"#,
            "<w:p><w:r><w:t>row</w:t></w:r></w:p>".repeat(120)
        )),
        1 => Just("</w:p><w:p>".to_string()),
        // A row with no height right before a row taller than a page: the note can be cut
        // after the first, which is where it already is.
        2 => (1usize..3).prop_map(|n| format!(
            r#"</w:p><w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>{}<w:tr><w:tc>{}</w:tc></w:tr></w:tbl><w:p>"#,
            r#"<w:tr><w:trPr><w:trHeight w:val="0" w:hRule="exact"/></w:trPr><w:tc><w:p/></w:tc></w:tr>"#.repeat(n),
            "<w:p><w:r><w:t>row</w:t></w:r></w:p>".repeat(120)
        )),
    ];
    prop::collection::vec(piece, 0..8).prop_map(|v| v.concat())
}

proptest! {
    // Few shrinks: a regression here hangs, and each try leaves a thread running.
    #![proptest_config(ProptestConfig { cases: 32, max_shrink_iters: 4, ..ProptestConfig::default() })]

    /// However tall the notes, and with lines and rows of no height in them, pagination ends,
    /// and every note shows.
    #[test]
    fn note_pagination_always_ends(
        notes in prop::collection::vec(note_markup(), 1..4),
        endnote in note_markup(),
        filler in 0usize..30,
    ) {
        let mut body = String::new();
        for (i, _) in notes.iter().enumerate() {
            body += &format!("<w:p>{}{}</w:p>", run(&format!("Body {i}")), reference("footnote", &(i + 1).to_string()));
            for k in 0..filler {
                body += &para(&format!("filler {k}"));
            }
        }
        body += &format!("<w:p>{}{}</w:p>", run("Last"), reference("endnote", "50"));
        let footnotes: Vec<(String, String)> = notes.iter().enumerate().map(|(i, n)| ((i + 1).to_string(), n.clone())).collect();
        let v = WordView::open(&docx(&body, &footnotes, &[("50".into(), endnote)])).unwrap();
        let mut v = layout_finishes(v)?;
        prop_assert!(v.page_count() >= 1);
        // After an edit too.
        v.set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
        v.insert_text("more ");
        layout_finishes(v)?;
    }

}

// ---- find and replace ----

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Replacing what's found in a header, footer or note changes that story, never the body.
    #[test]
    fn replace_changes_the_story_found_in(words in "[ab ]{1,12}", q in "[ab]{1,2}", by in "[xyz]{1,3}", story in 0u8..3) {
        let body = format!("<w:p>{}{}</w:p>{}", run(&words), reference("footnote", "1"), para(&words));
        let mut v = WordView::open(&docx(&body, &[("1".into(), run(&words))], &[])).unwrap();
        let mut host = FixedMeasurer::default();
        v.layout(&mut host);
        let body_before = texts(v.body());
        let entered = match story {
            0 => enter_note(&mut v),
            1 => v.edit_header_footer(0, StoryKind::Header),
            _ => v.edit_header_footer(0, StoryKind::Footer),
        };
        prop_assert!(entered);
        if story > 0 {
            v.insert_text(&words);
        }
        let found = v.find(&q, false, false);
        let story_id = v.story();
        v.replace(&found, &by);
        prop_assert_eq!(v.story(), story_id, "replace stays in the story");
        prop_assert_eq!(texts(v.body()), body_before, "the body is untouched");
        prop_assert!(v.find(&q, false, false).is_empty(), "every match was replaced in {:?}", story_id);
    }

    /// With tracking on or off, find never matches deleted text, so replacing what it finds
    /// leaves nothing more to find.
    #[test]
    fn find_skips_deleted_text(words in prop::collection::vec("[ab ]{0,10}", 1..4), q in "[ab]{1,3}", by in "[xyz]{1,3}", tracking in any::<bool>(), rounds in 1usize..4) {
        let body: String = words.iter().map(|w| para(w)).collect();
        let mut v = WordView::open(&docx(&body, &[], &[])).unwrap();
        v.set_author("Ada");
        v.set_tracking(tracking);
        for _ in 0..rounds {
            let found = v.find(&q, false, false);
            for (path, a, b) in &found {
                let p = pos::para(v.body(), path).unwrap();
                let flat = text::flat(p);
                for (inline, (s, e)) in p.content.iter().zip(&flat.spans) {
                    if let Inline::Text(r) = inline {
                        prop_assert!(!(r.tracked.deleted.is_some() && *s < *b && *a < *e), "a match in deleted text");
                    }
                }
            }
            v.replace(&found, &by);
            prop_assert!(v.find(&q, false, false).is_empty());
        }
        let live: Vec<String> = words.iter().map(|w| text::replace_ci(w, &q, &by).0).collect();
        if tracking {
            v.resolve_revisions(true);
        }
        prop_assert_eq!(texts(v.body()), live);
    }
}

// ---- tracked changes ----

#[derive(Clone, Debug)]
enum Edit {
    TypeEnd(prop::sample::Index, String),
    TypeStart(prop::sample::Index, String),
    Clear(prop::sample::Index),
    Enter(prop::sample::Index),
}

fn edit() -> impl Strategy<Value = Edit> {
    let index = any::<prop::sample::Index>;
    prop_oneof![
        3 => (index(), "[a-z]{1,4}").prop_map(|(i, s)| Edit::TypeEnd(i, s)),
        2 => (index(), "[a-z]{1,4}").prop_map(|(i, s)| Edit::TypeStart(i, s)),
        2 => index().prop_map(Edit::Clear),
        1 => index().prop_map(Edit::Enter),
    ]
}

/// Does an edit where it shows the same with deleted text kept or gone: a paragraph's start
/// or end, or all of it.
fn do_edit(v: &mut WordView, e: &Edit) {
    let paths = para_paths(v.body());
    let at = |i: &prop::sample::Index| paths[i.index(paths.len())].clone();
    let end = |v: &WordView, p: &Path| pos::para(v.body(), p).map(text::len).unwrap_or(0);
    match e {
        Edit::TypeEnd(i, s) => {
            let p = at(i);
            v.set_selection(Selection::caret(Pos::new(p.clone(), end(v, &p))));
            v.insert_text(s);
        }
        Edit::TypeStart(i, s) => {
            v.set_selection(Selection::caret(Pos::new(at(i), 0)));
            v.insert_text(s);
        }
        Edit::Clear(i) => {
            let p = at(i);
            let n = end(v, &p);
            if n > 0 {
                v.set_selection(Selection { anchor: Pos::new(p.clone(), 0), focus: Pos::new(p, n) });
                v.backspace(false);
            }
        }
        Edit::Enter(i) => {
            let p = at(i);
            v.set_selection(Selection::caret(Pos::new(p.clone(), end(v, &p))));
            v.enter();
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Edits made with tracking on, all accepted, are the edits made without it; all
    /// rejected, the document as it was.
    #[test]
    fn accept_all_is_untracked_and_reject_all_is_the_original(words in prop::collection::vec("[a-z]{1,8}", 1..4), edits in prop::collection::vec(edit(), 1..8)) {
        let body: String = words.iter().map(|w| para(w)).collect();
        let bytes = docx(&body, &[], &[]);
        let mut tracked = WordView::open(&bytes).unwrap();
        tracked.set_author("Ada");
        tracked.set_tracking(true);
        let mut plain = WordView::open(&bytes).unwrap();
        for e in &edits {
            do_edit(&mut tracked, e);
            do_edit(&mut plain, e);
        }
        let mut accepted = WordView::from_document(tracked.doc.clone());
        accepted.resolve_revisions(true);
        prop_assert_eq!(texts(accepted.body()), texts(plain.body()));
        let mut rejected = WordView::from_document(tracked.doc.clone());
        rejected.resolve_revisions(false);
        prop_assert_eq!(texts(rejected.body()), words.clone());
        prop_assert!(rejected.revisions().is_empty() && accepted.revisions().is_empty());
    }

}

// ---- numbering ----

const FORMATS: &[&str] = &[
    "decimal",
    "lowerLetter",
    "upperLetter",
    "lowerRoman",
    "upperRoman",
    "decimalZero",
    "ordinal",
    "ideographTraditional",
    "ideographZodiac",
    "bullet",
    "none",
    "chineseCounting",
    "japaneseCounting",
    "koreanDigital",
    "cardinalText",
    "ordinalText",
    "thaiCounting",
];

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Lists starting anywhere, up to the last number there is, count without overflowing and
    /// make labels of a sensible size.
    #[test]
    fn lists_starting_anywhere_label_safely(
        start in prop_oneof![Just(u32::MAX), Just(u32::MAX - 1), any::<u32>()],
        override_start in prop::option::of(prop_oneof![Just(u32::MAX), any::<u32>()]),
        format in prop::sample::select(FORMATS),
        levels in prop::collection::vec(0u8..3, 1..12),
    ) {
        let lvl = |i: u8| format!(r#"<w:lvl w:ilvl="{i}"><w:start w:val="{start}"/><w:numFmt w:val="{format}"/><w:lvlText w:val="%1.%2.%3"/></w:lvl>"#);
        let over = override_start.map(|s| format!(r#"<w:lvlOverride w:ilvl="0"><w:startOverride w:val="{s}"/></w:lvlOverride>"#)).unwrap_or_default();
        let xml = format!(
            r#"<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="0">{}{}{}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/>{over}</w:num></w:numbering>"#,
            lvl(0), lvl(1), lvl(2)
        );
        let n = Numbering::parse(&office_core::xml::parse(xml.as_bytes()).unwrap());
        let labels = n.labels(levels.iter().map(|l| Some(("1".to_string(), *l))));
        prop_assert_eq!(labels.len(), levels.len());
        for l in labels.iter().flatten() {
            prop_assert!(l.chars().count() <= 4000, "a label {} characters long", l.len());
        }
    }
}

// ---- changes from other copies ----

fn wild() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(json!(u64::MAX)),
        Just(json!(i64::MAX)),
        Just(json!(u32::MAX)),
        Just(json!(1u64 << 32)),
        Just(json!(-1)),
        Just(json!(0)),
        Just(json!(1)),
        Just(json!(2)),
        Just(json!("x")),
        Just(Value::Null),
        Just(json!(1.5)),
    ]
}

fn huge() -> impl Strategy<Value = Value> {
    prop_oneof![Just(json!(u64::MAX)), Just(json!(i64::MAX)), Just(json!(u32::MAX)), Just(json!(1u64 << 32)), Just(json!(u64::MAX - 1))]
}

fn wild_step() -> impl Strategy<Value = Value> {
    // Mostly a story and list that are there, so the numbers are what's wrong.
    let story =
        prop_oneof![6 => Just(json!("b")), 1 => prop::sample::select(vec![json!("s9999"), json!("n4294967296"), json!("?"), Value::Null])];
    let at = prop_oneof![6 => Just(json!([])), 1 => prop::sample::select(vec![json!([0, 0, 0]), json!([u32::MAX]), json!([0, 99, 99]), json!("x")])];
    let index = prop_oneof![3 => (0u64..3).prop_map(|i| json!(i)), 1 => huge(), 1 => wild()];
    let n = prop_oneof![3 => huge(), 1 => wild()];
    let after = prop_oneof![Just(json!([])), Just(json!([{ "type": "paragraph" }])), Just(json!("junk")), Just(Value::Null)];
    prop_oneof![
        4 => (story, at, index, n, after).prop_map(|(story, at, index, n, after)| json!({
            "k": "text", "story": story, "at": at, "index": index, "n": n, "before": "0", "after": after,
        })),
        2 => (prop_oneof![2 => huge(), 1 => wild()], prop::sample::select(vec![json!("0"), Value::Null])).prop_map(|(block, before)| json!({
            "k": "origin", "block": block, "before": before, "after": "<w:p/>",
        })),
        1 => Just(json!({ "k": "nonsense" })),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Changes from another copy with numbers past anything (a count of `u64::MAX` blocks, a
    /// block that isn't there) are dropped, never a panic, and change nothing.
    #[test]
    fn malformed_changes_from_others_are_dropped(steps in prop::collection::vec(wild_step(), 1..4), seq in 1u64..5, base in wild()) {
        let bytes = docx(&format!("{}{}{}", para("one"), table(&TableShape { rows: 2, cols: 2, merge: (0, 0, 1, 1) }), para("two")), &[], &[]);
        let mut v = WordView::open(&bytes).unwrap();
        v.collab_start("c0");
        let before = texts(v.body());
        // As the relay sends a change: its steps with any media and settings that go with them.
        let op = json!({ "seq": seq, "client": "c1", "id": "x", "base": base, "steps": { "steps": steps } });
        v.collab_receive(&op);
        prop_assert_eq!(texts(v.body()), before);
        let mut host = FixedMeasurer::default();
        let _ = v.overlay(&mut host);
    }
}

#[test]
fn switching_bullets_and_numbers_at_same_level_works_in_body_and_table_cells() {
    let bytes = docx(&format!("{}{}", para("body item"), table(&TableShape { rows: 1, cols: 1, merge: (0, 0, 1, 1) })), &[], &[]);
    let mut v = WordView::open(&bytes).unwrap();
    let mut host = FixedMeasurer::default();

    for path in [Path(vec![0]), Path(vec![1, 0, 0, 0])] {
        v.set_selection(Selection::caret(Pos::new(path.clone(), 0)));
        v.list(Some(ListKind::Bullets));
        let bullet_id = office_word::list_of(&v.doc, pos::para(v.body(), &path).unwrap()).map(|(id, _)| id.to_owned());
        assert!(bullet_id.is_some(), "expected bullet list at {path:?}");

        v.list(Some(ListKind::Numbers));
        let num_id = office_word::list_of(&v.doc, pos::para(v.body(), &path).unwrap()).map(|(id, _)| id.to_owned());
        assert!(num_id.is_some() && num_id != bullet_id, "bullet -> number switch was ignored at {path:?}");

        // Undo restores bullets; redo restores numbers; switching back to bullets works too.
        assert!(v.undo());
        assert_eq!(office_word::list_of(&v.doc, pos::para(v.body(), &path).unwrap()).map(|(id, _)| id.to_owned()), bullet_id);
        assert!(v.redo());
        assert_eq!(office_word::list_of(&v.doc, pos::para(v.body(), &path).unwrap()).map(|(id, _)| id.to_owned()), num_id);

        v.list(Some(ListKind::Bullets));
        let back_bullet = office_word::list_of(&v.doc, pos::para(v.body(), &path).unwrap()).map(|(id, _)| id.to_owned());
        assert!(back_bullet.is_some() && back_bullet != num_id, "number -> bullet switch was ignored at {path:?}");

        // Survives save & reopen.
        let saved = v.save().unwrap();
        let reopened = WordView::open(&saved).unwrap();
        assert_eq!(
            office_word::list_of(&reopened.doc, pos::para(reopened.body(), &path).unwrap()).map(|(id, _)| id.to_owned()),
            back_bullet
        );
        let _ = v.overlay(&mut host);
    }
}
