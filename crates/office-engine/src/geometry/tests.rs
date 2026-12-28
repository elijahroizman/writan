use super::*;

fn near(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 0.011, "{actual} != {expected}");
}

// Validate the explicit absolute-command subset emitted here: lexical numbers,
// arities, flags, finite coordinates, two-decimal precision and a leading M.
fn validate(d: &str) -> Vec<(u8, Vec<f64>)> {
    assert!(!d.is_empty());
    let bytes = d.as_bytes();
    let mut at = 0;
    let mut commands = Vec::new();
    while at < bytes.len() {
        let cmd = bytes[at];
        at += 1;
        let arity = match cmd {
            b'M' | b'L' => 2,
            b'Q' => 4,
            b'C' => 6,
            b'A' => 7,
            b'Z' => 0,
            _ => panic!("invalid command in {d}"),
        };
        let mut args = Vec::new();
        for i in 0..arity {
            if i > 0 {
                assert_eq!(bytes.get(at), Some(&b','), "{d}");
                at += 1;
            }
            let start = at;
            if bytes.get(at) == Some(&b'-') {
                at += 1;
            }
            let digits = at;
            while bytes.get(at).is_some_and(u8::is_ascii_digit) {
                at += 1;
            }
            assert!(at > digits, "invalid number in {d}");
            if bytes.get(at) == Some(&b'.') {
                at += 1;
                let fraction = at;
                while bytes.get(at).is_some_and(u8::is_ascii_digit) {
                    at += 1;
                }
                assert!(at > fraction && at - fraction <= 2, "invalid precision in {d}");
            }
            let n: f64 = d[start..at].parse().unwrap();
            assert!(n.is_finite());
            args.push(n);
        }
        if cmd == b'A' {
            assert!(args[0] >= 0.0 && args[1] >= 0.0);
            assert!(matches!(args[3], 0.0 | 1.0) && matches!(args[4], 0.0 | 1.0));
        }
        commands.push((cmd, args));
    }
    assert_eq!(commands[0].0, b'M');
    commands
}

fn custom_xml(body: &str) -> Element {
    office_core::xml::parse_element(&format!("<a:custGeom xmlns:a=\"{}\">{body}</a:custGeom>", ns::A)).unwrap()
}

#[test]
fn custom_geometry_guides_spaces_beziers_and_paint() {
    let xml = custom_xml(
        r#"
      <a:avLst><a:gd name="adj" fmla="val 25000"/></a:avLst>
      <a:gdLst><a:gd name="inset" fmla="*/ w adj 100000"/></a:gdLst>
      <a:rect l="inset" t="t" r="r" b="b"/>
      <a:pathLst>
        <a:path w="100" h="100" fill="darkenLess" stroke="0" extrusionOk="false">
          <a:moveTo><a:pt x="0" y="0"/></a:moveTo>
          <a:quadBezTo><a:pt x="50" y="0"/><a:pt x="100" y="50"/></a:quadBezTo>
          <a:cubicBezTo><a:pt x="100" y="75"/><a:pt x="50" y="100"/><a:pt x="0" y="100"/></a:cubicBezTo>
          <a:close/>
        </a:path>
        <a:path fill="none" stroke="true">
          <a:moveTo><a:pt x="inset" y="0"/></a:moveTo>
          <a:lnTo><a:pt x="9525" y="9525"/></a:lnTo>
        </a:path>
      </a:pathLst>"#,
    );
    let g = custom(&xml, 200.0, 100.0).unwrap();
    assert_eq!(g.text_rect, (50.0, 0.0, 200.0, 100.0));
    assert_eq!(g.paths[0].d, "M0,0Q100,0,200,50C200,75,100,100,0,100Z");
    assert_eq!(g.paths[0].fill, PathFill::DarkenLess);
    assert!(!g.paths[0].stroke);
    assert_eq!(g.paths[1].d, "M50,0L1,1");
    assert_eq!(g.paths[1].fill, PathFill::None);
    assert!(g.paths[1].stroke);
    let def = Definition::from_xml(&xml).unwrap();
    assert!(!def.paths[0]._extrusion_ok);
    assert!(def.paths[1]._extrusion_ok);
    for path in g.paths {
        validate(&path.d);
    }
}

