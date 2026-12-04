//! Property-based tests for `office-core` covering historical bug fixes and core invariants.
//!
//! Run more cases with `PROPTEST_CASES=2000 cargo test -p office-core --test properties`.

use std::io::{Cursor, Write};
use std::sync::Arc;

use office_core::formats::csv;
use office_core::model::{Body, CellRef, Document, Kind, Origin, Range, Sheet, SheetCell, SheetRow, Value};
use office_core::opc::content_types::types;
use office_core::opc::{names, Package};
use office_core::xml::{self, ns, Attr, Declaration, Element, Node, XmlDoc};
use office_core::Compiler;
use proptest::prelude::*;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

fn seg_strategy() -> impl Strategy<Value = String> {
    prop_oneof![Just(String::new()), Just(".".to_string()), Just("..".to_string()), "[a-zA-Z0-9._-]{1,12}", "[a-z]{1,4}%20[a-z]{1,4}",]
}

fn clean_part_strategy() -> impl Strategy<Value = String> {
    prop::collection::vec("[a-zA-Z0-9_-]{1,8}", 1..=4).prop_map(|mut segs| {
        let last = segs.last_mut().unwrap();
        last.push_str(".xml");
        segs.join("/")
    })
}

fn build_xlsx_bytes(sheet_xml: &str, sst_xml: Option<&str>) -> Vec<u8> {
    let mut pkg = Package::new();
    let mut wb = Element::new(ns::X, "workbook");
    wb.declare(None, ns::X);
    wb.declare(Some("r"), ns::R);
    let mut sheets = Element::new(ns::X, "sheets");
    sheets.push(Element::new(ns::X, "sheet").with_attr("", "name", "Sheet1").with_attr("", "sheetId", "1").with_attr(ns::R, "id", "rId1"));
    wb.push(sheets);
    pkg.put_xml("xl/workbook.xml", &XmlDoc::new(wb), types::XLSX_MAIN);
    pkg.relate("", office_core::opc::rels::kind::OFFICE_DOCUMENT, "xl/workbook.xml").unwrap();
    pkg.put("xl/worksheets/sheet1.xml", sheet_xml.as_bytes().to_vec(), types::XLSX_SHEET);
    pkg.relate("xl/workbook.xml", office_core::opc::rels::kind::WORKSHEET, "xl/worksheets/sheet1.xml").unwrap();
    if let Some(sst) = sst_xml {
        pkg.put("xl/sharedStrings.xml", sst.as_bytes().to_vec(), types::XLSX_SHARED_STRINGS);
        pkg.relate("xl/workbook.xml", office_core::opc::rels::kind::SHARED_STRINGS, "xl/sharedStrings.xml").unwrap();
    }
    pkg.to_bytes().unwrap()
}

