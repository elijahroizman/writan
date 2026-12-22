//! Layout with the math font Writan ships: equations stack, grow and line up as TeX's do.

use office_math::node::Math;
use office_math::{layout, render, tex, Layout, OmmlTarget, Prim};

fn font() {
    office_math::set_font(include_bytes!("../../../src/engine/fonts/math/latinmodern-math.otf").to_vec());
}

fn lay(src: &str, display: bool) -> Layout {
    font();
    let m: Math = tex::parse(src, display).unwrap_or_else(|e| panic!("{src}: {e}"));
    layout(&m, 20.0).unwrap()
}

fn glyphs(l: &Layout) -> usize {
    l.prims.iter().filter(|p| matches!(p, Prim::Glyph { .. })).count()
}

#[test]
fn a_fraction_stacks_around_the_axis() {
    let x = lay("x", false);
    let f = lay(r"\frac{a}{b}", false);
    assert!(f.ascent > x.ascent, "numerator above the line");
    assert!(f.descent > x.descent, "denominator below it");
    assert!(f.prims.iter().any(|p| matches!(p, Prim::Rect { .. })), "a fraction bar");
    // Display style makes it bigger.
    let d = lay(r"\frac{a}{b}", true);
    assert!(d.ascent + d.descent > f.ascent + f.descent);
}

#[test]
fn display_limits_go_above_and_below_and_inline_ones_beside() {
    let inline = lay(r"\sum_{i=1}^{n} i", false);
    let display = lay(r"\sum_{i=1}^{n} i", true);
    assert!(display.ascent + display.descent > 1.5 * (inline.ascent + inline.descent));
    assert!(display.width < inline.width + 10.0);
    // \limits forces them above and below in text style too.
    let forced = lay(r"\sum\limits_{i=1}^{n} i", false);
    assert!(forced.ascent > inline.ascent);
}

#[test]
fn fences_grow_with_what_they_hold() {
    let small = lay(r"\left( x \right)", false);
    let tall = lay(r"\left( \frac{\frac{a}{b}}{\frac{c}{d}} \right)", false);
    assert!(tall.ascent + tall.descent > 1.5 * (small.ascent + small.descent));
    // \big and friends are fixed sizes, each bigger than the last.
    let sizes: Vec<f64> = ["\\big(", "\\Big(", "\\bigg(", "\\Bigg("].iter().map(|s| lay(s, false)).map(|l| l.ascent + l.descent).collect();
    assert!(sizes.windows(2).all(|w| w[1] > w[0]), "{sizes:?}");
}

#[test]
fn a_root_covers_its_body() {
    let r = lay(r"\sqrt{x^2+y^2}", false);
    let body = lay("x^2+y^2", false);
    assert!(r.width > body.width);
    assert!(r.ascent > body.ascent, "the rule is above the body");
    let nth = lay(r"\sqrt[3]{x}", false);
    assert!(glyphs(&nth) >= 3, "surd, index and body");
}

#[test]
fn matrices_and_environments_lay_out_in_rows() {
    let one = lay(r"\begin{pmatrix} a \end{pmatrix}", true);
    let three = lay(r"\begin{pmatrix} a \\ b \\ c \end{pmatrix}", true);
    assert!(three.ascent + three.descent > 2.0 * (one.ascent + one.descent));
    let aligned = lay(r"\begin{aligned} a &= b \\ c &= d \end{aligned}", true);
    assert_eq!(glyphs(&aligned), 6);
    let cases = lay(r"f(x) = \begin{cases} 1 & x > 0 \\ 0 & \text{otherwise} \end{cases}", true);
    assert!(cases.width > lay("f(x) = 1", true).width);
}

#[test]
fn colours_and_text_are_kept() {
    // \color switches colour for the rest of its group.
    let l = lay(r"{\color{red} x} + \text{if } y", false);
    assert!(l.prims.iter().any(|p| matches!(p, Prim::Glyph { color: Some(0xFF0000), .. })));
    let paths = render::paths(&l);
    assert!(paths.iter().any(|(c, _)| *c == Some(0xFF0000)) && paths.iter().any(|(c, _)| c.is_none()));
}

