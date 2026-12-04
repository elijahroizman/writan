use office_core::model::{Block, Body, Cell, Document, Kind, Paragraph, Table};
use office_core::units::Emu;
use office_core::Compiler;
use office_wasm::{byte_offset, document_to_markdown, markdown_to_word, ocr_document_to_docx, pdf_document_to_docx, utf16_offset};
use office_word::Words;
use proptest::prelude::*;
use serde_json::{json, Value};

fn arb_bidi_unicode() -> impl Strategy<Value = String> {
    let pieces = prop_oneof![
        "[a-zA-Z0-9 .,!?-]{1,12}",
        Just("\u{200F}".to_string()),
        Just("\u{200E}".to_string()),
        Just("\u{061C}".to_string()),
        Just("\u{202B}".to_string()),
        Just("\u{2066}".to_string()),
        Just("• ".to_string()),
        Just("\u{F0B7} ".to_string()),
        Just("- ".to_string()),
        Just("1. ".to_string()),
        Just("(a) ".to_string()),
        Just("א. ".to_string()),
        Just("ב. ".to_string()),
        Just("שלום עולם".to_string()),
        Just("مرحبا بالعالم".to_string()),
        Just("日本語テキスト".to_string()),
        Just("hello\x00world\x0b\x0c\x1f".to_string()),
        Just("a\u{FFFE}b\u{FFFF}c".to_string()),
    ];
    prop::collection::vec(pieces, 1..=6).prop_map(|v| v.concat())
}

fn arb_font_name() -> impl Strategy<Value = Option<String>> {
    prop_oneof![
        Just(None),
        Just(Some("".to_string())),
        Just(Some("Arial".to_string())),
        Just(Some("Arial\x00\x01\x0bBold".to_string())),
        Just(Some("\x00\x08\x1f".to_string())),
        "[a-zA-Z0-9 \x00-\x1f]{0,16}".prop_map(Some),
    ]
}

fn arb_link() -> impl Strategy<Value = Option<String>> {
    prop_oneof![
        Just(None),
        Just(Some("https://example.com/a\x00b\x0bc".to_string())),
        Just(Some("http://example.org/?q=\x1ftest".to_string())),
        Just(Some("mailto:user\x00@example.com".to_string())),
        Just(Some("javascript:alert(1)".to_string())),
        Just(Some("not-a-link".to_string())),
    ]
}

fn arb_page_dim() -> impl Strategy<Value = f64> {
    prop_oneof![
        Just(-500.0),
        Just(-1.0),
        Just(0.0),
        Just(0.5),
        Just(50.0),
        Just(612.0),
        Just(10_000.0),
        Just(1e12),
        Just(1e300),
        -1000.0f64..2000.0,
    ]
}

fn arb_coord() -> impl Strategy<Value = f64> {
    prop_oneof![Just(-1e6), Just(-50.0), Just(0.0), Just(72.0), Just(300.0), Just(1e6), -200.0f64..1000.0,]
}

fn arb_fragment() -> impl Strategy<Value = Value> {
    (
        arb_coord(),
        arb_coord(),
        prop_oneof![Just(-10.0), Just(0.0), 1.0f64..500.0],
        prop_oneof![Just(-5.0), Just(0.0), 1.0f64..60.0],
        prop_oneof![Just(-1.0), Just(0.0), 1.0f64..72.0],
        any::<bool>(),
        any::<bool>(),
        prop::collection::vec((arb_bidi_unicode(), arb_font_name(), arb_link(), any::<bool>(), any::<bool>()), 1..=3),
    )
        .prop_map(|(x, y, w, h, size, rtl, ocr, spans)| {
            let baseline = y + h * 0.8;
            let spans: Vec<Value> = spans
                .into_iter()
                .map(|(text, font, link, bold, italic)| {
                    json!({
                        "text": text,
                        "size": size,
                        "font": font,
                        "link": link,
                        "bold": bold,
                        "italic": italic,
                    })
                })
                .collect();
            json!({
                "x": x,
                "y": y,
                "w": w,
                "h": h,
                "baseline": baseline,
                "size": size,
                "rtl": rtl,
                "ocr": ocr,
                "spans": spans,
            })
        })
}

