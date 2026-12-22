//! A save must not change what a macro-enabled document, a template or a slide show is: Office
//! refuses a file whose main part's content type doesn't match its extension.

use office_core::model::{Block, Body, Document, Kind, Paragraph, Slide};
use office_core::opc::Package;

const VBA: &str = "application/vnd.ms-office.vbaProject";

/// A new document saved as `media`, with a macro project in it, edited and saved again.
fn edited(kind: Kind, media: &str, edit: impl Fn(&mut Document)) -> Package {
    let mut pkg = Package::read(&office_core::write(&Document::new(kind), kind).unwrap()).unwrap();
    let main = pkg.main_part().unwrap();
    let bytes = pkg.part(&main).unwrap().to_vec();
    let vba = format!("{}/vbaProject.bin", main.split('/').next().unwrap());
    pkg.put(&main, bytes.clone(), media);
    pkg.put(&vba, b"vba-bytes".to_vec(), VBA);

    let mut doc = office_core::read(&pkg.to_bytes().unwrap(), None).unwrap();
    edit(&mut doc);
    let out = Package::read(&office_core::write(&doc, kind).unwrap()).unwrap();
    assert_ne!(out.part(&main).unwrap(), bytes, "the edit didn't reach the main part");
    assert_eq!(out.part(&vba).unwrap(), b"vba-bytes");
    assert_eq!(out.content_type(&vba), Some(VBA));
    out
}

#[test]
fn an_edited_file_keeps_its_own_type() {
    let word = |d: &mut Document| {
        let Body::Flow { blocks } = &mut d.body else { panic!("word") };
        blocks.push(Block::Paragraph(Paragraph::text("Edited")));
    };
    let slides = |d: &mut Document| {
        let Body::Slides { slides, .. } = &mut d.body else { panic!("slides") };
        slides.push(Slide::default());
    };
    let sheets = |d: &mut Document| {
        let Body::Workbook { sheets } = &mut d.body else { panic!("workbook") };
        sheets[0].name = "Renamed".into();
    };
    type Edit<'a> = &'a dyn Fn(&mut Document);
    let kinds: [(Kind, &[&str], Edit); 3] = [
        (
            Kind::Word,
            &[
                "application/vnd.ms-word.document.macroEnabled.main+xml",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml",
                "application/vnd.ms-word.template.macroEnabledTemplate.main+xml",
            ],
            &word,
        ),
        (
            Kind::Slides,
            &[
                "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml",
                "application/vnd.openxmlformats-officedocument.presentationml.template.main+xml",
                "application/vnd.ms-powerpoint.template.macroEnabled.main+xml",
                "application/vnd.openxmlformats-officedocument.presentationml.slideshow.main+xml",
                "application/vnd.ms-powerpoint.slideshow.macroEnabled.main+xml",
            ],
            &slides,
        ),
        (
            Kind::Sheets,
            &[
                "application/vnd.ms-excel.sheet.macroEnabled.main+xml",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.template.main+xml",
                "application/vnd.ms-excel.template.macroEnabled.main+xml",
            ],
            &sheets,
        ),
    ];
    for (kind, types, edit) in kinds {
        for media in types {
            let out = edited(kind, media, edit);
            assert_eq!(out.content_type(&out.main_part().unwrap()), Some(*media));
        }
    }
}