#[test]
fn macros_and_packages_read() {
    for src in [
        r"\newcommand{\R}{\mathbb{R}} f\colon \R \to \R",
        r"\def\half{\frac12} \half + \half",
        r"\ce{H2O + CO2 -> H2CO3}",
        r"\braket{\psi|\phi}",
        r"\cancel{x} \bcancel{y} \cancelto{0}{t}",
        r"\xrightarrow[below]{above}",
        r"\boxed{E=mc^2} \bbox[yellow,5px]{x}",
        r"\overbrace{a+b}^{n} \underbrace{c+d}_{m}",
        r"\unicode{x263A} \verb|a_b|",
        r"\begin{CD} A @>f>> B \\ @VgVV @VVhV \\ C @>>k> D \end{CD}",
        r"\begin{array}{c|c} 1 & 2 \\ \hline 3 & 4 \end{array}",
        r"\begin{array}{*{2}{c}} 1 & 2 \end{array}",
        r"\operatorname*{arg\,max}_x f(x)",
        r"\degree \celsius \upalpha \coloneqq",
        r"\begin{array}{cc} \rowcolor{yellow} a & b \end{array}",
    ] {
        let l = lay(src, true);
        assert!(glyphs(&l) > 0 && l.width > 0.0, "{src}");
    }
}

#[test]
fn errors_say_what_is_wrong_and_unknown_commands_show_in_red() {
    font();
    assert!(tex::parse(r"\frac{1}{2", false).unwrap_err().contains("brace"));
    assert!(tex::parse(r"\left( x", false).is_err());
    let l = lay(r"\nosuchcommand", false);
    assert!(l.prims.iter().all(|p| matches!(p, Prim::Glyph { color: Some(0xCC0000), .. })));
}

#[test]
fn layout_scales_linearly_with_size() {
    font();
    let m = tex::parse(r"\int_0^1 \frac{x^2}{\sqrt{1+x}}\,dx", true).unwrap();
    let a = layout(&m, 10.0).unwrap();
    let b = layout(&m, 40.0).unwrap();
    assert!((b.width - 4.0 * a.width).abs() < 1e-6);
    assert!((b.ascent - 4.0 * a.ascent).abs() < 1e-6);
}

