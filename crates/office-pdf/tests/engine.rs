use std::collections::HashMap;

use lopdf::{content::Operation, dictionary, Dictionary, Document, Object, ObjectId, Stream};
use office_pdf::{
    images_to_pdf, inject_ocr_text_layer, inspect_pdf, render_document_to_pdf, unpack_blobs, ImagePdfPageInput, OcrPageLayer,
    PdfDocumentInput,
};
use serde_json::{json, Value};

fn fonts() -> HashMap<String, Vec<u8>> {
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
}

fn page(items: Value) -> Value {
    json!({"widthPt": 240, "heightPt": 180, "scaleX": 1.25, "scaleY": 0.75, "offsetXPt": 4, "offsetYPt": 8,
        "clipRectPx": [0,0,180,220], "items": items})
}

fn doc(pages: Vec<Value>, styles: Value) -> PdfDocumentInput {
    serde_json::from_value(json!({"pages": pages, "styles": styles,
        "metadata": {"title": "Office Ω", "author": "Writan", "subject": "Vector export", "creator": "Writan Test"}}))
    .unwrap()
}

fn text(x: f64, y: f64, s: usize, text: &str) -> Value {
    json!({"t": "text", "x": x, "y": y, "w": 65, "s": s, "text": text})
}

fn loaded(bytes: &[u8]) -> Document {
    Document::load_mem(bytes).unwrap()
}

fn res(doc: &Document, id: ObjectId) -> &Dictionary {
    doc.get_dictionary(id).unwrap().get_deref(b"Resources", doc).unwrap().as_dict().unwrap()
}

fn ops(doc: &Document, page: ObjectId) -> Vec<Operation> {
    doc.get_and_decode_page_content(page).unwrap().operations
}

fn png() -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().unwrap().write_image_data(&[40, 80, 120, 255, 1, 2, 3, 80]).unwrap();
    bytes
}

const JPEG: &[u8] = include_bytes!("fixtures/pixels.jpg");

#[test]
fn blob_pack_bounds_and_utf8() {
    assert!(unpack_blobs(&[]).is_err());
    assert!(unpack_blobs(&u32::MAX.to_le_bytes()).is_err());
    assert_eq!(unpack_blobs(&[0; 4]).unwrap().len(), 0);
    let pack = [1u32.to_le_bytes().as_slice(), &2u32.to_le_bytes(), "á".as_bytes(), &3u32.to_le_bytes(), &[5, 6, 7]].concat();
    assert_eq!(unpack_blobs(&pack).unwrap()["á"], [5, 6, 7]);
    for end in 0..pack.len() {
        assert!(unpack_blobs(&pack[..end]).is_err());
    }
    let mut invalid = pack.clone();
    invalid[8] = 255;
    assert!(unpack_blobs(&invalid).is_err());
    invalid = pack.clone();
    invalid.push(0);
    assert!(unpack_blobs(&invalid).is_err());
    let repeated = [2u32.to_le_bytes().as_slice(), &pack[4..], &pack[4..]].concat();
    assert!(unpack_blobs(&repeated).is_err());
}

#[test]
fn word_pages_and_transformed_safe_links() {
    let mut links: Vec<_> =
        ["https://example.test/part", "mailto:help@example.test", "javascript:alert(1)", "file:///private", "https://", "data:,x"]
            .iter()
            .enumerate()
            .map(|(i, link)| {
                let mut item = text(1., 12. + i as f64 * 15., 0, "Link");
                item["link"] = json!(link);
                item
            })
            .collect();
    links.push(text(6., 105., 1, "Office straße"));
    let input = doc(
        vec![
            page(json!([{"t":"group","x":12,"y":20,"w":80,"h":115,"rot":90,"fh":true,"clip":true,"id":"hf-dim","items":links}])),
            page(json!([text(10., 20., 0, "Next page"), text(10., 42., 2, "Struck and dashed"), text(10., 64., 3, "Dotted")])),
        ],
        json!([
            {"font":"bold italic 14.67px \"Calibri\", \"Carlito\", sans-serif","color":"#123","ascent":8,"descent":2},
            {"font":"16px Calibri","color":"#222", "smallCaps":true,"shift":2,"decoration":"underline wavy"},
            {"font":"12px Calibri","color":"black","decoration":"line-through underline dashed"},
            {"font":"12px Calibri","color":"black","decoration":"underline dotted"},
        ]),
    );
    let bytes = render_document_to_pdf(&input, &HashMap::new(), &fonts()).unwrap();
    let pdf = loaded(&bytes);
    assert_eq!(pdf.version, "1.7");
    let info = pdf.trailer.get_deref(b"Info", &pdf).unwrap().as_dict().unwrap();
    assert_eq!(lopdf::decode_text_string(info.get(b"Title").unwrap()).unwrap(), "Office Ω");
    assert_eq!(lopdf::decode_text_string(info.get(b"Producer").unwrap()).unwrap(), "Writan PDF Engine");
    let pages = pdf.get_pages();
    assert_eq!(pages.len(), 2);
    let first = pages[&1];
    let operations = ops(&pdf, first);
    assert!(!operations.iter().any(|o| o.operator == "gs"), "opaque header/footer");
    assert!(operations.iter().any(|o| o.operator == "c"), "wavy underline");
    assert!(operations.iter().any(|o| o.operator == "BDC"), "small caps preserve original casing");
    assert!(operations.iter().any(|o| o.operator == "Tf" && (o.operands[1].as_float().unwrap() - 12.48).abs() < 0.001));
    assert!(ops(&pdf, pages[&2]).iter().any(|o| o.operator == "d"));
    let page = pdf.get_dictionary(first).unwrap();
    let annotations = page.get(b"Annots").unwrap().as_array().unwrap();
    assert_eq!(annotations.len(), 2);
    for (object, uri) in annotations.iter().zip(["https://example.test/part", "mailto:help@example.test"]) {
        let link = pdf.get_dictionary(object.as_reference().unwrap()).unwrap();
        assert_eq!(link.get(b"Subtype").unwrap().as_name().unwrap(), b"Link");
        assert_eq!(link.get(b"Border").unwrap().as_array().unwrap(), &[0.into(), 0.into(), 0.into()]);
        let action = link.get(b"A").unwrap().as_dict().unwrap();
        assert_eq!(action.get(b"S").unwrap().as_name().unwrap(), b"URI");
        assert_eq!(action.get(b"URI").unwrap().as_str().unwrap(), uri.as_bytes());
    }
    let link = pdf.get_dictionary(annotations[0].as_reference().unwrap()).unwrap();
    let coords: Vec<_> = link.get(b"Rect").unwrap().as_array().unwrap().iter().map(|o| o.as_float().unwrap()).collect();
    assert_eq!(coords, [123.375, 84.625, 135.875, 133.375]);
    assert_eq!(inspect_pdf(&bytes).unwrap().annotation_count, 2);
}

#[test]
fn wide_and_outlined_text() {
    let mut wide = text(10., 20., 0, "Wide");
    wide["w"] = json!(0);
    let input = doc(
        vec![page(json!([wide, text(10., 50., 1, "Hollow")]))],
        json!([
            {"font":"16px Calibri","color":"#000","scale":1.5},
            {"font":"16px Calibri","color":"#c00","outline":0.67},
        ]),
    );
    let pdf = loaded(&render_document_to_pdf(&input, &HashMap::new(), &fonts()).unwrap());
    let operations = ops(&pdf, pdf.get_pages()[&1]);
    let number = |o: &Operation| o.operands[0].as_float().unwrap();
    assert!(operations.iter().any(|o| o.operator == "Tz" && (number(o) - 150.).abs() < 0.01), "drawn half as wide again");
    assert!(operations.iter().any(|o| o.operator == "Tr" && number(o) == 1.), "drawn as outlines");
}