fn arb_pipe_cell() -> impl Strategy<Value = String> {
    // Characters that are plain text in Markdown tables (avoiding inline syntax like *, _, `, [, ], ~, $, <, >)
    // while heavily exercising pipes `|` and backslashes `\`.
    let token = prop_oneof![
        "[a-zA-Z0-9]{1,6}",
        Just("|".to_string()),
        Just("||".to_string()),
        Just("a|b".to_string()),
        Just("\\|".to_string()),
        Just("x\\y".to_string()),
        Just(" ".to_string()),
    ];
    prop::collection::vec(token, 1..=5).prop_map(|parts| {
        let joined = parts.concat();
        let trimmed = joined.trim().to_string();
        if trimmed.is_empty() {
            "v".to_string()
        } else {
            trimmed
        }
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn pdf_document_to_docx_never_panics_and_produces_parseable_docx(
        title in prop::option::of(arb_bidi_unicode()),
        pages in prop::collection::vec(
            (arb_page_dim(), arb_page_dim(), prop::collection::vec(arb_fragment(), 0..=6)),
            0..=3,
        ),
    ) {
        let pages_json: Vec<Value> = pages
            .into_iter()
            .map(|(width, height, fragments)| json!({ "width": width, "height": height, "fragments": fragments }))
            .collect();
        let input = json!({ "title": title, "pages": pages_json });
        let bytes = pdf_document_to_docx(&input.to_string(), &[]).expect("valid JSON should produce a DOCX");
        let parsed = Compiler::new()
            .with_layer(Words)
            .read(&bytes, Some("out.docx"))
            .expect("generated DOCX must be valid ZIP and well-formed XML");
        prop_assert_eq!(parsed.kind, Kind::Word);
    }

    #[test]
    fn pdf_docx_bidi_rtl_list_items_never_panic_or_duplicate_markers(
        mark in prop_oneof![Just("\u{200F}"), Just("\u{200E}"), Just("\u{200F}\u{200E}")],
        bullet in prop_oneof![Just("• "), Just("ב. "), Just("א. "), Just("1. ")],
        body in prop_oneof![
            Just("hello".to_string()),
            Just("שתיים".to_string()),
            Just("פריט ראשון".to_string()),
            "[a-zA-Z0-9]{2,12}",
        ],
    ) {
        let line = format!("{mark}{bullet}{body}");
        let input = json!({
            "pages": [{
                "width": 612.0,
                "height": 792.0,
                "fragments": [{
                    "x": 72.0, "y": 100.0, "w": 200.0, "h": 12.0,
                    "baseline": 110.0, "size": 11.0, "rtl": true,
                    "spans": [{ "text": line, "size": 11.0, "font": "Arial" }]
                }]
            }]
        });
        let bytes = pdf_document_to_docx(&input.to_string(), &[]).unwrap();
        let doc = Compiler::new().with_layer(Words).read(&bytes, Some("out.docx")).unwrap();
        let texts: Vec<String> = office_word::paragraphs(&doc).into_iter().map(Paragraph::plain_text).collect();
        prop_assert_eq!(texts, vec![format!("{mark}{body}")]);
    }

    #[test]
    fn markdown_table_pipe_escaping_round_trips(
        cols in 1usize..=5,
        raw_rows in prop::collection::vec(prop::collection::vec(arb_pipe_cell(), 5..=5), 2..=5),
    ) {
        let rows: Vec<Vec<String>> = raw_rows.into_iter().map(|r| r.into_iter().take(cols).collect()).collect();
        let mut doc = Document::new(Kind::Word);
        let table = Table::from_text(&rows, Emu(5_731_510));
        doc.body = Body::Flow { blocks: vec![Block::Table(table)] };

        let md = document_to_markdown(&doc).expect("markdown export should succeed");
        let parsed = markdown_to_word(&md);
        let Body::Flow { blocks } = &parsed.body else {
            prop_assert!(false, "expected Flow body");
            unreachable!();
        };
        let parsed_table = blocks.iter().find_map(|b| match b {
            Block::Table(t) => Some(t),
            _ => None,
        });
        prop_assert!(parsed_table.is_some(), "expected table in markdown:\n{}", md);
        let got: Vec<Vec<String>> = parsed_table
            .unwrap()
            .rows
            .iter()
            .map(|r| r.cells.iter().map(Cell::plain_text).collect())
            .collect();
        prop_assert_eq!(got, rows, "markdown was:\n{}", md);
    }

    #[test]
    fn utf16_offset_never_panics_and_inverts_byte_offset_on_boundaries(
        text in "\\PC{0,64}",
        offsets in prop::collection::vec(any::<u32>(), 1..=16),
    ) {
        let total_utf16 = text.encode_utf16().count() as u32;
        for offset in offsets {
            let u16_pos = utf16_offset(&text, offset);
            prop_assert!(u16_pos <= total_utf16);
        }
        // Monotonicity across every byte position 0..=text.len().
        let mut prev = 0u32;
        for b in 0..=text.len() {
            let cur = utf16_offset(&text, b as u32);
            prop_assert!(cur >= prev);
            prev = cur;
        }
        prop_assert_eq!(prev, total_utf16);

        // Exact round-trip on every valid char boundary.
        for (i, _) in text.char_indices() {
            let u = utf16_offset(&text, i as u32);
            prop_assert_eq!(byte_offset(&text, u), i as u32);
        }
        prop_assert_eq!(byte_offset(&text, total_utf16), text.len() as u32);
    }

    #[test]
    fn ocr_document_to_docx_never_panics_and_produces_parseable_docx(
        title in prop::option::of(arb_bidi_unicode()),
        page_w in arb_page_dim(),
        page_h in arb_page_dim(),
        rotation in prop_oneof![Just(0u16), Just(90u16), Just(180u16), Just(270u16), Just(45u16)],
        lines in prop::collection::vec((arb_bidi_unicode(), arb_coord(), arb_coord(), 1.0f64..300.0, 1.0f64..60.0, any::<bool>()), 0..=6),
    ) {
        let ocr_lines: Vec<Value> = lines
            .iter()
            .map(|(text, x, y, w, h, rtl)| {
                json!({
                    "text": text,
                    "bbox": { "x": x, "y": y, "w": w, "h": h },
                    "confidence": 90.0,
                    "rtl": rtl,
                    "words": [{
                        "text": text,
                        "bbox": { "x": x, "y": y, "w": w, "h": h },
                        "confidence": 90.0,
                        "rtl": rtl
                    }]
                })
            })
            .collect();
        let page_text = lines.iter().map(|(t, ..)| t.as_str()).collect::<Vec<_>>().join("\n");
        let input = json!({
            "title": title,
            "page": { "width": page_w, "height": page_h },
            "pages": [{
                "pageIndex": 0,
                "widthPx": 1000.0,
                "heightPx": 1400.0,
                "widthPt": 612.0,
                "heightPt": 792.0,
                "text": page_text,
                "meanConfidence": 90.0,
                "detectedRotation": rotation,
                "elapsedMs": 12.0,
                "blocks": [{
                    "bbox": { "x": 10.0, "y": 10.0, "w": 900.0, "h": 1200.0 },
                    "confidence": 90.0,
                    "paragraphs": [{
                        "text": page_text,
                        "bbox": { "x": 10.0, "y": 10.0, "w": 900.0, "h": 1200.0 },
                        "confidence": 90.0,
                        "rtl": false,
                        "lines": ocr_lines
                    }]
                }]
            }]
        });
        let bytes = ocr_document_to_docx(&input.to_string()).expect("valid OCR JSON should produce a DOCX");
        let parsed = Compiler::new().with_layer(Words).read(&bytes, Some("ocr.docx")).expect("generated OCR DOCX must parse");
        prop_assert_eq!(parsed.kind, Kind::Word);
    }
}