#[test]
fn svg_holds_the_outlines_and_its_baseline() {
    let l = lay(r"x_1", false);
    let (svg, w, h, depth) = render::svg(&l, "currentColor", 1.0);
    assert!(svg.starts_with("<svg") && svg.contains(r#"fill="currentColor""#) && svg.contains(" d=\"M"));
    assert!(w > l.width && h > l.ascent + l.descent && depth > l.descent);
}

#[test]
fn tex_becomes_office_math_with_a_matching_fingerprint() {
    font();
    for target in [OmmlTarget::Word, OmmlTarget::Slides] {
        let o = office_math::tex_to_omml(r"x = \frac{-b \pm \sqrt{b^2-4ac}}{2a}", true, 12.0, 0x112233, target).unwrap();
        let el = office_core::xml::parse_element(&o.xml).unwrap();
        assert!(el.is(office_core::xml::ns::M, "oMathPara"));
        assert_eq!(office_core::xml::omml_text_fingerprint(&el), o.fingerprint);
        assert!(o.xml.contains("<m:f>") && o.xml.contains("<m:rad>"));
        // It reads back to the same layout.
        let back = office_math::omml::read(&el).unwrap();
        assert!(layout(&back, 20.0).is_some());
    }
    assert!(office_math::tex_to_omml("  ", false, 12.0, 0, OmmlTarget::Word).is_err());
}

#[test]
fn word_equations_read_back_as_tex() {
    let m = "http://schemas.openxmlformats.org/officeDocument/2006/math";
    let xml = format!(
        r#"<m:oMath xmlns:m="{m}"><m:nary><m:naryPr><m:chr m:val="∑"/></m:naryPr><m:sub><m:r><m:t>i=1</m:t></m:r></m:sub><m:sup><m:r><m:t>n</m:t></m:r></m:sup><m:e><m:sSup><m:e><m:r><m:t>i</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup></m:e></m:nary></m:oMath>"#
    );
    let el = office_core::xml::parse_element(&xml).unwrap();
    let tex_src = office_math::omml::to_tex(&office_math::omml::read(&el).unwrap());
    assert!(tex_src.contains(r"\sum") && tex_src.contains("i^2"), "{tex_src}");
    // And that TeX reads as math again.
    assert!(tex::parse(&tex_src, false).is_ok());
}

#[test]
fn a_macro_can_be_an_unbraced_argument() {
    use office_math::node::Node;
    font();
    let m = tex::parse(r"\newcommand{\foo}{z}\sqrt\foo", false).unwrap();
    assert!(matches!(&m.root, Node::Root { body, .. } if body.text() == "z"), "{:?}", m.root);
    // A script takes the first token of the expansion, as TeX's ^ does.
    let m = tex::parse(r"\newcommand{\foo}{ab}x^\foo", false).unwrap();
    assert!(
        matches!(&m.root, Node::Row(v) if matches!(&v[0], Node::Scripts { sup: Some(s), .. } if s.text() == "a") && v[1].text() == "b"),
        "{:?}",
        m.root
    );
    // A macro that reads itself as its argument is an error, not a crash. (Debug builds use
    // more stack than the app's release build, so this runs with room to spare.)
    let deep = std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(|| {
            let nested = format!("{}x{}", r"\sqrt{".repeat(300), "}".repeat(300));
            [r"\def\x{\sqrt\x}\sqrt\x".to_string(), "{".repeat(1000), nested].map(|src| tex::parse(&src, false).is_err())
        })
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(deep, [true, true, true]);
    // A macro is a whole argument, as in TeX.
    let m = tex::parse(r"\newcommand{\foo}{ab}\frac\foo2", false).unwrap();
    assert!(matches!(&m.root, Node::Frac { num, den, .. } if num.text() == "ab" && den.text() == "2"), "{:?}", m.root);
    // One token per argument: \frac12 is a half, and a digit keeps the alphabet in force.
    let m = tex::parse(r"\mathbf{\sqrt2}", false).unwrap();
    assert!(
        matches!(&m.root, Node::Root { body, .. } if matches!(&**body, Node::Tok(t) if t.variant == office_math::node::Variant::Bold)),
        "{:?}",
        m.root
    );
    let m = tex::parse(r"\frac12", false).unwrap();
    assert!(matches!(&m.root, Node::Frac { num, den, .. } if num.text() == "1" && den.text() == "2"));
}

#[test]
fn a_coloured_box_is_painted_under_its_content() {
    let l = lay(r"x+\colorbox{red}{y}", false);
    let colors: Vec<Option<u32>> = render::paths(&l).into_iter().map(|(c, _)| c).collect();
    // x+ in the text colour, the red box, then y on top of it.
    assert_eq!(colors, [None, Some(0xFF0000), None]);
}

#[test]
fn black_inside_a_coloured_equation_stays_black_in_word() {
    font();
    let o = office_math::tex_to_omml(r"\textcolor{black}{x}+y", false, 12.0, 0xFF0000, OmmlTarget::Word).unwrap();
    assert!(o.xml.contains(r#"<w:color w:val="000000"/>"#) && o.xml.contains(r#"<w:color w:val="FF0000"/>"#), "{}", o.xml);
}

#[test]
fn cached_paths_reuse_and_clear_cleanly() {
    font();
    let m = tex::parse(r"\sum_{i=1}^{n} \frac{80 + e^a}{b}", true).unwrap();
    let l = layout(&m, 100.0).unwrap();
    let key = office_math::hash_str("cache-test", 1);
    let a = office_math::cached_paths(key, 0.16, &l);
    let b = office_math::cached_paths(key, 0.16, &l);
    assert!(std::rc::Rc::ptr_eq(&a, &b));
    assert_eq!(a.as_ref(), render::paths_scaled(&l, 0.16).as_slice());
    office_math::clear_cache();
    let c = office_math::cached_paths(key, 0.16, &l);
    assert!(!std::rc::Rc::ptr_eq(&a, &c));
    assert_eq!(a.as_ref(), c.as_ref());
}

#[test]
fn named_and_hex_colors_resolve_from_sorted_table() {
    font();
    let l = lay(r"{\color{ForestGreen} a} + {\color{red} b} + {\color{#1E40AF} c} + {\color{#0F0} d}", false);
    let colors: Vec<Option<u32>> = render::paths(&l).into_iter().map(|(c, _)| c).collect();
    assert!(colors.contains(&Some(0x009B55)), "{colors:?}");
    assert!(colors.contains(&Some(0xFF0000)), "{colors:?}");
    assert!(colors.contains(&Some(0x1E40AF)), "{colors:?}");
    assert!(colors.contains(&Some(0x00FF00)), "{colors:?}");
}

#[test]
fn characters_the_font_lacks_are_drawn_another_way() {
    // A raised 2 is the font's own 2, smaller and higher.
    let (sq, x) = (lay("x\\text{²}", false), lay("x", false));
    assert_eq!(glyphs(&sq), 2);
    assert!(sq.ascent > x.ascent && sq.width > x.width);
    let zh = lay(r"\frac{\text{距离}}{t}", false);
    let text: Vec<(f64, char)> =
        zh.prims.iter().filter_map(|p| if let Prim::Text { x, ch, .. } = p { Some((*x, *ch)) } else { None }).collect();
    assert_eq!(text.iter().map(|t| t.1).collect::<String>(), "距离");
    assert!(text[1].0 - text[0].0 > 5.0, "side by side: {text:?}");
    let svg = render::svg(&zh, "#1E40AF", 0.0).0;
    assert!(svg.contains(">距</text>") && svg.ends_with("</svg>") && svg.matches("<path").count() == svg.matches("\"/>").count(), "{svg}");
}