#[test]
fn table_gradients_and_svg_vectors() {
    let mut p = page(json!([
        {"t":"rect","x":0,"y":0,"w":150,"h":24,"fill":"linear-gradient(90deg, rgba(0, 140, 255, .3) 0%, #aaffff 35%, #fff 100%)"},
        {"t":"rect","x":0,"y":24,"w":150,"h":24,"fill":"#eee"},
        {"t":"line","x1":0,"y1":0,"x2":150,"y2":0,"w":1,"color":"black","dash":"dashed"},
        {"t":"line","x1":0,"y1":48,"x2":150,"y2":48,"w":3,"color":"#005","dash":"double"},
        {"t":"path","x":5,"y":24,"d":"M0 0 l5 0 h5 v3 C10 8 15 2 20 5 s8 5 10 1 Q35 0 40 5 t10 0 A5 5 0 0 1 55 10 z","fill":"red","stroke":"blue","sw":1,"fillRule":"evenodd"}
    ]));
    p["svgs"] = json!([
        {"xPx":4,"yPx":52,"wPx":110,"hPx":35,"svg":r##"<svg viewBox="0 -10 50 20" style="color:navy"><defs><path id="m" d="M0 0 L10 0 L10 4 Z"/></defs><g fill="currentColor" transform="scale(1,-1) skewX(12)"><use xlink:href="#m" x="10"/><use href="#m" transform="matrix(1,0,0,1,22,0)"/><line x1="2" x2="37" y1="8" y2="8" stroke="currentColor"/></g></svg>"##},
        {"xPx":5,"yPx":94,"wPx":130,"hPx":70,"svg":r##"<svg viewBox="0 0 130 70" font-family="Calibri" font-size="10"><rect x=".5" y=".5" width="129" height="69" rx="4" fill="white" stroke="#242424"/><circle cx="80" cy="30" r="7" fill="#ffc400"/><path d="M90 30 A8 8 0 1 1 90 46 A8 8 0 1 1 90 30 Z M90 34 A4 4 0 1 0 90 42 A4 4 0 1 0 90 34 Z" fill="red" fill-rule="evenodd" fill-opacity=".5"/><text x="65" y="14" text-anchor="middle">Revenue &amp; Costs</text><text transform="translate(10 50) rotate(-90)" text-anchor="middle">Axis</text></svg>"##}
    ]);
    let input = doc(vec![p], json!([]));
    let bytes = render_document_to_pdf(&input, &HashMap::new(), &fonts()).unwrap();
    let pdf = loaded(&bytes);
    let first = pdf.get_pages()[&1];
    let resources = res(&pdf, first);
    assert!(!resources.has(b"XObject"));
    let shade = resources.get(b"Shading").unwrap().as_dict().unwrap().iter().next().unwrap().1;
    let shade = pdf.get_dictionary(shade.as_reference().unwrap()).unwrap();
    assert_eq!(shade.get(b"ShadingType").unwrap().as_i64().unwrap(), 2);
    let function = shade.get_deref(b"Function", &pdf).unwrap().as_dict().unwrap();
    assert_eq!(function.get(b"Functions").unwrap().as_array().unwrap().len(), 2);
    assert!(pdf.objects.values().any(|o| o.as_dict().is_ok_and(|d| d.has(b"SMask"))));
    let operations = ops(&pdf, first);
    for operator in ["W", "cm", "sh", "c", "B*", "f*", "BT", "Tm", "Tj", "gs", "d"] {
        assert!(operations.iter().any(|op| op.operator == operator), "missing {operator}");
    }
    let extracted = pdf.extract_text(&[1]).unwrap();
    assert!(extracted.contains("Revenue & Costs"), "{extracted:?}");
    assert!(extracted.contains("Axis"), "{extracted:?}");
    maybe_save("vectors.pdf", &bytes);
    // An SVG the parser can't read is left out; the rest of the document still exports.
    let mut malformed = page(json!([text(10., 20., 0, "Kept")]));
    malformed["svgs"] = json!([
        {"xPx":0,"yPx":0,"wPx":5,"hPx":5,"svg":"<svg><g></svg>"},
        {"xPx":0,"yPx":0,"wPx":5,"hPx":5,"svg":r#"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd"><svg><path d="M0 0 L5 5"/></svg>"#}
    ]);
    let styles = json!([{"font":"16px Arial","color":"#000","smallCaps":false}]);
    let bytes = render_document_to_pdf(&doc(vec![malformed], styles), &HashMap::new(), &fonts()).unwrap();
    assert!(loaded(&bytes).extract_text(&[1]).unwrap().contains("Kept"));
}

#[test]
fn radial_gradients_outlines_and_gradient_lines() {
    let fill = |fill: &str| json!({"t":"rect","x":0,"y":0,"w":80,"h":40,"fill":fill});
    let p = page(json!([
        fill("radial-gradient(circle 44.72px at 40px 20px,#ff0000 0%,#0000ff 100%)"),
        {"t":"group","x":10,"y":50,"w":80,"h":40,"path":"M0 0L80 0L40 40Z","items":[fill("radial-gradient(ellipse 40px 20px at 50% 50%,rgba(255, 0, 0, 0.5) 0%,#0000ff 100%)")]},
        {"t":"group","x":10,"y":100,"w":80,"h":40,"path":"M5 5L75 5L75 35Z","sw":3,"dash":"dash","items":[fill("linear-gradient(90deg,rgba(255, 0, 0, 0.5) 0%,#0000ff 100%)")]}
    ]));
    let bytes = render_document_to_pdf(&doc(vec![p], json!([])), &HashMap::new(), &fonts()).unwrap();
    let pdf = loaded(&bytes);
    let first = pdf.get_pages()[&1];
    let shades: Vec<_> = pdf.objects.values().filter_map(|o| o.as_dict().ok()?.get(b"ShadingType").ok()?.as_i64().ok()).collect();
    // The clear ones have a second for how clear they are.
    assert_eq!((shades.iter().filter(|t| **t == 3).count(), shades.iter().filter(|t| **t == 2).count()), (3, 2), "{shades:?}");
    // All three have the same colors, and the clear ones are as clear as each other.
    let ramps =
        pdf.objects.values().filter(|o| o.as_dict().is_ok_and(|d| d.get(b"FunctionType").is_ok_and(|t| t.as_i64().is_ok_and(|t| t == 3))));
    assert_eq!(ramps.count(), 2);
    let operations = ops(&pdf, first);
    assert!(operations.iter().any(|o| o.operator == "W") && operations.iter().any(|o| o.operator == "Do"));
    // One mask for each clear gradient (the line's is in its own drawing), and one for the line.
    let masks = pdf.objects.values().filter(|o| o.as_dict().is_ok_and(|d| d.has(b"SMask"))).count();
    assert_eq!(masks, 3);
    maybe_save("gradients.pdf", &bytes);
}

#[test]
fn dashes_grow_with_the_line_as_on_screen() {
    // As crates/office-engine/src/html.rs has them, in widths.
    let presets: [(&str, &[f32]); 11] = [
        ("dash", &[4., 3.]),
        ("lgDash", &[8., 3.]),
        ("dashDot", &[4., 3., 1., 3.]),
        ("lgDashDot", &[8., 3., 1., 3.]),
        ("lgDashDotDot", &[8., 3., 1., 3., 1., 3.]),
        ("dot", &[1., 3.]),
        ("sysDash", &[3., 1.]),
        ("sysDot", &[1., 1.]),
        ("sysDashDot", &[3., 1., 1., 1.]),
        ("sysDashDotDot", &[3., 1., 1., 1., 1., 1.]),
        ("dashed", &[3., 2.]),
    ];
    let lines = presets.map(|(dash, _)| json!({"t":"line","x1":0,"y1":9,"x2":90,"y2":9,"w":2,"color":"#000","dash":dash}));
    let bytes = render_document_to_pdf(&doc(vec![page(json!(lines))], json!([])), &HashMap::new(), &fonts()).unwrap();
    let pdf = loaded(&bytes);
    let drawn: Vec<Vec<f32>> = ops(&pdf, pdf.get_pages()[&1])
        .iter()
        .filter(|o| o.operator == "d")
        .map(|o| o.operands[0].as_array().unwrap().iter().map(|v| v.as_float().unwrap()).collect())
        .collect();
    assert_eq!(drawn, presets.map(|(_, lengths)| lengths.iter().map(|l| l * 2.).collect::<Vec<_>>()));
}

#[test]
fn text_in_a_gradient_stays_text() {
    let word = |ink: &str, y: i32| json!({"t":"group","x":10,"y":y,"w":180,"h":40,"ink":[ink, 8],"items":[{"t":"text","x":8,"y":28,"w":0,"s":0,"text":"Words"}]});
    let p = page(json!([
        word("linear-gradient(90deg,#ff0000 0%,#0000ff 100%)", 10),
        word("linear-gradient(180deg,#ff0000 0%,rgba(0, 0, 255, 0) 100%)", 60),
        {"t":"text","x":10,"y":130,"w":0,"s":0,"text":"plain"}
    ]));
    let styles = json!([{"font":"24px Arial","color":"#010203","decoration":"underline","smallCaps":false}]);
    let bytes = render_document_to_pdf(&doc(vec![p], styles), &HashMap::new(), &fonts()).unwrap();
    let pdf = loaded(&bytes);
    let text = pdf.extract_text(&[1]).unwrap();
    assert!(text.matches("Words").count() == 2 && text.contains("plain"), "{text}");
    let operations = ops(&pdf, pdf.get_pages()[&1]);
    // Its letters and its line are in the gradient, and only while it's drawn.
    assert_eq!(operations.iter().filter(|o| o.operator == "scn").count(), 2);
    assert_eq!(operations.iter().filter(|o| o.operator == "SCN").count(), 2);
    let masks = pdf.objects.values().filter(|o| o.as_dict().is_ok_and(|d| d.has(b"SMask"))).count();
    assert_eq!(masks, 1, "one of them fades out");
    maybe_save("text-gradient.pdf", &bytes);
}

#[test]
fn text_in_a_pattern_stays_text() {
    let word = |[front, behind]: [&str; 2], y: i32| json!({"t":"group","x":10,"y":y,"w":180,"h":40,"ink":[front, 8],"behind":behind,"path":"M0 0H4V4H0Z","tile":32,"items":[{"t":"text","x":8,"y":28,"w":0,"s":0,"text":"Words"}]});
    let p = page(json!([word(["#ff0000", "#ffff00"], 10), word(["rgba(0, 0, 255, 0.5)", "#ffff00"], 60)]));
    let styles = json!([{"font":"24px Arial","color":"#010203","decoration":null,"smallCaps":false}]);
    let bytes = render_document_to_pdf(&doc(vec![p], styles), &HashMap::new(), &fonts()).unwrap();
    let pdf = loaded(&bytes);
    assert_eq!(pdf.extract_text(&[1]).unwrap().matches("Words").count(), 2);
    assert_eq!(ops(&pdf, pdf.get_pages()[&1]).iter().filter(|o| o.operator == "scn").count(), 2);
    let number = |v: &lopdf::Object| v.as_float().unwrap();
    let mut patterns: Vec<_> = pdf
        .objects
        .values()
        .filter_map(|o| o.as_stream().ok())
        .filter(|s| s.dict.get(b"PatternType").is_ok())
        .map(|s| {
            let m = s.dict.get(b"Matrix").unwrap().as_array().unwrap();
            (
                number(&m[4]),
                number(&m[5]),
                number(s.dict.get(b"XStep").unwrap()),
                number(&s.dict.get(b"BBox").unwrap().as_array().unwrap()[2]),
            )
        })
        .collect();
    patterns.sort_by(|a, b| b.1.total_cmp(&a.1));
    // Each starts where its line does, and only solid dots go over the next squares.
    assert_eq!(patterns.iter().map(|p| (p.0, p.2, p.3)).collect::<Vec<_>>(), [(26.5, 32., 33.), (26.5, 32., 32.)], "{patterns:?}");
    maybe_save("text-pattern.pdf", &bytes);
}

#[test]
fn tiles_and_see_through_groups() {
    let tile = |x: i32| json!({"t":"tile","x":x,"y":10,"w":100,"h":50,"media":"m","tx":-4,"tw":20,"th":10});
    let p = page(json!([
        tile(0),
        {"t":"group","x":10,"y":70,"w":120,"h":60,"alpha":0.4,"items":[tile(5), {"t":"rect","x":0,"y":0,"w":60,"h":30,"fill":"#ff0000"}]},
        {"t":"group","x":10,"y":140,"w":60,"h":30,"path":"M0 0H1V1H0Z","tile":8,"items":[{"t":"rect","x":0,"y":0,"w":60,"h":30,"fill":"#00f"}]}
    ]));
    let media = HashMap::from([("m".to_string(), JPEG.to_vec())]);
    let bytes = render_document_to_pdf(&doc(vec![p], json!([])), &media, &fonts()).unwrap();
    let pdf = loaded(&bytes);
    let patterns: Vec<_> = pdf
        .objects
        .values()
        .filter_map(|o| o.as_stream().ok())
        .filter(|s| s.dict.get(b"PatternType").is_ok())
        .map(|s| s.dict.get(b"Matrix").unwrap().as_array().unwrap().iter().map(|v| v.as_float().unwrap()).collect::<Vec<_>>())
        .collect();
    assert_eq!(patterns.len(), 3);
    // On the page it's placed on the page; in the group's own drawing, in that.
    assert!(patterns.contains(&vec![1.25, 0., 0., -0.75, -1., 164.5]), "{patterns:?}");
    assert!(patterns.iter().any(|m| m[0] == 1. && m[3] == 1. && (m[4] - 1.).abs() < 0.01 && (m[5] - 10.).abs() < 0.01), "{patterns:?}");
    assert!(ops(&pdf, pdf.get_pages()[&1]).iter().any(|o| o.operator == "scn"));
    maybe_save("tiles.pdf", &bytes);
}

fn as_hex(s: &str) -> String {
    s.encode_utf16().map(|u| format!("{u:04X}")).collect()
}

#[test]
fn logical_unicode_and_subset_glyphs() {
    let strings = ["שלום עולם", "مرحبا بالعالم", "ABC שלום 123 نهاية", "שָׁלוֹם", "لا", "A⟰B"];
    let mut items: Vec<_> = strings
        .iter()
        .enumerate()
        .map(|(i, value)| {
            let mut item = text(20., 25. + i as f64 * 23., 0, value);
            item["rtl"] = json!(i < 5);
            item
        })
        .collect();
    items.last_mut().unwrap()["ws"] = json!(1.5);
    let stretched = page(json!(items));
    let mut uniform = stretched.clone();
    uniform["scaleX"] = json!(0.75);
    let input = doc(vec![stretched, uniform], json!([{"font":"18px Calibri","color":"black"}]));
    let bytes = render_document_to_pdf(&input, &HashMap::new(), &fonts()).unwrap();
    let pdf = loaded(&bytes);
    let page = pdf.get_pages()[&1];
    let embedded = res(&pdf, page).get_deref(b"Font", &pdf).unwrap().as_dict().unwrap();
    assert!(embedded.len() >= 3);
    let mut cmaps = String::new();
    for (_, reference) in embedded.iter() {
        let font = pdf.get_dictionary(reference.as_reference().unwrap()).unwrap();
        let cmap = font.get_deref(b"ToUnicode", &pdf).unwrap().as_stream().unwrap().decompressed_content().unwrap();
        cmaps.push_str(&String::from_utf8(cmap).unwrap().to_ascii_uppercase());
        let descendant = font.get(b"DescendantFonts").unwrap().as_array().unwrap()[0].as_reference().unwrap();
        let descendant = pdf.get_dictionary(descendant).unwrap();
        let file = descendant
            .get_deref(b"FontDescriptor", &pdf)
            .unwrap()
            .as_dict()
            .unwrap()
            .get_deref(b"FontFile2", &pdf)
            .unwrap()
            .as_stream()
            .unwrap()
            .decompressed_content()
            .unwrap();
        let face = ttf_parser::Face::parse(&file, 0).unwrap();
        assert!(face.number_of_glyphs() < 80);
        assert_eq!(descendant.get(b"CIDToGIDMap").unwrap().as_name().unwrap(), b"Identity");
        let widths = descendant.get(b"W").unwrap().as_array().unwrap();
        assert_eq!(widths[1].as_array().unwrap().len(), face.number_of_glyphs() as usize);
    }
    for ch in ['ש', 'ם', 'م', 'ب', '⟰'] {
        assert!(cmaps.contains(&format!("<{}>", as_hex(&ch.to_string()))), "{ch}: {cmaps}");
    }
    // Emits HarfBuzz's native visual-LTR batched runs so PDFium, MuPDF, and desktop PDF
    // viewers reconstruct logical Unicode without fragmenting RTL runs; lopdf concatenates raw
    // stream order without BiDi reordering (verified end-to-end in pdf-vector-export.mjs).
    let text = pdf.extract_text(&[1]).unwrap().replace('\u{200b}', "");
    let visual = |s: &str| s.chars().rev().collect::<String>();
    for expected in [visual("שלום עולם"), visual("مرحبا بالعالم"), "ABC".into(), "123".into(), "A⟰B".into()] {
        assert!(text.contains(&expected), "missing {expected} in {text:?}");
    }
    let operations = ops(&pdf, page);
    let begin = operations.iter().position(|o| o.operator == "BT").unwrap();
    let end = operations.iter().position(|o| o.operator == "ET").unwrap();
    let tm_count = operations[begin..end].iter().filter(|o| o.operator == "Tm").count();
    assert_eq!(tm_count, 1, "expected batched visual-LTR run for Hebrew phrase, got {tm_count} Tm ops");
    assert!(operations[begin..end].iter().any(|o| o.operator == "Tj" || o.operator == "TJ"));
    let marked: Vec<_> = operations
        .iter()
        .filter(|o| o.operator == "BDC")
        .map(|o| lopdf::decode_text_string(o.operands[1].as_dict().unwrap().get(b"ActualText").unwrap()).unwrap())
        .collect();
    assert!(marked.iter().any(|span| span.contains("שָׁ")));
    maybe_save("rtl.pdf", &bytes);
}

#[test]
fn jpeg_and_png_are_lossless_with_crop_and_ocr() {
    let png = png();
    let media = HashMap::from([("png".into(), png), ("jpeg".into(), JPEG.to_vec())]);
    let pages: Vec<ImagePdfPageInput> = serde_json::from_value(json!([
        {"mediaKey":"jpeg","mime":"image/jpeg","widthPt":240,"heightPt":180,"ocrLayer":{
            "pageIndex":0,"pageWidthPt":240,"pageHeightPt":180,
            "words":[{"text":"searchable","xPt":20,"yPt":30,"wPt":65,"hPt":13,"baselineYPt":40}]
        }},
        {"mediaKey":"png","mime":"image/png","widthPt":240,"heightPt":180}
    ]))
    .unwrap();
    let bytes = images_to_pdf(&pages, &media, &fonts()).unwrap();
    let pdf = loaded(&bytes);
    let streams: Vec<_> = pdf
        .objects
        .values()
        .filter_map(|o| o.as_stream().ok())
        .filter(|s| s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image"))
        .collect();
    let jpeg = streams.iter().find(|s| s.dict.get(b"Filter").and_then(Object::as_name).unwrap() == b"DCTDecode").unwrap();
    assert_eq!(jpeg.content, JPEG);
    let color = streams.iter().find(|s| s.dict.has(b"SMask")).unwrap();
    let alpha = color.dict.get_deref(b"SMask", &pdf).unwrap().as_stream().unwrap();
    assert_eq!(color.decompressed_content().unwrap(), [40, 80, 120, 1, 2, 3]);
    assert_eq!(alpha.decompressed_content().unwrap(), [255, 80]);
    let operations = ops(&pdf, pdf.get_pages()[&1]);
    assert!(operations.iter().any(|o| o.operator == "Tr" && o.operands == [3.into()]));
    assert!(pdf.extract_text(&[1]).unwrap().contains("searchable"));
    let input = doc(vec![page(json!([{"t":"image","x":20,"y":30,"w":100,"h":25,"media":"png","crop":[0.25,0.25,0.25,0.25]}]))], json!([]));
    let cropped = loaded(&render_document_to_pdf(&input, &media, &HashMap::new()).unwrap());
    let operations = ops(&cropped, cropped.get_pages()[&1]);
    assert!(operations.iter().any(|o| o.operator == "re" && o.operands == [20.into(), 30.into(), 100.into(), 25.into()]));
    assert!(operations
        .iter()
        .any(|o| o.operator == "cm" && o.operands == [200.into(), 0.into(), 0.into(), (-50).into(), (-30).into(), 67.5f32.into()]));
}

fn original_pdf(with_signature: bool, xref_stream: bool) -> Vec<u8> {
    let mut pdf = Document::with_version("1.7");
    if !xref_stream {
        pdf.reference_table.cross_reference_type = lopdf::xref::XrefType::CrossReferenceTable;
    }
    let pages = pdf.new_object_id();
    let form = if with_signature {
        let signature = pdf.add_object(dictionary! {"Type" => "Sig", "ByteRange" => vec![0.into(),100.into(),150.into(),50.into()]});
        let field = pdf.add_object(dictionary! {"FT" => "Sig", "T" => Object::string_literal("Approval"), "V" => signature});
        pdf.add_object(dictionary! {"Fields" => vec![Object::Reference(field)]})
    } else {
        pdf.add_object(dictionary! {"Fields" => Vec::<Object>::new()})
    };
    let bookmark = pdf.add_object(dictionary! {"Type" => "Outlines", "Count" => 0});
    let annotation =
        pdf.add_object(dictionary! {"Type" => "Annot", "Subtype" => "Text", "Rect" => vec![10.into(),10.into(),20.into(),20.into()]});
    let data = pdf.add_object(Stream::new(
        dictionary! {"Type" => "XObject", "Subtype" => "Image", "ColorSpace" => "DeviceRGB",
        "BitsPerComponent" => 8, "Width" => 2, "Height" => 2, "Filter" => "DCTDecode"},
        JPEG.to_vec(),
    ));
    let existing_font = pdf.add_object(dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica"});
    let fonts = pdf.add_object(dictionary! {"F_WOCR_0" => existing_font});
    let resources = pdf.add_object(dictionary! {"XObject" => dictionary! {"Photo" => data}, "Font" => fonts});
    let content = pdf.add_object(Stream::new(Dictionary::new(), b"70 0 0 70 0 0 cm /Photo Do".to_vec()));
    let mut children = Vec::new();
    for angle in [0, 90, 180, 270, 0] {
        let sub = pdf.new_object_id();
        let page = pdf.add_object(dictionary! {"Type" => "Page", "Parent" => sub, "Annots" => vec![Object::Reference(annotation)],
        "Contents" => if angle == 90 { Object::Array(vec![Object::Reference(content)]) } else { Object::Reference(content) }});
        pdf.set_object(
            sub,
            dictionary! {"Type" => "Pages", "Parent" => pages, "Kids" => vec![Object::Reference(page)], "Count" => 1, "Rotate" => angle},
        );
        children.push(Object::Reference(sub));
    }
    pdf.set_object(
        pages,
        dictionary! {"Type" => "Pages", "Kids" => children, "Count" => 5, "MediaBox" => vec![0.into(),0.into(),250.into(),200.into()],
        "CropBox" => vec![13.into(),27.into(),213.into(),127.into()], "Resources" => resources},
    );
    let root = pdf.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages, "Outlines" => bookmark, "AcroForm" => form});
    let info = pdf.add_object(dictionary! {"Title" => Object::string_literal("Original title")});
    pdf.trailer.set("Root", root);
    pdf.trailer.set("Info", info);
    pdf.trailer.set("ID", vec![Object::string_literal("pdf-test-id"), Object::string_literal("pdf-test-id")]);
    let mut bytes = Vec::new();
    pdf.save_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn inspection_detects_forms_outlines_annotations_signatures_and_encryption() {
    let pdf = original_pdf(true, false);
    let inspection = inspect_pdf(&pdf).unwrap();
    assert_eq!(inspection.page_count, 5);
    assert!(inspection.has_forms && inspection.has_outlines && inspection.has_digital_signature);
    assert_eq!(inspection.signature_fields, ["Approval"]);
    assert_eq!(inspection.annotation_count, 5);
    assert!(inject_ocr_text_layer(&pdf, &[], &fonts(), false).unwrap_err().contains("signed"));
    let allowed = inject_ocr_text_layer(&pdf, &[], &fonts(), true).unwrap();
    assert!(!inspect_pdf(&allowed).unwrap().has_digital_signature);
    assert!(inspect_pdf(b"%PDF-1.7\ntruncated").is_err());
    let mut encrypted = loaded(&original_pdf(false, false));
    let state = lopdf::EncryptionState::try_from(lopdf::EncryptionVersion::V1 {
        document: &encrypted,
        owner_password: "owner",
        user_password: "",
        permissions: lopdf::Permissions::all(),
    })
    .unwrap();
    encrypted.encrypt(&state).unwrap();
    let mut bytes = Vec::new();
    encrypted.save_to(&mut bytes).unwrap();
    let err = inspect_pdf(&bytes).unwrap_err();
    assert!(err.contains("Encrypted"), "{err}");
}

#[test]
fn blank_signature_field_is_not_a_signature() {
    let mut pdf = loaded(&original_pdf(false, false));
    // One field without a value, and one whose value is null, which PDF treats the same.
    let field = pdf.add_object(dictionary! {"FT" => "Sig", "T" => Object::string_literal("SignHere")});
    let null = pdf.add_object(dictionary! {"FT" => "Sig", "T" => Object::string_literal("Later"), "V" => Object::Null});
    let root = pdf.trailer.get(b"Root").unwrap().as_reference().unwrap();
    let form = pdf.get_dictionary(root).unwrap().get(b"AcroForm").unwrap().as_reference().unwrap();
    pdf.get_object_mut(form).unwrap().as_dict_mut().unwrap().set("Fields", vec![Object::Reference(field), Object::Reference(null)]);
    let mut bytes = Vec::new();
    pdf.save_to(&mut bytes).unwrap();
    let inspection = inspect_pdf(&bytes).unwrap();
    assert!(!inspection.has_digital_signature);
    assert!(inspection.signature_fields.is_empty());
    let copy = inject_ocr_text_layer(&bytes, &[], &fonts(), false).unwrap();
    assert!(loaded(&copy).objects.values().any(|o| o.as_dict().is_ok_and(|d| d.get(b"FT").ok() == Some(&Object::Name(b"Sig".to_vec())))));
}

#[test]
fn ocr_updates_all_rotations_and_preserves_original_pdf() {
    let layers: Vec<OcrPageLayer> = [(200, 100), (100, 200), (200, 100), (100, 200)]
        .iter()
        .enumerate()
        .map(|(i, &(w, h))| {
            serde_json::from_value(json!({
                "pageIndex":i, "pageWidthPt":w, "pageHeightPt":h,
                "words":[{"text":"OCR","xPt":10,"yPt":11,"wPt":32,"hPt":10,"baselineYPt":19},
                         {"text":"שלום עולם","xPt":45,"yPt":11,"wPt":50,"hPt":10,"rtl":true}]
            }))
            .unwrap()
        })
        .collect();
    for xref_stream in [false, true] {
        let src = original_pdf(false, xref_stream);
        let bytes = inject_ocr_text_layer(&src, &layers, &fonts(), false).unwrap();
        assert!(bytes.starts_with(&src), "the original PDF and image stream survive byte for byte");
        let old = loaded(&src);
        let updated = loaded(&bytes);
        assert_eq!(inspect_pdf(&bytes).unwrap().annotation_count, 5);
        for key in [b"AcroForm".as_slice(), b"Outlines"] {
            assert_eq!(updated.catalog().unwrap().get(key).unwrap(), old.catalog().unwrap().get(key).unwrap());
        }
        assert_eq!(updated.trailer.get(b"Info").unwrap(), old.trailer.get(b"Info").unwrap());
        let rotations = [[1, 0, 0, -1, 13, 127], [0, 1, 1, 0, 13, 27], [-1, 0, 0, 1, 213, 27], [0, -1, -1, 0, 213, 127]];
        for (i, (n, id)) in updated.get_pages().into_iter().enumerate() {
            let page = updated.get_dictionary(id).unwrap();
            assert_eq!(page.get(b"Annots").unwrap(), old.get_dictionary(id).unwrap().get(b"Annots").unwrap());
            if n == 5 {
                assert!(!page.has(b"Resources"));
                assert_eq!(old.get_page_contents(id), updated.get_page_contents(id));
                continue;
            }
            let streams = updated.get_page_contents(id);
            assert_eq!(streams.len(), 3, "page {n}");
            assert_eq!(streams[1], old.get_page_contents(id)[0]);
            let prefix = updated.get_object(streams[0]).unwrap().as_stream().unwrap();
            assert_eq!(&prefix.content, b"q\n");
            let suffix = updated.get_object(streams[2]).unwrap().as_stream().unwrap().decompressed_content().unwrap();
            assert!(suffix.starts_with(b"\nQ\nq\n"));
            let ops = ops(&updated, id);
            let matrix = rotations[i].into_iter().map(Object::from).collect::<Vec<_>>();
            assert!(ops.iter().any(|o| o.operator == "cm" && o.operands == matrix));
            assert!(ops.iter().any(|o| o.operator == "Tr" && o.operands == [3.into()]));
            assert!(ops.iter().any(|o| o.operator == "Tz"));
            let fonts = res(&updated, id).get_deref(b"Font", &updated).unwrap().as_dict().unwrap();
            assert!(fonts.has(b"F_WOCR_0") && fonts.len() >= 2);
            let extracted = updated.extract_text(&[n]).unwrap();
            assert!(extracted.contains("OCR"));
            assert!(extracted.contains(&"שלום עולם".chars().rev().collect::<String>()));
        }
        if xref_stream {
            maybe_save("ocr-original.pdf", &src);
            maybe_save("ocr.pdf", &bytes);
        }
    }
}

#[test]
fn signed_ocr_copy_strips_signature_and_keeps_annotations_and_outlines() {
    let pdf = original_pdf(true, false);
    let layers: Vec<OcrPageLayer> = vec![serde_json::from_value(json!({
        "pageIndex": 0, "pageWidthPt": 200, "pageHeightPt": 100,
        "words": [{"text": "Verified", "xPt": 10, "yPt": 11, "wPt": 45, "hPt": 10, "baselineYPt": 19}]
    }))
    .unwrap()];
    assert!(inject_ocr_text_layer(&pdf, &layers, &fonts(), false).unwrap_err().contains("signed"));
    let allowed = inject_ocr_text_layer(&pdf, &layers, &fonts(), true).unwrap();
    let inspected = inspect_pdf(&allowed).unwrap();
    assert!(!inspected.has_digital_signature);
    assert!(inspected.signature_fields.is_empty());
    assert!(inspected.has_outlines);
    assert_eq!(inspected.annotation_count, 5);
    assert!(loaded(&allowed).extract_text(&[1]).unwrap().contains("Verified"));
}

#[test]
fn kerned_latin_emits_tj_adjustments_from_nominal_widths() {
    let input = doc(vec![page(json!([text(10., 40., 0, "AVATAR To Wave")]))], json!([{"font":"24px Calibri","color":"black"}]));
    let bytes = render_document_to_pdf(&input, &HashMap::new(), &fonts()).unwrap();
    let pdf = loaded(&bytes);
    let page_id = pdf.get_pages()[&1];
    let page_ops = ops(&pdf, page_id);
    let has_tj_kerning = page_ops.iter().any(|op| {
        op.operator == "TJ"
            && op.operands.first().and_then(|o| o.as_array().ok()).is_some_and(|arr| {
                arr.iter().any(|el| matches!(el, Object::Real(r) if r.abs() >= 0.5) || matches!(el, Object::Integer(i) if *i != 0))
            })
    });
    assert!(has_tj_kerning, "expected non-zero TJ kerning adjustment in AVATAR To Wave");
    assert!(pdf.extract_text(&[1]).unwrap().contains("AVATAR To Wave"));
}

#[test]
fn jpeg_exif_orientation_6_preserves_dct_and_rotates_transform() {
    let app1: &[u8] = &[
        0xff, 0xe1, 0x00, 0x1e, b'E', b'x', b'i', b'f', 0x00, 0x00, b'M', b'M', 0x00, 0x2a, 0x00, 0x00, 0x00, 0x08, 0x00, 0x01, 0x01, 0x12,
        0x00, 0x03, 0x00, 0x00, 0x00, 0x01, 0x00, 0x06, 0x00, 0x00,
    ];
    let mut exif_jpeg = Vec::with_capacity(JPEG.len() + app1.len());
    exif_jpeg.extend_from_slice(&JPEG[..2]);
    exif_jpeg.extend_from_slice(app1);
    exif_jpeg.extend_from_slice(&JPEG[2..]);
    let pages =
        vec![ImagePdfPageInput { media_key: "photo".into(), mime: "image/jpeg".into(), width_pt: 200., height_pt: 100., ocr_layer: None }];
    let bytes = images_to_pdf(&pages, &HashMap::from([("photo".into(), exif_jpeg.clone())]), &fonts()).unwrap();
    let pdf = loaded(&bytes);
    let xobjs = res(&pdf, pdf.get_pages()[&1]).get_deref(b"XObject", &pdf).unwrap().as_dict().unwrap();
    let img_ref = xobjs.iter().next().unwrap().1.as_reference().unwrap();
    let img_stream = pdf.get_object(img_ref).unwrap().as_stream().unwrap();
    assert_eq!(img_stream.dict.get(b"Filter").unwrap().as_name().unwrap(), b"DCTDecode");
    assert_eq!(img_stream.content, exif_jpeg);
    assert!(ops(&pdf, pdf.get_pages()[&1])
        .iter()
        .any(|op| op.operator == "cm" && op.operands == [0.into(), 100.into(), 200.into(), 0.into(), 0.into(), 0.into()]));
}

#[test]
fn oriented_ocr_word_emits_rotated_matrix_and_extracts_text() {
    let src = original_pdf(false, false);
    let layers: Vec<OcrPageLayer> = vec![serde_json::from_value(json!({
        "pageIndex": 0,
        "pageWidthPt": 200,
        "pageHeightPt": 100,
        "words": [
            {
                "text": "VERTICAL",
                "xPt": 34, "yPt": 20, "wPt": 12, "hPt": 60,
                "baselineX0Pt": 40, "baselineY0Pt": 20,
                "baselineX1Pt": 40, "baselineY1Pt": 80,
                "orientedHPt": 12
            },
            {
                "text": "SKEWED",
                "xPt": 90, "yPt": 40, "wPt": 60, "hPt": 18,
                "baselineX0Pt": 90, "baselineY0Pt": 55,
                "baselineX1Pt": 150, "baselineY1Pt": 45,
                "orientedHPt": 10
            }
        ]
    }))
    .unwrap()];
    let bytes = inject_ocr_text_layer(&src, &layers, &fonts(), false).unwrap();
    let pdf = loaded(&bytes);
    let page_ops = ops(&pdf, pdf.get_pages()[&1]);
    assert!(page_ops
        .iter()
        .any(|op| op.operator == "cm" && op.operands == [0.into(), 1.into(), (-1).into(), 0.into(), 40.into(), 20.into()]));
    let extracted = pdf.extract_text(&[1]).unwrap();
    assert!(extracted.contains("VERTICAL"), "{extracted:?}");
    assert!(extracted.contains("SKEWED"), "{extracted:?}");
}

#[test]
fn signed_form_widget_kids_are_stripped_while_regular_fields_survive() {
    let mut pdf = Document::with_version("1.7");
    let pages = pdf.new_object_id();
    let page = pdf.new_object_id();
    let sig_val = pdf.add_object(dictionary! {"Type" => "Sig", "ByteRange" => vec![0.into(), 100.into(), 150.into(), 50.into()]});
    let sig_field = pdf.new_object_id();
    let sig_ap = pdf.add_object(Stream::new(
        dictionary! {"Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 50.into(), 20.into()]},
        b"q Q".to_vec(),
    ));
    let sig_widget = pdf.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "Parent" => sig_field,
        "Rect" => vec![10.into(), 10.into(), 60.into(), 30.into()],
        "AP" => dictionary! {"N" => sig_ap}
    });
    pdf.set_object(
        sig_field,
        dictionary! {"FT" => "Sig", "T" => Object::string_literal("Signer"), "V" => sig_val, "Kids" => vec![Object::Reference(sig_widget)]},
    );
    let tx_widget = pdf.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "T" => Object::string_literal("Notes"),
        "Rect" => vec![10.into(), 40.into(), 120.into(), 60.into()], "V" => Object::string_literal("ok")
    });
    let form = pdf.add_object(dictionary! {"SigFlags" => 3, "Fields" => vec![Object::Reference(sig_field), Object::Reference(tx_widget)]});
    let content = pdf.add_object(Stream::new(Dictionary::new(), b"q Q".to_vec()));
    pdf.set_object(
        page,
        dictionary! {"Type" => "Page", "Parent" => pages, "MediaBox" => vec![0.into(), 0.into(), 200.into(), 100.into()],
        "Annots" => vec![Object::Reference(sig_widget), Object::Reference(tx_widget)], "Contents" => content},
    );
    pdf.set_object(pages, dictionary! {"Type" => "Pages", "Kids" => vec![Object::Reference(page)], "Count" => 1});
    let root = pdf.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages, "AcroForm" => form});
    pdf.trailer.set("Root", root);
    let mut src = Vec::new();
    pdf.save_to(&mut src).unwrap();

    let layers: Vec<OcrPageLayer> = vec![serde_json::from_value(json!({
        "pageIndex": 0, "pageWidthPt": 200, "pageHeightPt": 100,
        "words": [{"text": "Clean", "xPt": 10, "yPt": 20, "wPt": 30, "hPt": 10}]
    }))
    .unwrap()];
    let out = inject_ocr_text_layer(&src, &layers, &fonts(), true).unwrap();
    let inspected = inspect_pdf(&out).unwrap();
    assert!(!inspected.has_digital_signature);
    assert!(inspected.has_forms);
    assert_eq!(inspected.annotation_count, 1);
    let cleaned = loaded(&out);
    assert!(!cleaned.objects.contains_key(&sig_widget));
    assert!(!cleaned.objects.contains_key(&sig_ap));
    let remaining_form = cleaned.catalog().unwrap().get_deref(b"AcroForm", &cleaned).unwrap().as_dict().unwrap();
    assert!(!remaining_form.has(b"SigFlags"));
    assert_eq!(remaining_form.get_deref(b"Fields", &cleaned).unwrap().as_array().unwrap().len(), 1);
}