#[test]
fn all_formula_operators_and_builtins() {
    for (formula, expected) in [
        ("*/ 6 7 3", 14.0),
        ("+- 6 7 3", 10.0),
        ("+/ 6 7 2", 6.5),
        ("?: 1 2 3", 2.0),
        ("?: 0 2 3", 3.0),
        ("?: -1 2 3", 3.0),
        ("abs -2", 2.0),
        ("at2 0 1", 5_400_000.0),
        ("cat2 10 3 4", 6.0),
        ("cos 10 cd2", -10.0),
        ("max 2 3", 3.0),
        ("min 2 3", 2.0),
        ("mod 2 3 6", 7.0),
        ("pin 2 0 3", 2.0),
        ("pin 2 4 3", 3.0),
        ("pin 2 2.5 3", 2.5),
        ("sat2 10 3 4", 8.0),
        ("sin 10 cd4", 10.0),
        ("sqrt 9", 3.0),
        ("tan 10 cd8", 10.0),
        ("val 42", 42.0),
        ("*/ 2 3 0", 0.0),
        ("+/ 1 2 0", 0.0),
        ("sqrt -1", 0.0),
    ] {
        near(Formula::compile(formula, &[]).unwrap().evaluate(&[], 200.0, 100.0), expected);
    }
    for (name, expected) in [
        ("l", 0.0),
        ("t", 0.0),
        ("w", 200.0),
        ("r", 200.0),
        ("h", 100.0),
        ("b", 100.0),
        ("hc", 100.0),
        ("vc", 50.0),
        ("ss", 100.0),
        ("ls", 200.0),
        ("wd3", 200.0 / 3.0),
        ("wd32", 6.25),
        ("hd8", 12.5),
        ("ssd16", 6.25),
        ("cd2", 10_800_000.0),
        ("3cd4", 16_200_000.0),
        ("7cd8", 18_900_000.0),
    ] {
        near(Operand::compile(name, &[]).unwrap().value(&[], 200.0, 100.0), expected);
    }
}

#[test]
fn every_preset_evaluates_to_valid_paths() {
    let names: Vec<_> = preset_names().collect();
    assert_eq!(names.len(), 187);
    assert!(names.windows(2).all(|w| w[0] < w[1]));
    for name in names {
        for (w, h) in [(200.0, 100.0), (10.0, 300.0), (0.0, 100.0), (200.0, 0.0), (0.0, 0.0)] {
            let geometry = preset(name, w, h, &[]).unwrap_or_else(|| panic!("{name} at {w}x{h}"));
            assert!(!geometry.paths.is_empty(), "{name}");
            for path in geometry.paths {
                validate(&path.d);
            }
            let (l, t, r, b) = geometry.text_rect;
            assert!([l, t, r, b].iter().all(|n| n.is_finite()), "{name}");
        }
    }
}

#[test]
fn malformed_input_returns_none() {
    assert!(preset("unknown", 200.0, 100.0, &[]).is_none());
    assert!(preset("rect", -1.0, 100.0, &[]).is_none());
    assert!(preset("rect", f64::NAN, 100.0, &[]).is_none());
    assert!(preset("roundRect", 200.0, 100.0, &[("adj".into(), "oops 1".into())]).is_none());
    for body in [
        "<a:pathLst><a:path><a:moveTo><a:pt x=\"unknown\" y=\"0\"/></a:moveTo></a:path></a:pathLst>",
        "<a:gdLst><a:gd name=\"x\" fmla=\"val x\"/></a:gdLst><a:pathLst/>",
        "<a:pathLst><a:path><a:quadBezTo><a:pt x=\"0\" y=\"0\"/></a:quadBezTo></a:path></a:pathLst>",
        "<a:pathLst><a:path fill=\"invalid\"/></a:pathLst>",
    ] {
        assert!(custom(&custom_xml(body), 100.0, 100.0).is_none());
    }
    assert!(custom(&Element::new("", "custGeom"), 100.0, 100.0).is_none());
}

#[test]
fn presets_from_a_crlf_checkout_keep_their_names() {
    let crlf: &'static str = Box::leak(include_str!("presets.dat").replace('\n', "\r\n").into_boxed_str());
    let presets = read_table(crlf);
    assert_eq!(presets.len(), read_table(include_str!("presets.dat")).len());
    assert!(presets.iter().any(|p| p.name == "rect"));
    assert!(presets.iter().all(|p| !p.name.ends_with('\r')));
}

