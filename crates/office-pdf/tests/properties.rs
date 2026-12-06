use std::collections::HashMap;
use std::sync::OnceLock;

use lopdf::{Document, Object};
use office_pdf::{
    images_to_pdf, inject_ocr_text_layer, render_document_to_pdf, shape_fast_vs_slow, unpack_blob_slices, unpack_blobs, ImagePdfPageInput,
    OcrPageLayer, OcrWordBox, PdfDocumentInput,
};
use proptest::prelude::*;
use serde_json::{json, Value};

fn fonts() -> &'static HashMap<String, Vec<u8>> {
    static FONTS: OnceLock<HashMap<String, Vec<u8>>> = OnceLock::new();
    FONTS.get_or_init(|| {
        macro_rules! font {
            ($file:literal) => {
                include_bytes!(concat!("../../../src/engine/fonts/", $file)).to_vec()
            };
        }
        HashMap::from([
            ("carlito:regular".into(), font!("Carlito-Regular.woff2")),
            ("carlito:bold-italic".into(), font!("Carlito-BoldItalic.woff2")),
            ("liberation-sans:regular".into(), font!("LiberationSans-Regular.woff2")),
            ("noto-arabic:regular".into(), font!("pdf/NotoSansArabic-Regular.woff2")),
            ("noto-math:regular".into(), font!("pdf/NotoSansMath-Regular.woff2")),
            ("noto-sans:regular".into(), font!("pdf/NotoSans-Regular.woff2")),
        ])
    })
}

fn minimal_png() -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().unwrap().write_image_data(&[40, 80, 120, 255, 1, 2, 3, 80]).unwrap();
    bytes
}

const JPEG: &[u8] = include_bytes!("fixtures/pixels.jpg");

fn has_non_finite_token(bytes: &[u8]) -> bool {
    let s = String::from_utf8_lossy(bytes);
    s.split(|c: char| !c.is_ascii_alphanumeric() && c != '+' && c != '-' && c != '.').any(|tok| {
        matches!(
            tok,
            "NaN" | "nan" | "-NaN" | "-nan" | "+NaN" | "+nan" | "inf" | "Inf" | "INF" | "-inf" | "-Inf" | "-INF" | "+inf" | "+Inf" | "+INF"
        )
    })
}

fn assert_valid_pdf_without_non_finite_or_empty_functions(bytes: &[u8]) {
    let doc = Document::load_mem(bytes).expect("generated PDF must load with lopdf");
    for (&page_num, &page_id) in &doc.get_pages() {
        let content = doc.get_page_content(page_id).unwrap_or_default();
        assert!(
            !has_non_finite_token(&content),
            "page {page_num} content stream contained non-finite token:\n{}",
            String::from_utf8_lossy(&content)
        );
    }
    for (&obj_id, obj) in &doc.objects {
        let dict = match obj {
            Object::Dictionary(d) => Some(d),
            Object::Stream(s) => Some(&s.dict),
            _ => None,
        };
        if let Some(d) = dict {
            // Check Type 3 stitching functions never have empty /Functions [].
            if d.get(b"FunctionType").and_then(Object::as_i64).ok() == Some(3) {
                let funcs = d.get(b"Functions").and_then(Object::as_array).expect("Type 3 function must have /Functions array");
                assert!(!funcs.is_empty(), "object {obj_id:?} emitted Type 3 stitching function with empty /Functions []");
                let bounds = d.get(b"Bounds").and_then(Object::as_array).expect("Type 3 function must have /Bounds array");
                assert_eq!(bounds.len() + 1, funcs.len(), "Type 3 /Bounds len must equal /Functions len - 1");
            }
            for (_, v) in d.iter() {
                assert_object_finite(v);
            }
        } else {
            assert_object_finite(obj);
        }
    }
}

fn assert_object_finite(obj: &Object) {
    match obj {
        Object::Real(f) => assert!(f.is_finite(), "non-finite real in PDF object: {f}"),
        Object::Array(arr) => arr.iter().for_each(assert_object_finite),
        Object::Dictionary(d) => {
            for (_, v) in d.iter() {
                assert_object_finite(v);
            }
        }
        _ => {}
    }
}