#[test]
fn signed_indirect_ap_chain_and_shared_ap_are_handled_safely() {
    let mut pdf = Document::with_version("1.7");
    let pages = pdf.new_object_id();
    let page = pdf.new_object_id();
    let sig_val_leaf = pdf.add_object(dictionary! {"Type" => "Sig", "ByteRange" => vec![0.into(), 100.into(), 150.into(), 50.into()]});
    let sig_val_hop = pdf.add_object(Object::Reference(sig_val_leaf));
    let sig_ap_stream = pdf.add_object(Stream::new(
        dictionary! {"Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 50.into(), 20.into()]},
        b"q 1 0 0 rg 0 0 50 20 re f Q".to_vec(),
    ));
    let sig_ap_stream_hop = pdf.add_object(Object::Reference(sig_ap_stream));
    let shared_ap_stream = pdf.add_object(Stream::new(
        dictionary! {"Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 80.into(), 20.into()]},
        b"q 0 1 0 rg 0 0 80 20 re f Q".to_vec(),
    ));
    let shared_ap_hop = pdf.add_object(Object::Reference(shared_ap_stream));
    let sig_ap_dict = pdf.add_object(dictionary! {"N" => sig_ap_stream_hop, "R" => shared_ap_stream});
    let sig_ap_dict_hop = pdf.add_object(Object::Reference(sig_ap_dict));
    let sig_field = pdf.new_object_id();
    let sig_widget = pdf.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "Parent" => sig_field,
        "Rect" => vec![10.into(), 10.into(), 60.into(), 30.into()],
        "AP" => sig_ap_dict_hop
    });
    let sig_widget_kid_hop = pdf.add_object(Object::Reference(sig_widget));
    let sig_widget_annot_hop_inner = pdf.add_object(Object::Reference(sig_widget));
    let sig_widget_annot_hop_outer = pdf.add_object(Object::Reference(sig_widget_annot_hop_inner));
    pdf.set_object(
        sig_field,
        dictionary! {"FT" => "Sig", "T" => Object::string_literal("Signer"), "V" => sig_val_hop, "Kids" => vec![Object::Reference(sig_widget_kid_hop)]},
    );
    let tx_ap_dict = pdf.add_object(dictionary! {"N" => shared_ap_hop});
    let tx_widget = pdf.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "T" => Object::string_literal("Notes"),
        "Rect" => vec![10.into(), 40.into(), 120.into(), 60.into()],
        "V" => Object::string_literal("ok"),
        "AP" => tx_ap_dict
    });
    let form = pdf.add_object(dictionary! {"SigFlags" => 3, "Fields" => vec![Object::Reference(sig_field), Object::Reference(tx_widget)]});
    let content = pdf.add_object(Stream::new(Dictionary::new(), b"q Q".to_vec()));
    pdf.set_object(
        page,
        dictionary! {"Type" => "Page", "Parent" => pages, "MediaBox" => vec![0.into(), 0.into(), 200.into(), 100.into()],
        "Annots" => vec![Object::Reference(sig_widget_annot_hop_outer), Object::Reference(tx_widget)], "Contents" => content},
    );
    pdf.set_object(pages, dictionary! {"Type" => "Pages", "Kids" => vec![Object::Reference(page)], "Count" => 1});
    let root = pdf.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages, "AcroForm" => form});
    pdf.trailer.set("Root", root);
    let mut src = Vec::new();
    pdf.save_to(&mut src).unwrap();

    let layers: Vec<OcrPageLayer> = vec![serde_json::from_value(json!({
        "pageIndex": 0, "pageWidthPt": 200, "pageHeightPt": 100,
        "words": [{"text": "Clean", "xPt": 10, "yPt": 20, "wPt": 30, "hPt": 10}]
    }))
    .unwrap()];
    let out = inject_ocr_text_layer(&src, &layers, &fonts(), true).unwrap();
    let inspected = inspect_pdf(&out).unwrap();
    assert!(!inspected.has_digital_signature);
    assert!(inspected.has_forms);
    assert_eq!(inspected.annotation_count, 1);
    let cleaned = loaded(&out);
    for removed in [
        sig_val_leaf,
        sig_val_hop,
        sig_ap_stream,
        sig_ap_stream_hop,
        sig_ap_dict,
        sig_ap_dict_hop,
        sig_field,
        sig_widget,
        sig_widget_kid_hop,
        sig_widget_annot_hop_inner,
        sig_widget_annot_hop_outer,
    ] {
        assert!(!cleaned.objects.contains_key(&removed), "signature chain object {removed:?} should be stripped");
    }
    let page_annots = cleaned.get_dictionary(cleaned.get_pages()[&1]).unwrap().get_deref(b"Annots", &cleaned).unwrap().as_array().unwrap();
    assert_eq!(page_annots, &[Object::Reference(tx_widget)]);
    assert!(cleaned.objects.contains_key(&tx_ap_dict), "regular widget AP dict must survive");
    assert!(cleaned.objects.contains_key(&shared_ap_hop), "regular widget indirect AP hop must survive");
    assert!(cleaned.objects.contains_key(&shared_ap_stream), "shared appearance stream must survive via regular widget");
    assert!(cleaned.get_object(shared_ap_hop).unwrap().as_stream().is_ok());
}

