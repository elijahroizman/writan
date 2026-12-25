use std::collections::HashMap;

use lopdf::{content::Operation, dictionary, Dictionary, Document, Object, ObjectId, Stream};
use office_pdf::{
    images_to_pdf, inject_ocr_text_layer, inspect_pdf, render_document_to_pdf, ImagePdfPageInput, OcrPageLayer, PdfDocumentInput,
};
use serde_json::{json, Value};

mod common;
use common::fonts;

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

const JPEG: &[u8] = include_bytes!("fixtures/pixels.jpg");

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
fn inspection_detects_forms_outlines_annotations_and_signatures() {
    let pdf = original_pdf(true, false);
    let inspection = inspect_pdf(&pdf, "").unwrap();
    assert_eq!(inspection.page_count, 5);
    assert!(inspection.has_forms && inspection.has_digital_signature);
    assert_eq!(inspection.signature_fields, ["Approval"]);
    assert_eq!(inspection.annotation_count, 5);
    assert!(inject_ocr_text_layer(&pdf, &[], &fonts(), false, "").unwrap_err().contains("signed"));
    let allowed = inject_ocr_text_layer(&pdf, &[], &fonts(), true, "").unwrap();
    assert!(!inspect_pdf(&allowed, "").unwrap().has_digital_signature);
    assert!(inspect_pdf(b"%PDF-1.7\ntruncated", "").is_err());
}

#[test]
fn an_encrypted_pdf_gets_its_text_layer_encrypted() {
    let encrypted = |signed| {
        let mut pdf = loaded(&original_pdf(signed, false));
        let state = lopdf::EncryptionState::try_from(lopdf::EncryptionVersion::V2 {
            document: &pdf,
            owner_password: "owner",
            user_password: "user",
            key_length: 128,
            permissions: lopdf::Permissions::PRINTABLE,
        })
        .unwrap();
        pdf.encrypt(&state).unwrap();
        let mut bytes = Vec::new();
        pdf.save_to(&mut bytes).unwrap();
        bytes
    };
    let layers: Vec<OcrPageLayer> = vec![serde_json::from_value(json!({
        "pageIndex": 0, "pageWidthPt": 200, "pageHeightPt": 100, "words": [{"text": "Scanned", "xPt": 10, "yPt": 20, "wPt": 30, "hPt": 10}]
    }))
    .unwrap()];
    let src = encrypted(false);
    assert!(inspect_pdf(&src, "").is_err() && inspect_pdf(&src, "wrong").is_err());
    assert!(inspect_pdf(&src, "user").unwrap().encrypted);
    let out = inject_ocr_text_layer(&src, &layers, &fonts(), false, "user").unwrap();
    assert!(out.starts_with(&src));
    assert!(inspect_pdf(&out, "").is_err(), "it still needs the password");
    let read = Document::load_mem_with_options(&out, lopdf::LoadOptions::with_password("user")).unwrap();
    assert!(read.extract_text(&[1]).unwrap().contains("Scanned"));
    // lopdf would encrypt the text with the wrong key.
    assert!(inject_ocr_text_layer(&src, &layers, &fonts(), false, "owner").unwrap_err().contains("not the owner’s"));
    // A signed one is written anew, which would leave out the encryption.
    assert!(inject_ocr_text_layer(&encrypted(true), &layers, &fonts(), true, "user").unwrap_err().contains("signed and encrypted"));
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
        let bytes = inject_ocr_text_layer(&src, &layers, &fonts(), false, "").unwrap();
        assert!(bytes.starts_with(&src), "the original PDF and image stream survive byte for byte");
        let old = loaded(&src);
        let updated = loaded(&bytes);
        assert_eq!(inspect_pdf(&bytes, "").unwrap().annotation_count, 5);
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
    }
}

#[test]
fn letters_no_font_has_are_read_from_one_font() {
    let text = "季度报告 분기보고서 四半期";
    let words: Vec<_> =
        text.split(' ').enumerate().map(|(i, word)| json!({"text": word, "xPt": 10, "yPt": 10 + i * 20, "wPt": 60, "hPt": 12})).collect();
    let layer: OcrPageLayer =
        serde_json::from_value(json!({"pageIndex": 0, "pageWidthPt": 200, "pageHeightPt": 100, "words": words})).unwrap();
    let src = original_pdf(false, false);
    let pdf = loaded(&inject_ocr_text_layer(&src, &[layer], &fonts(), false, "").unwrap());
    let page = pdf.get_pages()[&1];
    // The page had one font already.
    assert_eq!(res(&pdf, page).get_deref(b"Font", &pdf).unwrap().as_dict().unwrap().len(), 2);
    let read = pdf.extract_text(&[1]).unwrap();
    assert!(text.split(' ').all(|word| read.contains(word)), "{read}");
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
    let out = inject_ocr_text_layer(&src, &layers, &fonts(), true, "").unwrap();
    let inspected = inspect_pdf(&out, "").unwrap();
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
fn covered_ltr_matches_full_shaping() {
    let fonts = fonts();
    for text in ["“Café” • résumé", "Ελληνικά", "До свидания", "e\u{301}cole", "AΩ", "Hello שלום"] {
        let (fast, full) = office_pdf::shape_fast_vs_slow(&fonts, "16px Arial", text, None, false, 0.).unwrap();
        assert_eq!(fast, full, "{text}");
    }
}