fn xml_escape_text(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn find_descendant_mut<'a>(el: &'a mut Element, target_ns: &str, local: &str) -> Option<&'a mut Element> {
    for child in el.elements_mut() {
        if child.is(target_ns, local) {
            return Some(child);
        }
        if let Some(found) = find_descendant_mut(child, target_ns, local) {
            return Some(found);
        }
    }
    None
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    // ---- OPC path resolution & traversal immunity ----

    #[test]
    fn opc_resolve_never_escapes_or_retains_dotdot(
        src_segs in prop::collection::vec("[a-z]{1,6}", 0..=4),
        leading_slash in any::<bool>(),
        target_segs in prop::collection::vec(seg_strategy(), 0..=8),
        fragment in prop_oneof![Just(String::new()), "#[a-z]{0,5}", "\\?[a-z]{0,5}"],
    ) {
        let source = if src_segs.is_empty() {
            String::new()
        } else {
            format!("{}/part.xml", src_segs.join("/"))
        };
        let target = format!("{}{}{}", if leading_slash { "/" } else { "" }, target_segs.join("/"), fragment);
        let resolved = names::resolve(&source, &target);
        prop_assert!(!resolved.starts_with('/'), "leading slash in {:?}", resolved);
        prop_assert!(!resolved.split('/').any(|s| s == ".." || s == "."), "unnormalized segment in {:?}", resolved);
    }

    #[test]
    fn opc_relative_resolve_round_trip(
        src in prop_oneof![Just(String::new()), clean_part_strategy()],
        part in clean_part_strategy(),
    ) {
        let rel = names::relative(&src, &part);
        prop_assert_eq!(names::resolve(&src, &rel), part);
    }

    // ---- Commit 9bcdd0a9: ZIP backslash entry normalization ----

    #[test]
    fn package_reads_backslash_entries_and_normalizes_on_write(
        folder in "[a-z]{1,6}",
        file in "[a-z]{1,6}",
        payload in prop::collection::vec(any::<u8>(), 0..128),
    ) {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let opts = SimpleFileOptions::default();
        zip.start_file("[Content_Types].xml", opts).unwrap();
        zip.write_all(br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#).unwrap();
        let win_name = format!("{folder}\\{file}.bin");
        let posix_name = format!("{folder}/{file}.bin");
        zip.start_file(&win_name, opts).unwrap();
        zip.write_all(&payload).unwrap();
        let raw = zip.finish().unwrap().into_inner();

        let pkg = Package::read(&raw).unwrap();
        prop_assert!(pkg.has(&posix_name));
        prop_assert_eq!(pkg.part(&posix_name).unwrap(), payload.as_slice());

        let saved = pkg.to_bytes().unwrap();
        let reopened = Package::read(&saved).unwrap();
        prop_assert!(reopened.part_names().all(|n| !n.contains('\\')));
        prop_assert_eq!(reopened.part(&posix_name).unwrap(), payload.as_slice());
    }

    // ---- Package put/replace/remove/clone invariants ----

    #[test]
    fn package_put_replace_remove_clone_invariants(
        ops in prop::collection::vec((0u8..4, 0u8..8, prop::collection::vec(any::<u8>(), 0..32)), 1..30),
    ) {
        let mut pkg = Package::new();
        let mut model: std::collections::HashMap<String, Vec<u8>> = std::collections::HashMap::new();
        for (op, idx, data) in ops {
            let name = format!("parts/item{idx}.bin");
            let upper = format!("PARTS/ITEM{idx}.BIN");
            match op {
                0 => {
                    pkg.put(&name, data.clone(), "application/octet-stream");
                    model.insert(name, data);
                }
                1 => {
                    let res = pkg.replace(&upper, data.clone());
                    if let std::collections::hash_map::Entry::Occupied(mut e) = model.entry(name) {
                        prop_assert!(res.is_ok());
                        e.insert(data);
                    } else {
                        prop_assert!(res.is_err());
                    }
                }
                2 => {
                    pkg.remove(&upper);
                    model.remove(&name);
                }
                _ => {
                    // Clone independence: mutating a clone never mutates original.
                    let mut cloned = pkg.clone();
                    cloned.put(&name, vec![99], "application/octet-stream");
                    prop_assert_eq!(pkg.has(&name), model.contains_key(&name));
                }
            }
            for k in 0u8..8 {
                let n = format!("parts/item{k}.bin");
                prop_assert_eq!(pkg.has(&n), model.contains_key(&n));
                if let Some(expected) = model.get(&n) {
                    prop_assert_eq!(pkg.part(&n).unwrap(), expected.as_slice());
                }
            }
        }
    }

    // ---- Commit fdb8aa98: XML depth limit & UTF-16 odd-byte rejection & XML round-trip ----

    #[test]
    fn xml_enforces_max_depth(depth in 1usize..=310) {
        let mut s = String::with_capacity(depth * 7);
        for _ in 0..depth {
            s.push_str("<a>");
        }
        for _ in 0..depth {
            s.push_str("</a>");
        }
        let res = xml::parse(s.as_bytes());
        if depth <= 256 {
            prop_assert!(res.is_ok(), "depth {} should parse: {:?}", depth, res);
        } else {
            prop_assert!(res.is_err(), "depth {} should be rejected", depth);
        }
    }

    #[test]
    fn xml_utf16_roundtrip_and_odd_length_rejected(
        text in "[a-zA-Z0-9 _.,!?:;\\-\\u{00E9}\\u{05D0}\\u{4E2D}]{0,40}",
        big_endian in any::<bool>(),
        trailing_byte in any::<u8>(),
    ) {
        let src = format!("<root>{}</root>", xml_escape_text(&text));
        let mut bytes = if big_endian { vec![0xFE, 0xFF] } else { vec![0xFF, 0xFE] };
        for unit in src.encode_utf16() {
            bytes.extend_from_slice(&if big_endian { unit.to_be_bytes() } else { unit.to_le_bytes() });
        }
        let parsed = xml::parse(&bytes).unwrap();
        prop_assert_eq!(parsed.root.text(), text);

        // Appending a single stray byte produces truncated UTF-16, which must fail cleanly.
        bytes.push(trailing_byte);
        prop_assert!(xml::parse(&bytes).is_err());
    }

    #[test]
    fn xml_roundtrip_preserves_text_and_attrs(
        tag in "[a-z]{1,6}",
        attr_val in "[a-zA-Z0-9 &<>'\"\\n\\t]{0,30}",
        body_text in "[a-zA-Z0-9 &<>'\"\\n\\t\\u{00E9}\\u{4E2D}]{0,40}",
    ) {
        let mut root = Element::new(ns::X, &tag);
        root.declare(None, ns::X);
        root.attrs.push(Attr { prefix: None, local: "v".into(), ns: None, value: attr_val.clone() });
        if !body_text.is_empty() {
            root.children.push(Node::Text(body_text.clone()));
        }
        let doc = XmlDoc { declaration: Some(Declaration { version: "1.0".into(), standalone: Some("yes".into()) }), before: vec![], root, after: vec![] };
        let back = xml::parse(&doc.to_bytes()).unwrap();
        prop_assert_eq!(back.root.local.as_str(), tag.as_str());
        prop_assert_eq!(back.root.attr("v"), Some(attr_val.as_str()));
        prop_assert_eq!(back.root.text(), body_text);
    }

    // ---- CellRef & Range bijection, bounds, and $-placement invariants ----

    #[test]
    fn cellref_roundtrip_over_all_excel_bounds(row in 0u32..1_048_576, col in 0u32..16_384) {
        let r = CellRef::new(row, col);
        let s = r.to_string();
        prop_assert_eq!(CellRef::parse(&s), Some(r));
        let abs = format!("${}${}", CellRef::column_name(col), row + 1);
        prop_assert_eq!(CellRef::parse(&abs), Some(r));
    }

    #[test]
    fn cellref_rejects_misplaced_dollar_signs(
        a in "[A-Z]",
        b in "[A-Z]",
        r1 in 1u32..99,
        r2 in 0u32..99,
    ) {
        let bad1 = format!("{a}${b}{r1}");
        let bad2 = format!("{a}{b}{r1}${r2}");
        let bad3 = format!("{a}{b}{r1}$");
        prop_assert_eq!(CellRef::parse(&bad1), None, "accepted {:?}", bad1);
        prop_assert_eq!(CellRef::parse(&bad2), None, "accepted {:?}", bad2);
        prop_assert_eq!(CellRef::parse(&bad3), None, "accepted {:?}", bad3);
    }

    #[test]
    fn range_parse_always_normalizes(
        r1 in 0u32..50_000,
        c1 in 0u32..16_384,
        r2 in 0u32..50_000,
        c2 in 0u32..16_384,
    ) {
        let s = format!("{}:{}", CellRef::new(r1, c1), CellRef::new(r2, c2));
        let rg = Range::parse(&s).unwrap();
        prop_assert_eq!(rg.start, CellRef::new(r1.min(r2), c1.min(c2)));
        prop_assert_eq!(rg.end, CellRef::new(r1.max(r2), c1.max(c2)));
        prop_assert_eq!(rg.rows(), r1.abs_diff(r2) + 1);
        prop_assert_eq!(rg.cols(), c1.abs_diff(c2) + 1);
    }

    // ---- PR #214 Differential Property Test: XLSX fast byte-slice reader vs DOM slow path ----

    #[test]
    fn xlsx_fast_reader_matches_slow_element_reader(
        cells in prop::collection::vec(
            (
                0u32..12,
                0u32..8,
                prop_oneof![
                    (-1_000_000i64..1_000_000).prop_map(|n| (None, format!("{n}"))),
                    Just((Some("n"), "NaN".to_string())),
                    Just((Some("n"), "inf".to_string())),
                    Just((Some("b"), "1".to_string())),
                    Just((Some("b"), "0".to_string())),
                    Just((Some("e"), "#DIV/0!".to_string())),
                    "[a-zA-Z0-9]{1,12}".prop_map(|s| (Some("inlineStr"), s)),
                    "[a-z]{1,4}_x000A_[a-z]{1,4}".prop_map(|s| (Some("inlineStr"), s)),
                    " [a-z]{1,6} ".prop_map(|s| (Some("inlineStr"), s)),
                    Just((Some("s"), "0".to_string())),
                    Just((Some("s"), "1".to_string())),
                    "[a-zA-Z0-9]{1,10}".prop_map(|s| (Some("str"), s)),
                ],
                prop::option::of(0u32..5),
            ),
            0..40,
        ),
    ) {
        let sst = format!(
            r#"<sst xmlns="{}" count="2" uniqueCount="2"><si><t>hello</t></si><si><t xml:space="preserve"> spaced </t></si></sst>"#,
            ns::X
        );
        let build_sheet = |force_slow: bool| -> String {
            let mut xml = format!(r#"<worksheet xmlns="{}"><sheetData>"#, ns::X);
            // Emit rows in the random order given (including possible duplicate row/col indices!)
            for (r, c, (kind, val), style) in &cells {
                let row_attr = if force_slow { r#" customHeight="1""# } else { "" };
                let r1 = r + 1;
                let cref = CellRef::new(*r, *c).to_string();
                let s_attr = style.map(|s| format!(r#" s="{s}""#)).unwrap_or_default();
                xml.push_str(&format!(r#"<row r="{r1}"{row_attr}>"#));
                match *kind {
                    Some("inlineStr") => {
                        xml.push_str(&format!(r#"<c r="{cref}"{s_attr} t="inlineStr"><is><t>{val}</t></is></c>"#));
                    }
                    Some(t) => {
                        xml.push_str(&format!(r#"<c r="{cref}"{s_attr} t="{t}"><v>{val}</v></c>"#));
                    }
                    None => {
                        xml.push_str(&format!(r#"<c r="{cref}"{s_attr}><v>{val}</v></c>"#));
                    }
                }
                xml.push_str("</row>");
            }
            xml.push_str("</sheetData></worksheet>");
            xml
        };

        let compiler = Compiler::new();
        let fast_doc = compiler.read(&build_xlsx_bytes(&build_sheet(false), Some(&sst)), Some("fast.xlsx")).unwrap();
        let slow_doc = compiler.read(&build_xlsx_bytes(&build_sheet(true), Some(&sst)), Some("slow.xlsx")).unwrap();
        let (Body::Workbook { sheets: fs }, Body::Workbook { sheets: ss }) = (&fast_doc.body, &slow_doc.body) else {
            panic!("expected workbook");
        };
        let (f, s) = (&fs[0], &ss[0]);
        // Structural invariants on both: rows strictly ascending, cells strictly ascending, all numbers finite.
        for sheet in [f, s] {
            prop_assert!(sheet.rows.windows(2).all(|w| w[0].index < w[1].index), "duplicate or unsorted rows");
            for row in &sheet.rows {
                prop_assert!(row.cells.windows(2).all(|w| w[0].col < w[1].col), "duplicate or unsorted cells");
                for cell in &row.cells {
                    if let Value::Number(n) = cell.value {
                        prop_assert!(n.is_finite(), "non-finite number {}", n);
                    }
                    // Sheet::cell binary search must agree with row traversal.
                    prop_assert_eq!(sheet.cell(CellRef::new(row.index, cell.col)), Some(cell));
                }
            }
        }
        // Differential equivalence: every cell's value, formula, and style match between fast and slow paths!
        prop_assert_eq!(f.rows.len(), s.rows.len());
        for (fr, sr) in f.rows.iter().zip(&s.rows) {
            prop_assert_eq!(fr.index, sr.index);
            prop_assert_eq!(fr.cells.len(), sr.cells.len());
            for (fc, sc) in fr.cells.iter().zip(&sr.cells) {
                prop_assert_eq!(fc.col, sc.col);
                prop_assert_eq!(&fc.value, &sc.value);
                prop_assert_eq!(&fc.formula, &sc.formula);
                prop_assert_eq!(fc.style, sc.style);
            }
        }
    }

    // ---- Commit cee6b874: sheet names with escaped chars up to 31 unescaped chars save & reopen ----

    #[test]
    fn sheet_name_with_escapes_up_to_31_chars_saves_and_reopens(
        prefix in "[a-zA-Z0-9]{1,20}",
        suffix in "[a-zA-Z0-9]{1,10}",
    ) {
        let name = format!("{prefix}_x000A_{suffix}");
        // Unescaped char count is prefix.len() + 1 + suffix.len() <= 31.
        let mut doc = Document::new(Kind::Sheets);
        let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
        sheets[0].name = name.clone();
        sheets[0].set(CellRef::new(0, 0), Value::Number(42.0));
        let compiler = Compiler::new();
        let bytes = compiler.write(&doc, Kind::Sheets).unwrap();
        let back = compiler.read(&bytes, Some("test.xlsx")).unwrap();
        let Body::Workbook { sheets: back_sheets } = &back.body else { unreachable!() };
        prop_assert_eq!(&back_sheets[0].name, &name);
    }

    // ---- CSV round-trip property ----

    #[test]
    fn csv_roundtrip_preserves_rectangular_text_grid(
        rows in prop::collection::vec(
            prop::collection::vec("[a-zA-Z0-9 ,\"\\n]{0,12}", 1..=6),
            1..=8,
        ),
    ) {
        let mut sheet = Sheet::new("Data");
        for (r, row) in rows.iter().enumerate() {
            let mut cells = Vec::new();
            for (c, text) in row.iter().enumerate() {
                if !text.is_empty() {
                    cells.push(SheetCell {
                        col: c as u32,
                        value: Value::Text(Arc::from(text.as_str())),
                        formula: None,
                        style: None,
                        origin: Origin::default(),
                        inline_str: Default::default(),
                    });
                }
            }
            if !cells.is_empty() {
                sheet.rows.push(SheetRow { index: r as u32, cells, origin: Origin::default() });
            }
        }
        let mut doc = Document::new(Kind::Csv);
        doc.body = Body::Workbook { sheets: vec![sheet] };
        let written = csv::write(&doc).unwrap();
        let back = csv::read(&written, "Data", false).unwrap();
        let (Body::Workbook { sheets: orig }, Body::Workbook { sheets: round }) = (&doc.body, &back.body) else {
            unreachable!();
        };
        let o_rows = orig[0].to_text_rows().unwrap();
        let r_rows = round[0].to_text_rows().unwrap();
        // Compare cell-by-cell up to max dims (CSV drops trailing empty rows/cols).
        let max_r = o_rows.len().max(r_rows.len());
        for r in 0..max_r {
            let orow = o_rows.get(r).map(Vec::as_slice).unwrap_or(&[]);
            let rrow = r_rows.get(r).map(Vec::as_slice).unwrap_or(&[]);
            let max_c = orow.len().max(rrow.len());
            for c in 0..max_c {
                let ov = orow.get(c).map(String::as_str).unwrap_or("");
                let rv = rrow.get(c).map(String::as_str).unwrap_or("");
                prop_assert_eq!(rv, ov, "mismatch at ({}, {})", r, c);
            }
        }
    }
}

#[test]
fn cellref_display_u32_max_does_not_overflow() {
    let r = CellRef::new(u32::MAX, 0);
    assert_eq!(r.to_string(), "A4294967296");
}

#[test]
fn password_protected_ole_container_reports_password_not_legacy_binary() {
    // Commit 91a8636c: OLE CFB magic + EncryptedPackage marker reports password protection.
    let mut bytes = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    bytes.resize(512, 0);
    // UTF-16LE "EncryptedPackage"
    for ch in "EncryptedPackage".encode_utf16() {
        bytes.extend_from_slice(&ch.to_le_bytes());
    }
    let err = Compiler::new().read(&bytes, Some("secret.docx")).unwrap_err().to_string().to_lowercase();
    assert!(err.contains("password") || err.contains("encrypted"), "unexpected error: {err}");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    // ---- Commit 5e6a50b4: DOCX table sibling order preserved across arbitrary interleavings ----

    #[test]
    fn docx_table_and_paragraph_sibling_order_roundtrips(
        // Sequence of block kinds: false = paragraph, true = 1x1 table
        kinds in prop::collection::vec(any::<bool>(), 1..=10),
    ) {
        use office_core::model::{Block, Cell, Paragraph, Row, Run, Table};
        let mut doc = Document::new(Kind::Word);
        let mut blocks = Vec::new();
        for (i, is_table) in kinds.iter().enumerate() {
            let label = format!("item-{i}");
            if *is_table {
                let mut cell = Cell::default();
                cell.blocks.push(Block::Paragraph(Paragraph {
                    content: vec![office_core::model::Inline::Text(Run::new(label))],
                    ..Default::default()
                }));
                let table = Table {
                    rows: vec![Row { cells: vec![cell], ..Default::default() }],
                    ..Default::default()
                };
                blocks.push(Block::Table(table));
            } else {
                blocks.push(Block::Paragraph(Paragraph {
                    content: vec![office_core::model::Inline::Text(Run::new(label))],
                    ..Default::default()
                }));
            }
        }
        doc.body = Body::Flow { blocks };
        let compiler = Compiler::new();
        let bytes = compiler.write(&doc, Kind::Word).unwrap();
        let back = compiler.read(&bytes, Some("order.docx")).unwrap();
        let Body::Flow { blocks: back_blocks } = &back.body else {
            panic!("expected Word body");
        };
        let back_kinds: Vec<bool> = back_blocks.iter().map(|b| matches!(b, Block::Table(_))).collect();
        prop_assert_eq!(back_kinds, kinds);
    }

    // ---- Commit ade662c0: Table grid preservation in Word (w:tblGridChange) & PowerPoint (a:gridCol extLst) ----

    #[test]
    fn table_grid_metadata_survives_unchanged_save_in_word_and_pptx(
        widths_twips in prop::collection::vec(200i64..4000, 1..=8),
        col_id_base in 1000u32..50_000,
    ) {
        use office_core::units::Emu;
        let compiler = Compiler::new();

        // 1. Word: w:tblGrid with w:tblGridChange survives read -> unchanged save -> reopen.
        let mut word_doc = Document::new(Kind::Word);
        let row_cells = widths_twips.iter().enumerate().map(|(i, _)| format!("c{i}")).collect::<Vec<_>>();
        let mut tbl = office_core::model::Table::from_text(&[row_cells], Emu(5_000_000));
        tbl.columns = widths_twips.iter().map(|&t| Emu::from_twips(t)).collect();
        word_doc.body = Body::Flow { blocks: vec![office_core::model::Block::Table(tbl.clone())] };
        let base_docx = compiler.write(&word_doc, Kind::Word).unwrap();
        let mut pkg = Package::read(&base_docx).unwrap();
        let mut doc_xml = pkg.xml("word/document.xml").unwrap();
        let grid = find_descendant_mut(&mut doc_xml.root, ns::W, "tblGrid").unwrap();
        let mut change = Element::new(ns::W, "tblGridChange").with_attr(ns::W, "id", "7");
        let mut inner_grid = Element::new(ns::W, "tblGrid");
        for &t in &widths_twips {
            inner_grid.push(Element::new(ns::W, "gridCol").with_attr(ns::W, "w", (t + 60).to_string()));
        }
        change.push(inner_grid);
        grid.push(change);
        pkg.put_xml("word/document.xml", &doc_xml, types::DOCX_MAIN);
        let with_change = pkg.to_bytes().unwrap();

        let opened = compiler.read(&with_change, Some("grid.docx")).unwrap();
        let resaved = compiler.write(&opened, Kind::Word).unwrap();
        let resaved_pkg = Package::read(&resaved).unwrap();
        let resaved_xml = resaved_pkg.xml("word/document.xml").unwrap();
        let saved_grid = resaved_xml.root.descendant(ns::W, "tblGrid").unwrap();
        prop_assert!(saved_grid.child(ns::W, "tblGridChange").is_some(), "w:tblGridChange dropped on save");
        prop_assert_eq!(saved_grid.children_named(ns::W, "gridCol").count(), widths_twips.len());

        // 2. PowerPoint: a:gridCol extLst (a16:colId) survives read -> unchanged save -> reopen.
        let mut pptx_doc = Document::new(Kind::Slides);
        let frame = office_core::model::Frame {
            id: 2,
            name: "Table 1".into(),
            description: None,
            hidden: false,
            shape: Default::default(),
            placeholder: None,
            link: None,
            content: office_core::model::FrameContent::Table { table: tbl },
            origin: Origin::default(),
        };
        pptx_doc.body = Body::Slides {
            size: office_core::model::SlideSize::default(),
            slides: vec![office_core::model::Slide { frames: vec![frame], ..Default::default() }],
        };
        let base_pptx = compiler.write(&pptx_doc, Kind::Slides).unwrap();
        let mut ppkg = Package::read(&base_pptx).unwrap();
        let mut slide_xml = ppkg.xml("ppt/slides/slide1.xml").unwrap();
        let pgrid = find_descendant_mut(&mut slide_xml.root, ns::A, "tblGrid").unwrap();
        let expected_ids: Vec<String> = (0..widths_twips.len()).map(|i| (col_id_base + i as u32).to_string()).collect();
        for (col_el, cid) in pgrid.elements_mut().filter(|e| e.is(ns::A, "gridCol")).zip(&expected_ids) {
            let col_id = Element::new("http://schemas.microsoft.com/office/drawing/2014/main", "colId").with_attr("", "val", cid);
            let ext = Element::new(ns::A, "ext").with_attr("", "uri", "{9D8B030D-6E8A-4147-A177-3AD203B41FA5}").with_child(col_id);
            col_el.push(Element::new(ns::A, "extLst").with_child(ext));
        }
        ppkg.put_xml("ppt/slides/slide1.xml", &slide_xml, types::PPTX_SLIDE);
        let with_col_ids = ppkg.to_bytes().unwrap();

        let opened_p = compiler.read(&with_col_ids, Some("grid.pptx")).unwrap();
        let resaved_p = compiler.write(&opened_p, Kind::Slides).unwrap();
        let resaved_ppkg = Package::read(&resaved_p).unwrap();
        let resaved_slide = resaved_ppkg.xml("ppt/slides/slide1.xml").unwrap();
        let got_ids: Vec<String> = resaved_slide
            .root
            .descendant(ns::A, "tblGrid")
            .unwrap()
            .children_named(ns::A, "gridCol")
            .filter_map(|c| c.descendant("http://schemas.microsoft.com/office/drawing/2014/main", "colId"))
            .filter_map(|id| id.attr("val").map(str::to_string))
            .collect();
        prop_assert_eq!(got_ids, expected_ids);
    }

    // ---- Commit d6b603a7: SmartArt cached groups keep only shapes and never recurse infinitely ----

    #[test]
    fn smartart_nested_groups_keep_only_shapes_and_never_panic(
        depth in 1usize..=35,
        with_hostile_frame in any::<bool>(),
        label in "[a-zA-Z0-9]{1,10}",
    ) {
        use office_core::formats::diagram;
        use office_core::units::Emu;
        let mut inner = format!(
            r#"<dsp:sp><dsp:nvSpPr><dsp:cNvPr id="1" name=""/><dsp:cNvSpPr/></dsp:nvSpPr><dsp:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="100" cy="100"/></a:xfrm></dsp:spPr><dsp:txBody><a:bodyPr/><a:p><a:r><a:t>{label}</a:t></a:r></a:p></dsp:txBody></dsp:sp>"#
        );
        for d in 0..depth {
            let hostile = if with_hostile_frame {
                r#"<dsp:graphicFrame><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/diagram"><dgm:relIds xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:dm="rId1"/></a:graphicData></a:graphic></dsp:graphicFrame>"#
            } else {
                ""
            };
            inner = format!(
                r#"<dsp:grpSp><dsp:nvGrpSpPr><dsp:cNvPr id="{}" name=""/><dsp:cNvGrpSpPr/></dsp:nvGrpSpPr><dsp:grpSpPr/>{hostile}{inner}</dsp:grpSp>"#,
                d + 2
            );
        }
        let drawing_xml = format!(
            r#"<dsp:drawing xmlns:dsp="http://schemas.microsoft.com/office/drawing/2008/diagram" xmlns:a="{}"><dsp:spTree><dsp:nvGrpSpPr><dsp:cNvPr id="0" name=""/><dsp:cNvGrpSpPr/></dsp:nvGrpSpPr><dsp:grpSpPr/>{inner}</dsp:spTree></dsp:drawing>"#,
            ns::A
        );
        let mut pkg = Package::new();
        pkg.put("ppt/diagrams/drawing1.xml", drawing_xml.into_bytes(), "application/vnd.ms-office.drawingml.diagramDrawing+xml");
        let data_xml = format!(
            r#"<dgm:dataModel xmlns:dgm="{}" xmlns:a="{}"><dgm:ptLst/><dgm:cxnLst/><dgm:extLst><a:ext uri="http://schemas.microsoft.com/office/drawing/2008/diagram"><dsp:dataModelExt xmlns:dsp="http://schemas.microsoft.com/office/drawing/2008/diagram" relId="rId2"/></a:ext></dgm:extLst></dgm:dataModel>"#,
            ns::DGM,
            ns::A
        );
        pkg.put("ppt/diagrams/data1.xml", data_xml.into_bytes(), "application/vnd.openxmlformats-officedocument.drawingml.diagramData+xml");
        pkg.put("ppt/slides/slide1.xml", b"<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>".to_vec(), types::PPTX_SLIDE);
        let dm = pkg.relate("ppt/slides/slide1.xml", "http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramData", "ppt/diagrams/data1.xml").unwrap();
        let _dr = pkg.relate("ppt/slides/slide1.xml", "http://schemas.microsoft.com/office/2007/relationships/diagramDrawing", "ppt/diagrams/drawing1.xml").unwrap();
        let graphic_data = xml::parse_element(&format!(
            r#"<a:graphicData xmlns:a="{}" uri="{}"><dgm:relIds xmlns:dgm="{}" xmlns:r="{}" r:dm="{dm}"/></a:graphicData>"#,
            ns::A, ns::DGM, ns::DGM, ns::R
        )).unwrap();

        let shapes = diagram::shapes(&pkg, "ppt/slides/slide1.xml", &graphic_data, (Emu(1_000_000), Emu(1_000_000)));
        prop_assert_eq!(shapes.len(), 1);
        fn assert_no_graphic_frame(el: &Element) -> bool {
            if el.local == "graphicFrame" {
                return false;
            }
            el.elements().all(assert_no_graphic_frame)
        }
        prop_assert!(assert_no_graphic_frame(&shapes[0]), "hostile graphicFrame survived inside SmartArt group");
        prop_assert_eq!(shapes[0].text(), label);
    }

    // ---- Commit ce476ff9: Shared-string amplification budget stops cleanly with Err ----

    #[test]
    fn shared_string_amplification_exceeding_budget_fails_cleanly(
        chunk_kb in 512usize..=2048,
        extra_cells in 1usize..=8,
    ) {
        let len = chunk_kb * 1024;
        let big = "A".repeat(len);
        let sst = format!(r#"<sst xmlns="{}" count="1" uniqueCount="1"><si><t>{big}</t></si></sst>"#, ns::X);
        // Exceed 1 GiB (1 << 30) expanded text with compact shared-string references.
        let cells_needed = (1_073_741_824usize / len) + extra_cells;
        let mut sheet = format!(r#"<worksheet xmlns="{}"><sheetData>"#, ns::X);
        for r in 1..=cells_needed {
            sheet.push_str(&format!(r#"<row r="{r}"><c r="A{r}" t="s"><v>0</v></c></row>"#));
        }
        sheet.push_str("</sheetData></worksheet>");
        let bytes = build_xlsx_bytes(&sheet, Some(&sst));
        let err = Compiler::new().read(&bytes, Some("bomb.xlsx")).unwrap_err();
        prop_assert!(err.to_string().contains("too large") || err.to_string().contains("1 GB"), "unexpected error: {err}");
    }

    // ---- Commit 153cd858: Multi-sheet workbook round-trip + adding a chart keeps other sheets' shared strings ----

    #[test]
    fn multisheet_workbook_add_chart_preserves_other_sheets_shared_strings(
        extra_sheets in prop::collection::vec(
            prop::collection::vec("[a-zA-Z0-9 _-]{1,12}", 1..=6),
            1..=3,
        ),
        chart_vals in prop::collection::vec(1i32..500, 2..=5),
    ) {
        use office_core::model::{AnchorPoint, Chart, ChartAnchor, ChartGrouping, ChartKind, ChartSeries};
        let mut doc = Document::new(Kind::Sheets);
        let mut sheets = Vec::new();
        let mut s0 = Sheet::new("Data");
        s0.set(CellRef::new(0, 0), Value::Text("Label".into()));
        s0.set(CellRef::new(0, 1), Value::Text("Val".into()));
        for (i, &v) in chart_vals.iter().enumerate() {
            s0.set(CellRef::new(i as u32 + 1, 0), Value::Text(format!("Cat{i}").into()));
            s0.set(CellRef::new(i as u32 + 1, 1), Value::Number(f64::from(v)));
        }
        sheets.push(s0);
        for (si, texts) in extra_sheets.iter().enumerate() {
            let mut s = Sheet::new(format!("Other{}", si + 1));
            for (r, txt) in texts.iter().enumerate() {
                s.set(CellRef::new(r as u32, 0), Value::Text(Arc::from(txt.as_str())));
            }
            sheets.push(s);
        }
        doc.body = Body::Workbook { sheets };
        let compiler = Compiler::new();
        let initial = compiler.write(&doc, Kind::Sheets).unwrap();
        let mut reopened = compiler.read(&initial, Some("multi.xlsx")).unwrap();
        // Add a chart on sheet 0 while leaving the other sheets untouched.
        if let Body::Workbook { sheets } = &mut reopened.body {
            sheets[0].charts.push(Chart {
                kind: ChartKind::Column,
                grouping: ChartGrouping::Standard,
                title: Some("Chart".into()),
                series: vec![ChartSeries {
                    name: Some("Val".into()),
                    categories: Some(format!("Data!$A$2:$A${}", chart_vals.len() + 1)),
                    values: format!("Data!$B$2:$B${}", chart_vals.len() + 1),
                    ..Default::default()
                }],
                anchor: ChartAnchor {
                    from: AnchorPoint { col: 3, col_off: 0, row: 1, row_off: 0 },
                    to: Some(AnchorPoint { col: 9, col_off: 0, row: 12, row_off: 0 }),
                    size: None,
                },
                ..Default::default()
            });
        }
        let with_chart = compiler.write(&reopened, Kind::Sheets).unwrap();
        let final_doc = compiler.read(&with_chart, Some("multi.xlsx")).unwrap();
        let Body::Workbook { sheets: final_sheets } = &final_doc.body else { unreachable!() };
        prop_assert_eq!(final_sheets.len(), 1 + extra_sheets.len());
        prop_assert_eq!(final_sheets[0].charts.len(), 1);
        for (si, texts) in extra_sheets.iter().enumerate() {
            for (r, txt) in texts.iter().enumerate() {
                prop_assert_eq!(final_sheets[si + 1].value(CellRef::new(r as u32, 0)), &Value::Text(Arc::from(txt.as_str())));
            }
        }
    }

    // ---- Commit 2ddbd4eb: convert.rs every-kind-to-every-other & sheet_to_table/table_to_sheet merge extents ----

    #[test]
    fn convert_every_kind_and_table_sheet_merge_roundtrip(
        rows in 2u32..=6,
        cols in 2u32..=6,
        cell_texts in prop::collection::vec("[a-zA-Z0-9]{0,6}", 0..16),
        merge_r0 in 0u32..4,
        merge_c0 in 0u32..4,
        merge_dr in 0u32..3,
        merge_dc in 0u32..3,
    ) {
        use office_core::convert::{sheet_to_table, table_to_sheet, to_kind};
        use office_core::units::Emu;

        let mut sheet = Sheet::new("Grid");
        for (idx, txt) in cell_texts.iter().enumerate() {
            let r = (idx as u32) % rows;
            let c = ((idx as u32) / rows) % cols;
            if !txt.is_empty() {
                sheet.set(CellRef::new(r, c), Value::Text(Arc::from(txt.as_str())));
            }
        }
        let r0 = merge_r0.min(rows - 1);
        let c0 = merge_c0.min(cols - 1);
        let r1 = (r0 + merge_dr).min(rows - 1);
        let c1 = (c0 + merge_dc).min(cols - 1);
        let expected_merge = if (r0, c0) != (r1, c1) {
            let rg = Range { start: CellRef::new(r0, c0), end: CellRef::new(r1, c1) };
            sheet.merges.push(rg);
            Some(rg)
        } else {
            None
        };

        let table = sheet_to_table(&sheet, Emu(5_000_000)).unwrap();
        let back_sheet = table_to_sheet(&table, "Grid");
        if let Some(rg) = expected_merge {
            prop_assert!(table.rows.len() > rg.end.row as usize);
            prop_assert!(table.rows[0].cells.len() > rg.end.col as usize);
            prop_assert_eq!(back_sheet.merges, vec![rg]);
        }

        // Convert across every pair of Kinds without panicking.
        let mut wb = Document::new(Kind::Sheets);
        wb.body = Body::Workbook { sheets: vec![sheet] };
        let kinds = [Kind::Word, Kind::Slides, Kind::Sheets, Kind::Csv];
        for &k1 in &kinds {
            let d1 = to_kind(&wb, k1).unwrap();
            for &k2 in &kinds {
                let d2 = to_kind(&d1, k2).unwrap();
                prop_assert!(office_core::convert::fits(&d2, k2));
            }
        }
    }

    // ---- Audit fixes: XLSX near-u32::MAX rows, malformed fast-scanner XML, CSV edge cases, DOCX spacing ----

    #[test]
    fn xlsx_near_u32_max_row_indices_never_panic_on_read_or_write(
        row_num in (u32::MAX - 5)..=u32::MAX,
    ) {
        let sheet_xml = format!(
            r#"<worksheet xmlns="{}"><sheetData><row r="{row_num}"><c r="A1"><v>1</v></c></row><row><c r="B1"><v>2</v></c></row></sheetData></worksheet>"#,
            ns::X
        );
        let bytes = build_xlsx_bytes(&sheet_xml, None);
        let doc = Compiler::new().read(&bytes, Some("huge.xlsx")).unwrap();
        let saved = Compiler::new().write(&doc, Kind::Sheets).unwrap();
        let _reopened = Compiler::new().read(&saved, Some("huge.xlsx")).unwrap();
    }

    #[test]
    fn csv_sep_literal_and_odd_utf16_handled_safely(
        body in "[a-zA-Z]{1,8}",
        big_endian in any::<bool>(),
        stray in any::<u8>(),
    ) {
        // A file whose first line is literally "sep=\r\n" followed by normal CSV rows must not treat '\r' as delimiter.
        let src = format!("sep=\r\n{body},1\r\n");
        let doc = csv::read(src.as_bytes(), "Data", false).unwrap();
        prop_assert_eq!(doc.sheet_value(CellRef::new(0, 0)), Some(&Value::Text("sep=".into())));
        prop_assert_eq!(doc.sheet_value(CellRef::new(1, 0)), Some(&Value::Text(Arc::from(body.as_str()))));
        prop_assert_eq!(doc.sheet_value(CellRef::new(1, 1)), Some(&Value::Number(1.0)));

        // Odd-length UTF-16 CSV must fail cleanly with Err.
        let mut utf16 = if big_endian { vec![0xFE, 0xFF] } else { vec![0xFF, 0xFE] };
        for unit in body.encode_utf16() {
            utf16.extend_from_slice(&if big_endian { unit.to_be_bytes() } else { unit.to_le_bytes() });
        }
        utf16.push(stray);
        prop_assert!(csv::read(&utf16, "Data", false).is_err());
    }

    #[test]
    fn docx_arbitrary_line_spacing_never_panics(line in any::<i64>(), hanging in any::<i64>()) {
        use office_core::formats::docx::read_para_props;
        let ppr = xml::parse_element(&format!(
            r#"<w:pPr xmlns:w="{}"><w:spacing w:line="{line}" w:lineRule="auto"/><w:ind w:hanging="{hanging}"/></w:pPr>"#,
            ns::W
        )).unwrap();
        let props = read_para_props(&ppr);
        let mut out = Element::new(ns::W, "pPr");
        office_core::formats::docx::patch_para_props(&props, &mut out);
    }
}

#[test]
fn office_core_audit_bug_regressions() {
    use office_core::convert::{sheet_to_table, table_to_sheet, to_kind};
    use office_core::formats::dml::read_src_rect;
    use office_core::formats::xlsx::read_color;
    use office_core::model::{Block, Cell, ParaProps, Paragraph, Row, Table};
    use office_core::units::Emu;

    // 1. xlsx/read.rs: fast scanner rejects `<rowr="1">` (missing delimiter after tag name) just like the slow path.
    let bad_row_tag = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><rowr="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#;
    assert!(Compiler::new().read(&build_xlsx_bytes(bad_row_tag, None), Some("bad.xlsx")).is_err());
    // And malformed attribute spacing/duplicates fall back cleanly so fast and slow paths agree.
    for tricky in [
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"spans="1:1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#,
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"s="0"><v>1</v></c></row></sheetData></worksheet>"#,
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row spans="1:1" spans="1:1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#,
    ] {
        let fast = Compiler::new().read(&build_xlsx_bytes(tricky, None), Some("f.xlsx")).is_ok();
        let slow =
            Compiler::new().read(&build_xlsx_bytes(&tricky.replace("<row", "<row customHeight=\"1\""), None), Some("s.xlsx")).is_ok();
        assert_eq!(fast, slow, "fast/slow mismatch on {tricky}");
    }

    // 2. convert.rs: tall paragraph leaving negative room before a multi-row header table with row_span > 1.
    let mut word = Document::new(Kind::Word);
    let tall = Paragraph { props: ParaProps { space_before: Some(Emu(10_000_000)), ..Default::default() }, ..Paragraph::text("Tall") };
    let mut t = Table::from_text(&(0..25).map(|i| vec![format!("r{i}"), "x".into()]).collect::<Vec<_>>(), Emu(10_000_000));
    t.rows[0].header = true;
    t.rows[0].cells[1].row_span = 2;
    t.rows[1].cells[1].covered = true;
    word.body = Body::Flow { blocks: vec![Block::Paragraph(tall), Block::Table(t)] };
    let slides = to_kind(&word, Kind::Slides).unwrap();
    let Body::Slides { slides, .. } = &slides.body else { panic!() };
    assert!(slides.len() >= 3, "table must split across slides even after a tall paragraph");
    for s in slides {
        for f in &s.frames {
            if let office_core::model::FrameContent::Table { table } = &f.content {
                for (r, row) in table.rows.iter().enumerate() {
                    for cell in &row.cells {
                        assert!(r + cell.row_span as usize <= table.rows.len(), "row_span exceeds slide table rows");
                    }
                }
            }
        }
    }

    // 3. convert.rs: zero-span cell in table_to_sheet & unnormalized merge in sheet_to_table.
    let mut bad_tbl = Table::from_text(&[vec!["a".into(), "b".into()]], Emu(2000));
    bad_tbl.rows[0].cells[0].col_span = 2;
    bad_tbl.rows[0].cells[0].row_span = 0;
    let s = table_to_sheet(&bad_tbl, "S");
    assert_eq!(s.merges, vec![Range::parse("A1:B1").unwrap()]);

    let mut unnorm = Sheet::new("U");
    unnorm.merges.push(Range { start: CellRef::new(2, 2), end: CellRef::new(0, 0) });
    let t_back = sheet_to_table(&unnorm, Emu(3000)).unwrap();
    assert_eq!(t_back.rows.len(), 3);
    assert_eq!(t_back.rows[0].cells[0].row_span, 3);

    // 4. sheet.rs: check_laid_out does not wrap u64 multiplication at (u32::MAX, u32::MAX).
    assert!(unnorm.check_laid_out(CellRef::new(u32::MAX, u32::MAX)).is_err());

    // 5. csv.rs: refuses huge sparse sheet instead of OOMing, but allows ragged 50x1 + 100k x 1 CSV.
    let mut sparse = Sheet::new("Sparse");
    sparse.set(CellRef::new(10_000_000, 0), Value::Number(1.0));
    let mut sparse_doc = Document::new(Kind::Csv);
    sparse_doc.body = Body::Workbook { sheets: vec![sparse] };
    assert!(csv::write(&sparse_doc).is_err());

    let mut ragged = Sheet::new("Ragged");
    for c in 0..50u32 {
        ragged.set(CellRef::new(0, c), Value::Number(c as f64));
    }
    for r in 1..=100_000u32 {
        ragged.set(CellRef::new(r, 0), Value::Number(1.0));
    }
    let mut ragged_doc = Document::new(Kind::Csv);
    ragged_doc.body = Body::Workbook { sheets: vec![ragged] };
    let ragged_bytes = csv::write(&ragged_doc).expect("ragged 50-col header + 100k 1-col rows must export cleanly");
    assert!(ragged_bytes.len() > 100_000);

    // 6. xlsx/props.rs & dml.rs: NaN tint and NaN srcRect are ignored.
    let clr_el = xml::parse_element(&format!(r#"<color xmlns="{}" theme="4" tint="NaN"/>"#, ns::X)).unwrap();
    let clr = read_color(&clr_el).unwrap();
    assert!(clr.transforms.is_empty(), "NaN tint should not add transforms");
    let pic_el = xml::parse_element(&format!(r#"<pic xmlns:a="{}"><a:srcRect l="NaN" t="inf" r="25000"/></pic>"#, ns::A)).unwrap();
    let rect = read_src_rect(&pic_el).unwrap();
    assert!(rect.iter().all(|v| v.is_finite()));
    assert_eq!(rect, [0.0, 0.0, 0.25, 0.0]);

    // 7. xlsx/chart.rs: idx=usize::MAX and NaN cache values do not panic or leak NaN.
    let chart_el = xml::parse_element(&format!(
        r#"<c:chartSpace xmlns:c="{}"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:ser><c:idx val="0"/><c:order val="0"/><c:val><c:numRef><c:f>Sheet1!$A$1:$A$2</c:f><c:numCache><c:ptCount val="2"/><c:pt idx="0"><c:v>NaN</c:v></c:pt><c:pt idx="18446744073709551615"><c:v>5</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#,
        ns::C
    )).unwrap();
    let ch = office_core::formats::xlsx::chart::read_chart(&chart_el).unwrap();
    assert_eq!(ch.series[0].cache.values[0], None);

    // 8. docx/write.rs: overlapping gridBefore + gridAfter doesn't duplicate empty cells.
    let mut row_doc = Document::new(Kind::Word);
    let t2 = Table {
        columns: vec![Emu::from_twips(1000); 2],
        rows: vec![Row { cells: vec![Cell::default(), Cell::default()], ..Default::default() }],
        ..Default::default()
    };
    row_doc.body = Body::Flow { blocks: vec![Block::Table(t2)] };
    let docx_bytes = Compiler::new().write(&row_doc, Kind::Word).unwrap();
    let mut pkg = Package::read(&docx_bytes).unwrap();
    let mut doc_xml = pkg.xml("word/document.xml").unwrap();
    let tr = find_descendant_mut(&mut doc_xml.root, ns::W, "tr").unwrap();
    tr.children.insert(
        0,
        Node::Element(
            Element::new(ns::W, "trPr")
                .with_child(Element::new(ns::W, "gridBefore").with_attr(ns::W, "val", "2"))
                .with_child(Element::new(ns::W, "gridAfter").with_attr(ns::W, "val", "2")),
        ),
    );
    tr.remove_children(ns::W, "tc");
    pkg.put_xml("word/document.xml", &doc_xml, types::DOCX_MAIN);
    let mut opened = Compiler::new().read(&pkg.to_bytes().unwrap(), Some("grid.docx")).unwrap();
    if let Body::Flow { blocks } = &mut opened.body {
        if let Block::Table(t) = &mut blocks[0] {
            t.rows[0].cells.truncate(2);
        }
    }
    let resaved = Compiler::new().write(&opened, Kind::Word).unwrap();
    let reopened = Compiler::new().read(&resaved, Some("grid.docx")).unwrap();
    let Body::Flow { blocks } = &reopened.body else { panic!() };
    let Block::Table(t) = &blocks[0] else { panic!() };
    assert_eq!(t.rows[0].cells.len(), 2, "overlapping gridBefore/gridAfter duplicated cells");
}