#[test]
fn malformed_exif_offset_does_not_panic() {
    let bad_exif: &[u8] = &[0xff, 0xe1, 0x00, 0x10, b'E', b'x', b'i', b'f', 0x00, 0x00, b'M', b'M', 0x00, 0x2a, 0xff, 0xff, 0xff, 0xff];
    let mut bad_jpeg = Vec::with_capacity(JPEG.len() + bad_exif.len());
    bad_jpeg.extend_from_slice(&JPEG[..2]);
    bad_jpeg.extend_from_slice(bad_exif);
    bad_jpeg.extend_from_slice(&JPEG[2..]);
    let pages =
        vec![ImagePdfPageInput { media_key: "bad".into(), mime: "image/jpeg".into(), width_pt: 20., height_pt: 10., ocr_layer: None }];
    let bytes = images_to_pdf(&pages, &HashMap::from([("bad".into(), bad_jpeg)]), &fonts()).unwrap();
    assert!(!bytes.is_empty());
}

fn maybe_save(filename: &str, bytes: &[u8]) {
    if let Some(dir) = std::env::var_os("WRITAN_PDF_TEST_OUTPUT") {
        std::fs::write(std::path::PathBuf::from(dir).join(filename), bytes).unwrap();
    }
}

fn sheet_fonts(f: &HashMap<String, Vec<u8>>) -> HashMap<&str, &[u8]> {
    f.iter().map(|(k, v)| (k.as_str(), v.as_slice())).collect()
}

