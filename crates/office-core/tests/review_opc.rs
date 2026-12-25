use office_core::{
    opc::{content_types::types, rels::kind, Package},
    xml::ns,
};

#[test]
fn property_date_qname_stays_bound_with_nonstandard_prefix() {
    let mut pkg = Package::new();
    let source = format!(r#"<cp:coreProperties xmlns:cp="{}" xmlns:dt="{}" xmlns:xsi="{}"/>"#, ns::CP, ns::DCTERMS, ns::XSI);
    pkg.put("docProps/core.xml", source.as_bytes().to_vec(), types::CORE_PROPERTIES);
    pkg.relate("", kind::CORE_PROPERTIES, "docProps/core.xml").unwrap();
    let props = office_core::opc::Properties { created: Some("2026-10-22T00:00:00Z".into()), ..Default::default() };
    props.write(&mut pkg).unwrap();
    let out = String::from_utf8(pkg.part("docProps/core.xml").unwrap().to_vec()).unwrap();
    assert!(!out.contains("dcterms:W3CDTF") || out.contains("xmlns:dcterms="));
}

#[test]
fn escaped_part_names_round_trip_through_relationships() {
    use office_core::opc::names::{relative, resolve};
    for part in ["word/media/my%20picture.png", "word/media/a%23b%3F.png", "word/media/100%25.png", "word/media/%D1%86.png"] {
        let target = relative("word/document.xml", part);
        assert_eq!(resolve("word/document.xml", &target), part);
        assert!(!target.contains("%2520"));
    }
}

#[test]
fn relationship_indexes_follow_direct_mutation() {
    let mut rels = office_core::opc::Relationships::default();
    let id = rels.link("https://example.org/first");
    assert_eq!(rels.link("https://example.org/first"), id);
    rels.0[0].id = "rId2".into();
    rels.0[0].target = "https://example.org/second".into();
    assert!(rels.get(&id).is_none());
    assert_eq!(rels.link("https://example.org/second"), "rId2");
    assert_eq!(rels.link("https://example.org/first"), "rId1");
    rels.0.retain(|r| r.id != "rId2");
    assert!(rels.get("rId2").is_none());
    assert_eq!(rels.add(kind::IMAGE, "image.png", false), "rId2");
}
