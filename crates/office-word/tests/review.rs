use office_core::model::{Body, Origin, ParaProps, RunProps};
use office_core::opc::Package;
use office_core::xml::{self, ns};
use office_core::{Compiler, Document, Kind};
use office_word::styles::Styles;
fn word_styles(s: &str) -> Styles {
    Styles::parse(&xml::parse(format!("<w:styles xmlns:w=\"{}\">{s}</w:styles>", ns::W).as_bytes()).unwrap())
}

#[test]
fn word_chain_toggles() {
    let s = word_styles(
        r#"<w:style w:styleId="Base"><w:rPr><w:b/></w:rPr></w:style><w:style w:styleId="Derived"><w:basedOn w:val="Base"/><w:rPr><w:b/></w:rPr></w:style>"#,
    );
    assert_eq!(
        s.resolve_run(&ParaProps { style: Some("Derived".into()), ..Default::default() }, &RunProps::default(), None).bold,
        Some(false)
    );
}

#[test]
fn word_deleted_merged_row_shrinks_span() {
    let c = Compiler::new().with_layer(office_word::Words);
    let mut d = c.read(&office_core::write(&Document::new(Kind::Word), Kind::Word).unwrap(), Some("x.docx")).unwrap();
    let cell = |s| office_core::model::Cell::text(s);
    let mut owner = cell("owner");
    owner.row_span = 3;
    let mut covered1 = cell("");
    covered1.covered = true;
    let mut covered2 = cell("");
    covered2.covered = true;
    let row = |cells| office_core::model::Row { cells, ..Default::default() };
    let mut deleted = row(vec![covered1]);
    deleted.origin = Origin::new(
        xml::parse_element(&format!(r#"<w:tr xmlns:w="{}"><w:trPr><w:del w:id="1" w:author="A"/></w:trPr></w:tr>"#, ns::W)).unwrap(),
    );
    let t = office_core::model::Table {
        columns: vec![office_core::units::Emu(1000)],
        rows: vec![row(vec![owner]), deleted, row(vec![covered2]), row(vec![cell("independent")])],
        ..Default::default()
    };
    if let Body::Flow { blocks } = &mut d.body {
        *blocks = vec![office_core::model::Block::Table(t)]
    }
    office_word::accept_all(&mut d).unwrap();
    let Body::Flow { blocks } = &d.body else { unreachable!() };
    let office_core::model::Block::Table(t) = &blocks[0] else { unreachable!() };
    assert_eq!(t.rows[0].cells[0].row_span, 2);
}

#[test]
fn word_all_style_toggles_and_direct_formatting() {
    use office_core::model::Strike;
    for property in ["b", "i", "caps", "smallCaps", "strike", "dstrike"] {
        let styles = word_styles(&format!(
            r#"<w:style w:styleId="Base"><w:rPr><w:{property}/></w:rPr></w:style><w:style w:styleId="Derived"><w:basedOn w:val="Base"/><w:rPr><w:{property}/></w:rPr></w:style><w:style w:styleId="NoToggle"><w:basedOn w:val="Base"/><w:rPr><w:{property} w:val="0"/></w:rPr></w:style>"#
        ));
        let resolved =
            |name: &str| styles.resolve_run(&ParaProps { style: Some(name.into()), ..Default::default() }, &RunProps::default(), None);
        let on = resolved("Base");
        let off = resolved("Derived");
        // (Turned off over a style that's on, it's off: Word's own PDF of a World Bank contract shows so.)
        let none = resolved("NoToggle");
        match property {
            "b" => assert_eq!((on.bold, off.bold, none.bold), (Some(true), Some(false), Some(false))),
            "i" => assert_eq!((on.italic, off.italic, none.italic), (Some(true), Some(false), Some(false))),
            "caps" => assert_eq!((on.caps, off.caps, none.caps), (Some(true), Some(false), Some(false))),
            "smallCaps" => assert_eq!((on.small_caps, off.small_caps, none.small_caps), (Some(true), Some(false), Some(false))),
            "strike" => assert_eq!((on.strike, off.strike, none.strike), (Some(Strike::Single), Some(Strike::None), Some(Strike::None))),
            _ => assert_eq!((on.strike, off.strike, none.strike), (Some(Strike::Double), Some(Strike::None), Some(Strike::None))),
        }
        let direct = RunProps {
            bold: Some(true),
            italic: Some(true),
            caps: Some(true),
            small_caps: Some(true),
            strike: Some(Strike::Double),
            ..Default::default()
        };
        let r = styles.resolve_run(&ParaProps { style: Some("Derived".into()), ..Default::default() }, &direct, None);
        assert_eq!(
            (r.bold, r.italic, r.caps, r.small_caps, r.strike),
            (Some(true), Some(true), Some(true), Some(true), Some(Strike::Double))
        );
    }
}

#[test]
fn word_extended_toggles_stay_in_word_layer() {
    let props = "<w:outline/><w:shadow/><w:emboss/><w:imprint/><w:vanish/>";
    let styles = word_styles(&format!(
        r#"<w:style w:styleId="Base"><w:rPr>{props}</w:rPr></w:style><w:style w:styleId="Derived"><w:basedOn w:val="Base"/><w:rPr>{props}</w:rPr></w:style>"#
    ));
    let para = |name: &str| ParaProps { style: Some(name.into()), ..Default::default() };
    let run = RunProps::default();
    let get = |p: &ParaProps, direct| styles.resolve_run_with_toggles(p, &run, direct, None).toggles;
    let on = get(&para("Base"), None);
    let off = get(&para("Derived"), None);
    assert_eq!((on.outline, on.shadow, on.emboss, on.imprint, on.vanish), (Some(true), Some(true), Some(true), Some(true), Some(true)));
    assert_eq!(
        (off.outline, off.shadow, off.emboss, off.imprint, off.vanish),
        (Some(false), Some(false), Some(false), Some(false), Some(false))
    );
    let direct = xml::parse_element(&format!(r#"<w:rPr xmlns:w="{}">{props}</w:rPr>"#, ns::W)).unwrap();
    assert_eq!(get(&para("Derived"), Some(&direct)), on);
}

#[test]
fn word_accept_and_reject_all_table_property_kinds() {
    let source = format!(
        r#"<w:document xmlns:w="{}"><w:body><w:tbl><w:tblPr><w:tblW w:w="9000" w:type="dxa"/><w:tblPrChange w:id="1"><w:tblPr><w:tblW w:w="4000" w:type="dxa"/></w:tblPr></w:tblPrChange></w:tblPr><w:tblGrid><w:gridCol w:w="9000"/></w:tblGrid><w:tr><w:trPr><w:trHeight w:val="800"/><w:trPrChange w:id="2"><w:trPr><w:trHeight w:val="400"/><w:tblHeader/></w:trPr></w:trPrChange></w:trPr><w:tc><w:tcPr><w:shd w:fill="FF0000"/><w:tcPrChange w:id="3"><w:tcPr><w:shd w:fill="0000FF"/></w:tcPr></w:tcPrChange></w:tcPr><w:p/></w:tc></w:tr></w:tbl><w:sectPr/></w:body></w:document>"#,
        ns::W
    );
    for accept in [false, true] {
        let mut pkg = Package::read(&office_core::write(&Document::new(Kind::Word), Kind::Word).unwrap()).unwrap();
        pkg.replace("word/document.xml", source.as_bytes().to_vec()).unwrap();
        let c = Compiler::new().with_layer(office_word::Words);
        let mut d = c.read(&pkg.to_bytes().unwrap(), Some("x.docx")).unwrap();
        assert_eq!(office_word::revisions(&d).len(), 3);
        if accept {
            office_word::accept_all(&mut d).unwrap();
        } else {
            office_word::reject_all(&mut d).unwrap();
        }
        assert!(office_word::revisions(&d).is_empty());
        let out = Package::read(&c.write(&d, Kind::Word).unwrap()).unwrap();
        let x = out.xml("word/document.xml").unwrap();
        for tag in ["tblPrChange", "trPrChange", "tcPrChange"] {
            assert!(x.root.descendant(ns::W, tag).is_none());
        }
        assert_eq!(x.root.descendant(ns::W, "tblW").unwrap().attr_ns(ns::W, "w"), Some(if accept { "9000" } else { "4000" }));
        assert_eq!(x.root.descendant(ns::W, "trHeight").unwrap().attr_ns(ns::W, "val"), Some(if accept { "800" } else { "400" }));
        assert_eq!(x.root.descendant(ns::W, "shd").unwrap().attr_ns(ns::W, "fill"), Some(if accept { "FF0000" } else { "0000FF" }));
        assert_eq!(x.root.descendant(ns::W, "tblHeader").is_some(), !accept);
    }
}