fn pack_line(x1: f64, y1: f64, x2: f64, y2: f64) -> Vec<u8> {
    let mut out = u32::MAX.to_le_bytes().to_vec();
    for v in [x1, y1, x2, y2] {
        out.extend(v.to_le_bytes());
    }
    out
}

fn pack_cell(style: u32, coords: [f64; 7], text: &str) -> Vec<u8> {
    let mut out = style.to_le_bytes().to_vec();
    for v in coords {
        out.extend(v.to_le_bytes());
    }
    out.extend((text.len() as u32).to_le_bytes());
    out.extend(text.as_bytes());
    out
}

fn sheet_doc_with(items: Value) -> PdfDocumentInput {
    doc(vec![page(items)], json!([{"font":"16px Arial","color":"#000","smallCaps":false}]))
}

fn sheet_doc() -> PdfDocumentInput {
    sheet_doc_with(json!([]))
}

#[test]
fn sheet_packed_lines_match_paint_items() {
    let fonts = fonts();
    let lines = [[0., 0., 150., 0.], [0., 20., 150., 20.], [12., 0., 12., 480.]];
    let mut packed: Vec<u8> = lines.iter().flat_map(|&[x1, y1, x2, y2]| pack_line(x1, y1, x2, y2)).collect();
    packed.extend(pack_cell(0, [10., 20., 80., 16., 3., 12., 65.], "row 0"));
    let mut items: Vec<Value> =
        lines.iter().map(|&[x1, y1, x2, y2]| json!({"t":"line","x1":x1,"y1":y1,"x2":x2,"y2":y2,"w":1,"color":"#e1e1e1"})).collect();
    // The zero-rotation, unflipped clipping group the packed cell record stands in for.
    items.push(json!({"t":"group","x":10.,"y":20.,"w":80.,"h":16.,"rot":0.,"fh":false,"fv":false,"clip":true,
        "items":[{"t":"text","x":3.,"y":12.,"w":65.,"s":0,"text":"row 0"}]}));
    let via_items = render_document_to_pdf(&sheet_doc_with(json!(items)), &HashMap::new(), &fonts).unwrap();
    let via_packed =
        office_pdf::render_sheet_pages(&sheet_doc(), &sheet_fonts(&fonts), |index| (index == 0).then(|| packed.clone())).unwrap();
    let (items, packed) = (loaded(&via_items), loaded(&via_packed));
    let paths = |pdf: &Document| {
        ops(pdf, pdf.get_pages()[&1])
            .into_iter()
            .filter(|op| matches!(op.operator.as_str(), "m" | "l"))
            .map(|op| (op.operator, op.operands))
            .collect::<Vec<_>>()
    };
    assert_eq!(paths(&items), paths(&packed));
    let commands = ops(&packed, packed.get_pages()[&1]);
    assert_eq!(commands.iter().filter(|op| op.operator == "S").count(), 1);
    assert_eq!(commands.iter().filter(|op| op.operator == "RG").count(), 1);
    assert_eq!(items.extract_text(&[1]).unwrap(), packed.extract_text(&[1]).unwrap());
}

