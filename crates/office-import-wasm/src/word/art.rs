//! Shapes with the properties old Office files give them, as Word has them now.

use office_legacy::color::DEFAULT_SCHEME;
use office_legacy::geometry::{geometry, is_line, warp};
use office_legacy::paint::{self, Pictures};
use office_legacy::shape::{prop, Props};

use super::model::*;

/// A shape of this kind and size. It has text only if it's WordArt: a text box's is up to the caller.
pub fn shape(
    kind: u16,
    props: &Props,
    rotation: f64,
    flip: (bool, bool),
    (width, height): (i64, i64),
    pictures: &mut dyn Pictures,
) -> Shape {
    let mut out = Shape { rotation, flip, geometry: geometry(kind, props, width as f64, height as f64), ..Shape::default() };
    paint::body_attrs(&mut out.body, props, true);
    out.body = out.body.trim().to_string();
    if let Some(words) = props.text(prop::ART_TEXT).filter(|_| (24..=31).contains(&kind) || (136..=175).contains(&kind)) {
        word_art(&mut out, kind, props, &words, height);
        return out;
    }
    if !is_line(kind) {
        paint::write_fill(&mut out.look, props, &DEFAULT_SCHEME, pictures);
    }
    paint::write_line(&mut out.look, "ln", props, &DEFAULT_SCHEME, pictures);
    paint::write_shadow(&mut out.look, props, &DEFAULT_SCHEME);
    // The shape grows with its text.
    if props.flag(prop::TEXT_FLAGS, 0x2) == Some(true) {
        out.body_inner.push_str("<a:spAutoFit/>");
    }
    out
}

/// WordArt: letters as large as the shape, in its fill's color.
fn word_art(out: &mut Shape, kind: u16, props: &Props, words: &str, height: i64) {
    out.geometry = "<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>".into();
    out.look = "<a:noFill/><a:ln><a:noFill/></a:ln>".into();
    out.body = "wrap=\"none\" lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\" anchor=\"ctr\"".into();
    out.body_inner = format!("<a:prstTxWarp prst=\"{}\"><a:avLst/></a:prstTxWarp>", warp(kind));
    let [r, g, b] = paint::color(props, &DEFAULT_SCHEME, props.get(prop::FILL_COLOR).unwrap_or(0xFF_FFFF), 0)
        .map_or([128; 3], |c| c.rgb(&DEFAULT_SCHEME));
    let lines: Vec<&str> = words.split(['\r', '\n', '\u{B}']).filter(|l| !l.is_empty()).collect();
    let size = (height as f64 / 12_700.0 / lines.len().max(1) as f64 / 1.2 * 2.0).clamp(2.0, 1000.0) as u16;
    let chars = Chars {
        font: props.text(prop::ART_FONT),
        size: Some(size),
        color: Some(Ink::Rgb(r, g, b)),
        bold: props.flag(prop::ART_FLAGS, 0x20),
        italic: props.flag(prop::ART_FLAGS, 0x10),
        ..Chars::default()
    };
    let para = Para { align: Some("center"), before: Some(0), after: Some(0), first: Some(0), left: Some(0), ..Para::default() };
    let block = |l: &&str| {
        Block::Paragraph(Paragraph {
            para: para.clone(),
            mark: chars.clone(),
            content: vec![Inline::Text(chars.clone(), l.to_string())],
            section: None,
        })
    };
    out.text = Some(lines.iter().map(block).collect());
}