fn preset_xml(name: &str) -> Element {
    Element::new(ns::A, "prstGeom").with_attr("", "prst", name)
}

/// Every handle of every shape goes where it's dragged, if it can: to where it is with other adjustments.
#[test]
fn handles_follow_the_pointer() {
    let mut count = 0;
    for name in preset_names() {
        let geometry = preset_xml(name);
        let (w, h) = (300.0, 200.0);
        let start = handles(&geometry, w, h);
        for (i, &(x, y)) in start.iter().enumerate() {
            count += 1;
            // Dragged to where it is, it stays, and so does the shape.
            let same = drag(&geometry, w, h, i, (x, y)).unwrap();
            let mut moved = geometry.clone();
            adjust(&mut moved, &same);
            let now = handles(&moved, w, h)[i];
            assert!((now.0 - x).hypot(now.1 - y) < 0.05, "{name} {i}: {now:?} for {x}, {y}");
            // Towards the middle, it gets as near as anywhere it's let be.
            let to = (x + (w / 2.0 - x) * 0.1, y + (h / 2.0 - y) * 0.1);
            let values = drag(&geometry, w, h, i, to).unwrap();
            adjust(&mut moved, &values);
            let now = handles(&moved, w, h)[i];
            let far = |p: (f64, f64)| (p.0 - to.0).hypot(p.1 - to.1);
            assert!(far(now) <= far((x, y)) + 0.05, "{name} {i}: {now:?} is further from {to:?} than {x}, {y}");
            assert!(of(&moved, w, h).is_some(), "{name} {i}");
        }
    }
    assert_eq!(count, 243);
}

#[test]
fn a_handle_stops_at_its_limits_and_a_callout_goes_anywhere() {
    let arrow = drag(&preset_xml("rightArrow"), 200.0, 100.0, 1, (-500.0, 0.0)).unwrap();
    assert_eq!(arrow, [("adj1".to_string(), 50000.0), ("adj2".to_string(), 200000.0)]);
    let corner = drag(&preset_xml("roundRect"), 200.0, 100.0, 0, (20.0, 0.0)).unwrap();
    assert_eq!(corner, [("adj".to_string(), 20000.0)]);
    let mut callout = preset_xml("wedgeRectCallout");
    let values = drag(&callout, 200.0, 100.0, 0, (-321.0, 456.0)).unwrap();
    adjust(&mut callout, &values);
    let at = handles(&callout, 200.0, 100.0)[0];
    assert!((at.0 + 321.0).abs() < 0.01 && (at.1 - 456.0).abs() < 0.01, "{at:?}");
}

#[test]
fn a_shape_of_its_own_can_have_handles() {
    let mut shape = custom_xml(
        r#"<a:avLst><a:gd name="adj" fmla="val 25000"/></a:avLst>
        <a:gdLst><a:gd name="x1" fmla="*/ w adj 100000"/></a:gdLst>
        <a:ahLst><a:ahXY gdRefX="adj" minX="0" maxX="50000"><a:pos x="x1" y="t"/></a:ahXY><a:ahXY><a:pos x="r" y="b"/></a:ahXY></a:ahLst>
        <a:rect l="l" t="t" r="r" b="b"/>
        <a:pathLst><a:path><a:moveTo><a:pt x="x1" y="t"/></a:moveTo><a:lnTo><a:pt x="r" y="b"/></a:lnTo></a:path></a:pathLst>"#,
    );
    assert_eq!(handles(&shape, 100.0, 100.0), [(25.0, 0.0)]);
    let values = drag(&shape, 100.0, 100.0, 0, (90.0, 40.0)).unwrap();
    adjust(&mut shape, &values);
    assert_eq!(handles(&shape, 100.0, 100.0), [(50.0, 0.0)]);
    assert!(of(&shape, 100.0, 100.0).unwrap().paths[0].d.starts_with("M50,0"));
    // Without a least and a most, it goes anywhere.
    let handle = shape.child_mut(ns::A, "ahLst").unwrap().elements_mut().next().unwrap();
    handle.attrs.retain(|a| a.local.starts_with("gdRef"));
    let values = drag(&shape, 100.0, 100.0, 0, (-90.0, 40.0)).unwrap();
    assert_eq!(values, [("adj".to_string(), -90_000.0)]);
}