#[test]
fn sheet_packed_cells_draw_their_text() {
    let fonts = fonts();
    let mut packed = pack_line(0., 0., 150., 0.);
    packed.extend(pack_cell(0, [10., 20., 80., 16., 3., 12., 65.], "row 0"));
    packed.extend(pack_cell(0, [10., 40., 80., 16., 3., 12., 65.], "hello"));
    let bytes = office_pdf::render_sheet_pages(&sheet_doc(), &sheet_fonts(&fonts), |index| (index == 0).then(|| packed.clone())).unwrap();
    let pdf = loaded(&bytes);
    let extracted = pdf.extract_text(&[1]).unwrap();
    assert!(extracted.contains("row 0"), "{extracted:?}");
    assert!(extracted.contains("hello"), "{extracted:?}");
}

#[test]
fn sheet_pages_reject_truncated_or_missing_records() {
    let fonts = fonts();
    let valid = pack_cell(0, [10., 20., 80., 16., 3., 12., 65.], "row 0");
    for end in 1..valid.len() {
        let truncated = valid[..end].to_vec();
        assert!(
            office_pdf::render_sheet_pages(&sheet_doc(), &sheet_fonts(&fonts), |index| (index == 0).then(|| truncated.clone())).is_err(),
            "len {end}"
        );
    }
    let mut invalid_utf8 = pack_cell(0, [10., 20., 80., 16., 3., 12., 65.], "ab");
    let n = invalid_utf8.len();
    invalid_utf8[n - 1] = 0xff;
    assert!(office_pdf::render_sheet_pages(&sheet_doc(), &sheet_fonts(&fonts), |index| (index == 0).then(|| invalid_utf8.clone())).is_err());
    // A page the closure can't produce is an error, never a silent blank page.
    assert!(office_pdf::render_sheet_pages(&sheet_doc(), &sheet_fonts(&fonts), |_| None).is_err());
}

