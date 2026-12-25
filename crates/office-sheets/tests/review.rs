use office_core::model::{Body, Origin, Value};
use office_core::xml::{self, ns};
use office_core::{Document, Kind};
use office_sheets::{
    eval::{self, Values, V},
    formula, numfmt, DateSystem,
};
#[test]
fn excel_column_width_retains_metadata() {
    let mut d = Document::new(Kind::Sheets);
    if let Body::Workbook { sheets } = &mut d.body {
        sheets[0].origin=Origin::new(xml::parse_element(&format!(r#"<worksheet xmlns="{}"><cols><col min="1" max="3" width="8" hidden="1" style="2" outlineLevel="1"/></cols><sheetData/></worksheet>"#,ns::X)).unwrap());
    }
    office_sheets::set_column_width(&mut d, 0, 1, Some(20.));
    let Body::Workbook { sheets } = &d.body else { unreachable!() };
    let col = sheets[0]
        .origin
        .get()
        .unwrap()
        .child(ns::X, "cols")
        .unwrap()
        .children_named(ns::X, "col")
        .find(|x| x.attr("min") == Some("2"))
        .unwrap();
    assert_eq!((col.attr("hidden"), col.attr("style"), col.attr("outlineLevel")), (Some("1"), Some("2"), Some("1")));
}

#[test]
fn excel_sum_overflow_is_error() {
    for f in ["SUM(9E307,9E307)", "PRODUCT(9E307,2)", "AVERAGE(9E307,9E307)", "1E999"] {
        assert_eq!(eval::eval(&formula::parse(f).unwrap(), &mut Values::default()), V::Err("#NUM!"));
    }
    // Text that only Rust reads as a number isn't one to Excel.
    assert_eq!(eval::eval(&formula::parse("VALUE(\"inf\")").unwrap(), &mut Values::default()), V::Err("#VALUE!"));
    for n in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        assert_eq!(numfmt::general(n), "#NUM!");
        assert_eq!(numfmt::format(&Value::Number(n), "0.00", DateSystem::From1900).text, "#NUM!");
    }
}

#[test]
fn excel_defined_name_cycle() {
    let mut b = Values::default();
    b.names.insert("Loop".into(), formula::parse("Loop").unwrap());
    assert_eq!(eval::eval(&formula::parse("Loop").unwrap(), &mut b), V::Err("#REF!"));
    b.names.insert("Loop".into(), formula::parse("Other").unwrap());
    b.names.insert("Other".into(), formula::parse("loop").unwrap());
    assert_eq!(eval::eval(&formula::parse("Loop").unwrap(), &mut b), V::Err("#REF!"));
    b.names.clear();
    for i in 0..1000 {
        b.names.insert(format!("Name_{i}"), formula::parse(&format!("Name_{}", i + 1)).unwrap());
    }
    assert_eq!(eval::eval(&formula::parse("Name_0").unwrap(), &mut b), V::Err("#REF!"));
    assert_eq!(eval::eval(&formula::parse("1+2").unwrap(), &mut b), V::Num(3.));
}
#[test]
fn excel_wildcard_adversarial() {
    let f = format!("SEARCH(\"{}b\",\"{}\")", "*a".repeat(28), "a".repeat(56));
    assert_eq!(eval::eval(&formula::parse(&f).unwrap(), &mut Values::default()), V::Err("#VALUE!"));
}