fn base_pdf_with_rotation(width_pt: f64, height_pt: f64, rotate: i64) -> Vec<u8> {
    let input: PdfDocumentInput = serde_json::from_value(json!({
        "pages": [{
            "widthPt": width_pt,
            "heightPt": height_pt,
            "scaleX": 1.0,
            "scaleY": 1.0,
            "offsetXPt": 0.0,
            "offsetYPt": 0.0,
            "items": [{ "t": "rect", "x": 0.0, "y": 0.0, "w": 10.0, "h": 10.0, "fill": "#ffffff" }]
        }],
        "styles": [],
        "metadata": {}
    }))
    .unwrap();
    let bytes = render_document_to_pdf(&input, &HashMap::new(), &HashMap::new()).unwrap();
    let mut doc = Document::load_mem(&bytes).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    doc.get_dictionary_mut(page_id).unwrap().set("Rotate", Object::Integer(rotate));
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn arb_extreme_f64() -> impl Strategy<Value = f64> {
    prop_oneof![
        Just(0.0),
        Just(-0.0),
        Just(1e-30),
        Just(-1e-30),
        Just(1.0),
        Just(12.0),
        Just(100.0),
        Just(1e6),
        Just(1e12),
        Just(-1e12),
        Just(1e38),
        Just(1e308),
        Just(-1e308),
        -500.0f64..500.0,
    ]
}

fn arb_gradient_css() -> impl Strategy<Value = String> {
    let dir = prop_oneof![
        Just(""),
        Just("to right, "),
        Just("to bottom left, "),
        Just("45deg, "),
        Just("0.25turn, "),
        Just("1e308deg, "),
        Just("-1e308deg, "),
    ];
    let stop_pos = prop_oneof![
        Just("".to_string()),
        Just(" 0%".to_string()),
        Just(" 50%".to_string()),
        Just(" 100%".to_string()),
        Just(" -1e308%".to_string()),
        Just(" 1e308%".to_string()),
        Just(" 1e-30%".to_string()),
        Just(" 1e39%".to_string()),
        Just(" 1e12px".to_string()),
        Just(" 0".to_string()),
        (-200i32..=200).prop_map(|p| format!(" {p}%")),
    ];
    let color = prop_oneof![Just("red"), Just("blue"), Just("rgba(10, 20, 30, 0.5)"), Just("transparent"), Just("#00ff00"),];
    (dir, color.clone(), stop_pos.clone(), color.clone(), stop_pos.clone(), prop::option::of((color, stop_pos))).prop_map(
        |(d, c1, p1, c2, p2, third)| match third {
            Some((c3, p3)) => format!("linear-gradient({d}{c1}{p1}, {c2}{p2}, {c3}{p3})"),
            None => format!("linear-gradient({d}{c1}{p1}, {c2}{p2})"),
        },
    )
}

#[test]
fn empty_pdf_and_zero_pages_are_rejected() {
    let empty_doc: PdfDocumentInput = serde_json::from_value(json!({ "pages": [], "styles": [], "metadata": {} })).unwrap();
    assert!(render_document_to_pdf(&empty_doc, &HashMap::new(), &HashMap::new()).is_err());
    assert!(images_to_pdf(&[], &HashMap::new(), &HashMap::new()).is_err());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn fonts_shape_ascii_ltr_fast_path_equals_slow_path(
        text in "[ -~]{0,80}",
        rtl in prop_oneof![Just(None), Just(Some(false))],
        spacing in -2.0f64..10.0,
        css_font in prop_oneof![
            Just("14px Carlito"),
            Just("bold italic 16px \"Calibri\", sans-serif"),
            Just("12px Liberation Sans"),
            Just("18pt Arial"),
        ],
    ) {
        let (fast, slow) = shape_fast_vs_slow(fonts(), css_font, &text, rtl, false, spacing).unwrap();
        prop_assert_eq!(fast, slow, "fast vs slow diverged for text={:?}", text);
    }

    #[test]
    fn ocr_rotation_mod_360_group_law_and_finiteness(
        k in -12i64..=12,
        extra_turns in -4i64..=4,
        w in 80.0f64..1000.0,
        h in 80.0f64..1000.0,
        wx in 0.0f64..80.0,
        wy in 0.0f64..80.0,
        ww in 1.0f64..60.0,
        wh in 1.0f64..30.0,
    ) {
        let blobs = fonts();
        let rot1 = k * 90;
        let rot2 = rot1 + extra_turns * 360;
        let pdf1 = base_pdf_with_rotation(w, h, rot1);
        let pdf2 = base_pdf_with_rotation(w, h, rot2);
        let layer = OcrPageLayer {
            page_index: 0,
            page_width_pt: w,
            page_height_pt: h,
            words: vec![OcrWordBox {
                text: "Hello".into(),
                x_pt: wx,
                y_pt: wy,
                w_pt: ww,
                h_pt: wh,
                baseline_y_pt: Some(wy + wh * 0.8),
                baseline_x0_pt: None,
                baseline_y0_pt: None,
                baseline_x1_pt: None,
                baseline_y1_pt: None,
                oriented_h_pt: None,
                rtl: false,
            }],
        };
        let out1 = inject_ocr_text_layer(&pdf1, std::slice::from_ref(&layer), blobs, false).unwrap();
        let out2 = inject_ocr_text_layer(&pdf2, std::slice::from_ref(&layer), blobs, false).unwrap();
        assert_valid_pdf_without_non_finite_or_empty_functions(&out1);
        assert_valid_pdf_without_non_finite_or_empty_functions(&out2);

        // Verify the rotation group law: CTM operations match identically for rot and rot + 360*m.
        let extract_cms = |pdf_bytes: &[u8]| -> Vec<Vec<f32>> {
            let doc = Document::load_mem(pdf_bytes).unwrap();
            let pid = *doc.get_pages().values().next().unwrap();
            doc.get_and_decode_page_content(pid)
                .unwrap()
                .operations
                .into_iter()
                .filter(|op| op.operator == "cm")
                .map(|op| op.operands.into_iter().filter_map(|o| o.as_float().ok().or_else(|| o.as_i64().ok().map(|i| i as f32))).collect())
                .collect()
        };
        prop_assert_eq!(extract_cms(&out1), extract_cms(&out2));
    }

    #[test]
    fn ocr_invalid_rotation_is_rejected_without_panic(
        offset in 1i64..=89,
        quad in -4i64..=4,
    ) {
        let blobs = fonts();
        let pdf = base_pdf_with_rotation(300.0, 400.0, quad * 90 + offset);
        let layer = OcrPageLayer {
            page_index: 0,
            page_width_pt: 300.0,
            page_height_pt: 400.0,
            words: vec![OcrWordBox {
                text: "Word".into(),
                x_pt: 10.0,
                y_pt: 20.0,
                w_pt: 40.0,
                h_pt: 12.0,
                baseline_y_pt: None,
                baseline_x0_pt: None,
                baseline_y0_pt: None,
                baseline_x1_pt: None,
                baseline_y1_pt: None,
                oriented_h_pt: None,
                rtl: false,
            }],
        };
        prop_assert!(inject_ocr_text_layer(&pdf, &[layer], blobs, false).is_err());
    }

    #[test]
    fn extreme_pdf_document_and_gradients_never_panic_or_emit_non_finite(
        x in arb_extreme_f64(),
        y in arb_extreme_f64(),
        w in arb_extreme_f64(),
        h in arb_extreme_f64(),
        lw in arb_extreme_f64(),
        rot in arb_extreme_f64(),
        grad in arb_gradient_css(),
        dash in prop_oneof![Just("solid"), Just("dashed"), Just("dotted"), Just("double"), Just("none")],
    ) {
        let blobs = fonts();
        let items: Value = json!([
            { "t": "rect", "x": x, "y": y, "w": w, "h": h, "fill": grad },
            { "t": "line", "x1": x, "y1": y, "x2": w, "y2": h, "color": "#112233", "w": lw, "dash": dash },
            {
                "t": "group", "x": x, "y": y, "w": w, "h": h, "rot": rot, "fh": true, "fv": false, "clip": true,
                "items": [{ "t": "text", "x": 10.0, "y": 20.0, "w": 50.0, "s": 0, "text": "Test" }]
            }
        ]);
        let input: PdfDocumentInput = serde_json::from_value(json!({
            "pages": [{
                "widthPt": 612.0,
                "heightPt": 792.0,
                "scaleX": 1.0,
                "scaleY": 1.0,
                "offsetXPt": 0.0,
                "offsetYPt": 0.0,
                "items": items
            }],
            "styles": [{ "font": "12px Liberation Sans", "color": "#000000" }],
            "metadata": {}
        }))
        .unwrap();
        if let Ok(bytes) = render_document_to_pdf(&input, &HashMap::new(), blobs) {
            assert_valid_pdf_without_non_finite_or_empty_functions(&bytes);
        }
    }

    #[test]
    fn extreme_ocr_word_boxes_never_emit_inf_tz_or_non_finite(
        x_pt in arb_extreme_f64(),
        y_pt in arb_extreme_f64(),
        w_pt in arb_extreme_f64(),
        h_pt in arb_extreme_f64(),
        oriented_h_pt in prop::option::of(arb_extreme_f64()),
        use_oriented in any::<bool>(),
        bx1 in arb_extreme_f64(),
        by1 in arb_extreme_f64(),
    ) {
        let blobs = fonts();
        let pdf = base_pdf_with_rotation(612.0, 792.0, 0);
        let word = OcrWordBox {
            text: "OCR".into(),
            x_pt,
            y_pt,
            w_pt,
            h_pt,
            baseline_y_pt: None,
            baseline_x0_pt: use_oriented.then_some(x_pt),
            baseline_y0_pt: use_oriented.then_some(y_pt),
            baseline_x1_pt: use_oriented.then_some(bx1),
            baseline_y1_pt: use_oriented.then_some(by1),
            oriented_h_pt,
            rtl: false,
        };
        let layer = OcrPageLayer {
            page_index: 0,
            page_width_pt: 612.0,
            page_height_pt: 792.0,
            words: vec![word],
        };
        if let Ok(bytes) = inject_ocr_text_layer(&pdf, &[layer], blobs, false) {
            assert_valid_pdf_without_non_finite_or_empty_functions(&bytes);
        }
    }

    #[test]
    fn image_pdf_accepts_case_insensitive_mime_and_rejects_mismatched_or_corrupt(
        is_png in any::<bool>(),
        upper_mask in 0u16..1024,
        with_param in any::<bool>(),
        corrupt in prop::collection::vec(any::<u8>(), 0..=64),
    ) {
        let base = if is_png { "image/png" } else { "image/jpeg" };
        let cased: String = base
            .chars()
            .enumerate()
            .map(|(i, c)| if ((upper_mask >> (i % 10)) & 1) == 1 { c.to_ascii_uppercase() } else { c })
            .collect();
        let mime = if with_param { format!(" {cased} ; charset=binary ") } else { cased };
        let good_bytes = if is_png { minimal_png() } else { JPEG.to_vec() };
        let media = HashMap::from([("img".to_string(), good_bytes)]);
        let page = ImagePdfPageInput {
            media_key: "img".into(),
            mime: mime.clone(),
            width_pt: 200.0,
            height_pt: 150.0,
            ocr_layer: None,
        };
        let pdf = images_to_pdf(&[page], &media, &HashMap::new()).expect("case-insensitive valid MIME must succeed");
        assert_valid_pdf_without_non_finite_or_empty_functions(&pdf);

        // Mismatched MIME must fail cleanly.
        let wrong_mime = if is_png { "IMAGE/JPEG" } else { "IMAGE/PNG" };
        let bad_mime_page = ImagePdfPageInput {
            media_key: "img".into(),
            mime: wrong_mime.into(),
            width_pt: 200.0,
            height_pt: 150.0,
            ocr_layer: None,
        };
        prop_assert!(images_to_pdf(&[bad_mime_page], &media, &HashMap::new()).is_err());

        // Corrupt bytes (even if prefixed with valid magic) must never panic.
        let mut damaged = if is_png { b"\x89PNG\r\n\x1a\n".to_vec() } else { vec![0xff, 0xd8] };
        damaged.extend_from_slice(&corrupt);
        let bad_media = HashMap::from([("bad".to_string(), damaged)]);
        let bad_page = ImagePdfPageInput {
            media_key: "bad".into(),
            mime,
            width_pt: 200.0,
            height_pt: 150.0,
            ocr_layer: None,
        };
        let _ = images_to_pdf(&[bad_page], &bad_media, &HashMap::new());
    }

    #[test]
    fn unpack_blobs_roundtrips_and_never_panics_on_arbitrary_bytes(
        entries in prop::collection::btree_map("[a-zA-Z0-9_:/.-]{0,16}", prop::collection::vec(any::<u8>(), 0..32), 0..10),
        trailing in prop::collection::vec(any::<u8>(), 1..8),
        fuzz in prop::collection::vec(any::<u8>(), 0..128),
    ) {
        let mut packed = Vec::new();
        packed.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for (k, v) in &entries {
            packed.extend_from_slice(&(k.len() as u32).to_le_bytes());
            packed.extend_from_slice(k.as_bytes());
            packed.extend_from_slice(&(v.len() as u32).to_le_bytes());
            packed.extend_from_slice(v);
        }
        let unpacked = unpack_blobs(&packed).unwrap();
        prop_assert_eq!(unpacked.len(), entries.len());
        for (k, v) in &entries {
            prop_assert_eq!(unpacked.get(k), Some(v));
        }
        let slices = unpack_blob_slices(&packed).unwrap();
        prop_assert_eq!(slices.len(), entries.len());

        // Trailing garbage must be rejected.
        let mut with_trailing = packed.clone();
        with_trailing.extend_from_slice(&trailing);
        prop_assert!(unpack_blob_slices(&with_trailing).is_err());

        // Duplicate key must be rejected.
        if let Some((k, v)) = entries.iter().next() {
            let mut dup = Vec::new();
            dup.extend_from_slice(&2u32.to_le_bytes());
            for _ in 0..2 {
                dup.extend_from_slice(&(k.len() as u32).to_le_bytes());
                dup.extend_from_slice(k.as_bytes());
                dup.extend_from_slice(&(v.len() as u32).to_le_bytes());
                dup.extend_from_slice(v);
            }
            prop_assert!(unpack_blob_slices(&dup).is_err());
        }

        // Arbitrary byte stream must never panic.
        let _ = unpack_blob_slices(&fuzz);
    }

    #[test]
    fn embedded_svg_and_cropped_image_never_fail_document_or_emit_non_finite(
        svg_variant in 0u8..6,
        bad_path in "[a-zA-Z0-9 .,-]{0,40}",
        stroke_w in -10.0f64..20.0,
        valid_crop in prop::option::of([0.0f64..0.45, 0.0f64..0.45, 0.0f64..0.45, 0.0f64..0.45]),
        extreme_crop in [arb_extreme_f64(), arb_extreme_f64(), arb_extreme_f64(), arb_extreme_f64()],
    ) {
        let svg = match svg_variant {
            0 => format!(r#"<svg viewBox="0 0 100 100"><path d="{bad_path}" stroke="red" stroke-width="{stroke_w}" fill="blue"/></svg>"#),
            1 => r##"<svg viewBox="0 0 10 10"><g id="a"><use href="#a"/></g></svg>"##.to_string(),
            2 => format!(r#"<svg><rect x="0" y="0" width="1e12" height="1e12" rx="10" fill="green" stroke-width="{stroke_w}"/></svg>"#),
            3 => r#"<svg viewBox="0 0 1e-320 1e-320"><circle cx="1" cy="1" r="1"/></svg>"#.to_string(),
            4 => r#"<svg viewBox="0 0 100 100"><path d="M 0 0 L 10 10 Z"/><path d="M 0 0 L 1e309 10"/></svg>"#.to_string(),
            _ => format!("<svg>{bad_path}"),
        };
        let media = HashMap::from([("s".to_string(), svg.into_bytes()), ("p".to_string(), minimal_png())]);
        let mut img_item = json!({ "t": "image", "x": 10.0, "y": 10.0, "w": 100.0, "h": 80.0, "media": "s" });
        let mut png_item = json!({ "t": "image", "x": 120.0, "y": 10.0, "w": 40.0, "h": 40.0, "media": "p" });
        if let Some(c) = valid_crop {
            img_item["crop"] = json!(c);
            png_item["crop"] = json!(c);
        }
        let input: PdfDocumentInput = serde_json::from_value(json!({
            "pages": [{
                "widthPt": 612.0,
                "heightPt": 792.0,
                "scaleX": 1.0,
                "scaleY": 1.0,
                "offsetXPt": 0.0,
                "offsetYPt": 0.0,
                "items": [img_item, png_item]
            }],
            "styles": [],
            "metadata": {}
        }))
        .unwrap();
        let bytes = render_document_to_pdf(&input, &media, &HashMap::new())
            .expect("unreadable SVG with valid crop must be skipped, never abort document export");
        assert_valid_pdf_without_non_finite_or_empty_functions(&bytes);

        // Extreme crop must either succeed with finite PDF output or return a clean Err.
        let extreme_input: PdfDocumentInput = serde_json::from_value(json!({
            "pages": [{
                "widthPt": 612.0,
                "heightPt": 792.0,
                "scaleX": 1.0,
                "scaleY": 1.0,
                "offsetXPt": 0.0,
                "offsetYPt": 0.0,
                "items": [{ "t": "image", "x": 10.0, "y": 10.0, "w": 40.0, "h": 40.0, "media": "p", "crop": extreme_crop }]
            }],
            "styles": [],
            "metadata": {}
        }))
        .unwrap();
        if let Ok(bytes) = render_document_to_pdf(&extreme_input, &media, &HashMap::new()) {
            assert_valid_pdf_without_non_finite_or_empty_functions(&bytes);
        }
    }
}

#[test]
fn invisible_malformed_svg_path_does_not_blank_valid_sibling_artwork() {
    let svg = r##"<svg viewBox="0 0 100 100"><rect x="5" y="5" width="40" height="40" fill="#ff0000"/><path d="bad" fill="none" stroke="none"/></svg>"##;
    let media = HashMap::from([("s".to_string(), svg.as_bytes().to_vec())]);
    let input: PdfDocumentInput = serde_json::from_value(json!({
        "pages": [{
            "widthPt": 200.0,
            "heightPt": 200.0,
            "scaleX": 1.0,
            "scaleY": 1.0,
            "offsetXPt": 0.0,
            "offsetYPt": 0.0,
            "items": [{ "t": "image", "x": 10.0, "y": 10.0, "w": 100.0, "h": 100.0, "media": "s" }]
        }],
        "styles": [],
        "metadata": {}
    }))
    .unwrap();
    let bytes = render_document_to_pdf(&input, &media, &HashMap::new()).unwrap();
    assert_valid_pdf_without_non_finite_or_empty_functions(&bytes);
    let doc = Document::load_mem(&bytes).unwrap();
    let page_id = *doc.get_pages().values().next().unwrap();
    let ops = doc.get_and_decode_page_content(page_id).unwrap().operations;
    assert!(
        ops.iter().any(|op| op.operator == "f" || op.operator == "f*"),
        "valid red rect sibling should still paint despite invisible malformed <path>"
    );
}