#[test]
fn ocr_words_keep_box_coordinates_at_different_heights() {
    let layers = serde_json::from_value::<Vec<OcrPageLayer>>(json!([{
        "pageIndex":0,"pageWidthPt":200,"pageHeightPt":100,
        "words":[
            {"text":"sales","xPt":10,"yPt":15,"wPt":39,"hPt":11.3482},
            {"text":"sales","xPt":80,"yPt":30,"wPt":41,"hPt":11.4109},
            {"text":"sales","xPt":100,"yPt":20,"wPt":12,"hPt":60,
             "baselineX0Pt":110,"baselineY0Pt":20,"baselineX1Pt":110,"baselineY1Pt":80,"orientedHPt":15.432}
        ]
    }]))
    .unwrap();
    let pdf = loaded(&inject_ocr_text_layer(&original_pdf(false, false), &layers, &fonts(), false).unwrap());
    let operations = ops(&pdf, pdf.get_pages()[&1]);
    // Effective horizontal and vertical scales from the old, per-box font sizes.
    let expected = [(11.3482, 147.21391, 10., 24.195614), (11.4109, 153.91295, 80., 39.246418), (15.432, 166.54831, 0., 0.)];
    let mut words = expected.into_iter();
    let mut scale = 0.;
    for op in operations {
        match op.operator.as_str() {
            "Tf" => assert_eq!(op.operands[1].as_float().unwrap(), 12.),
            "Tz" => scale = op.operands[0].as_float().unwrap(),
            "Tm" => {
                let (size, old_scale, x, y) = words.next().unwrap();
                let matrix: Vec<_> = op.operands.iter().map(|v| v.as_float().unwrap()).collect();
                assert!((12. * scale / 100. - size * old_scale / 100.).abs() < 1e-5);
                assert!((12. * matrix[3] + size * 0.8951049).abs() < 1e-5);
                assert_eq!(&matrix[4..], &[x, y]);
            }
            _ => {}
        }
    }
    assert!(words.next().is_none());
}

#[test]
fn text_mask_keeps_ink_and_antialiasing() {
    use std::io::Write;
    let input = sheet_doc_with(json!([{"t":"image","media":"run","x":10,"y":20,"w":20,"h":10}]));
    let mut blob = b"WAM1".to_vec();
    blob.extend(2u32.to_le_bytes());
    blob.extend(2u32.to_le_bytes());
    blob.extend([42, 88, 120]);
    let mut encoder = flate2::write::ZlibEncoder::new(blob, flate2::Compression::default());
    encoder.write_all(&[0, 128, 192, 255]).unwrap();
    let mut blob = encoder.finish().unwrap();
    let render = |data: &[u8]| render_document_to_pdf(&input, &HashMap::from([("run".into(), data.to_vec())]), &HashMap::new());
    let pdf = loaded(&render(&blob).unwrap());
    let ink = pdf.objects.values().filter_map(|o| o.as_stream().ok()).find(|s| s.dict.has(b"SMask")).unwrap();
    assert_eq!(ink.content, [42, 88, 120]);
    let mask = ink.dict.get_deref(b"SMask", &pdf).unwrap().as_stream().unwrap();
    assert_eq!(mask.dict.get(b"ColorSpace").unwrap().as_name().unwrap(), b"DeviceGray");
    assert_eq!(mask.dict.get(b"BitsPerComponent").unwrap().as_i64().unwrap(), 8);
    assert_eq!(mask.decompressed_content().unwrap(), [0, 128, 192, 255]);
    assert!(render(&blob[..blob.len() - 1]).is_err());
    blob[4] = 1;
    assert!(render(&blob).is_err());
    blob[4..12].fill(255);
    assert!(render(&blob).is_err());
}

#[test]
fn resized_sheet_rows_keep_baselines_and_clip_overflow() {
    let fonts = fonts();
    let mut packed = pack_cell(0, [10., 0., 100., 50., 3., 42., 65.], "tall");
    packed.extend(pack_cell(0, [10., 50., 100., 8., 3., 6., 65.], "short"));
    packed.extend(pack_cell(0, [10., 58., 20., 40., 3., 22., 65.], "narrow"));
    let pdf = loaded(&office_pdf::render_sheet_pages(&sheet_doc(), &sheet_fonts(&fonts), |_| Some(packed.clone())).unwrap());
    let content = ops(&pdf, pdf.get_pages()[&1]);
    let baselines: Vec<_> = content.iter().filter(|op| op.operator == "Tm").map(|op| op.operands[5].as_float().unwrap()).collect();
    assert_eq!(baselines, [42., 56., 80.]);
    // The page, the short row and the narrow cell need clips. The tall row fits.
    assert_eq!(content.iter().filter(|op| op.operator == "W").count(), 3);
    let text = pdf.extract_text(&[1]).unwrap();
    assert!(text.contains("tall") && text.contains("short") && text.contains("narrow"));
}

#[test]
fn resized_row_clips_italic_ink_and_decoration_like_full_export() {
    let mut fonts = fonts();
    fonts.insert("liberation-serif:italic".into(), include_bytes!("../../../src/engine/fonts/LiberationSerif-Italic.woff2").to_vec());
    let styles = json!([
        {"font":"16px Arial","color":"#000","decoration":"underline wavy"},
        {"font":"italic 48px Liberation Serif","color":"#000"}
    ]);
    // Two unmerged cells in an 80px row. The j advances inside the cell but its hook
    // extends more than 5px left of the origin, past the 3px inset into the populated cell.
    let mut packed = Vec::new();
    let mut items = Vec::new();
    for (style, x, label) in [(0, 10., "left"), (1, 90., "j")] {
        packed.extend(pack_cell(style, [x, 20., 80., 80., 3., 55., 60.], label));
        items.push(json!({"t":"group","x":x,"y":20.,"w":80.,"h":80.,"rot":0.,"fh":false,"fv":false,"clip":true,
            "items":[{"t":"text","x":3.,"y":55.,"w":60.,"s":style,"text":label}]}));
    }
    let full = render_document_to_pdf(&doc(vec![page(json!(items))], styles.clone()), &HashMap::new(), &fonts).unwrap();
    let live = office_pdf::render_sheet_pages(&doc(vec![page(json!([]))], styles), &sheet_fonts(&fonts), |_| Some(packed.clone())).unwrap();
    let clips = |bytes: &[u8]| {
        let pdf = loaded(bytes);
        let content = ops(&pdf, pdf.get_pages()[&1]);
        content
            .windows(2)
            .filter(|pair| pair[0].operator == "re" && pair[1].operator == "W")
            .map(|pair| pair[0].operands[2..].to_vec())
            .collect::<Vec<_>>()
    };
    assert_eq!(clips(&full).len(), 3);
    assert_eq!(clips(&live), clips(&full));
}

#[test]
fn covered_ltr_matches_full_shaping() {
    let fonts = fonts();
    for text in ["“Café” • résumé", "Ελληνικά", "До свидания", "e\u{301}cole", "AΩ", "Hello שלום"] {
        let (fast, full) = office_pdf::shape_fast_vs_slow(&fonts, "16px Arial", text, None, false, 0.).unwrap();
        assert_eq!(fast, full, "{text}");
    }
}

#[test]
fn deflated_tiff_strips_validate_size_and_preserve_bytes() {
    use std::io::Write;
    let page = ImagePdfPageInput {
        media_key: "scan".into(),
        mime: "image/x-writan-deflate".into(),
        width_pt: 100.,
        height_pt: 50.,
        ocr_layer: None,
    };
    let render =
        |bytes: &[u8]| images_to_pdf(std::slice::from_ref(&page), &HashMap::from([("scan".into(), bytes.to_vec())]), &HashMap::new());
    for (channels, color) in [(1, "DeviceGray"), (3, "DeviceRGB")] {
        let mut blob = b"WDF1".to_vec();
        blob.extend(2u32.to_le_bytes());
        blob.extend(1u32.to_le_bytes());
        blob.push(channels);
        let mut encoder = flate2::write::ZlibEncoder::new(blob, flate2::Compression::fast());
        encoder.write_all(&[10, 20, 30, 40, 50, 60][..2 * channels as usize]).unwrap();
        let mut blob = encoder.finish().unwrap();
        let pdf = loaded(&render(&blob).unwrap());
        let image = pdf.objects.values().filter_map(|o| o.as_stream().ok()).find(|s| s.dict.has(b"ColorSpace")).unwrap();
        assert_eq!(image.dict.get(b"ColorSpace").unwrap().as_name().unwrap(), color.as_bytes());
        assert_eq!(image.content, &blob[13..]);
        assert!(render(&blob[..blob.len() - 1]).is_err());
        blob[4] = 1;
        assert!(render(&blob).is_err());
        blob[4] = 3;
        assert!(render(&blob).is_err());
        blob[4..12].fill(255);
        assert!(render(&blob).is_err());
    }
}

#[test]
fn outlines_give_each_letter_and_say_when_a_font_has_none() {
    let fonts = fonts();
    let pack: HashMap<&str, &[u8]> = fonts.iter().map(|(k, v)| (k.as_str(), v.as_slice())).collect();
    let ask = |font: &str, text: &str| serde_json::from_value(json!({"font": font, "text": text})).unwrap();
    let out = office_pdf::text_outlines(&[ask("1000px Calibri", "il"), ask("1000px Calibri", "\u{827a}")], &pack);
    let il = out[0].as_ref().unwrap();
    assert_eq!(il.d.matches('G').count(), 2);
    assert!((il.width - 459.0).abs() < 2.0, "{}", il.width);
    assert!(out[1].is_none());
}
