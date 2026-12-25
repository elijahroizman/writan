//! How drawings look: gradients, picture fills, shadows, WordArt and text that runs down the page.

use office_engine::display::Layer;
use office_engine::measure::FixedMeasurer;

use super::drawing_tests::{anchored, at, boxed, doc, drawn_text, para, shape, OVER, PICTURE};
use super::*;

/// What a shape draws, 200 by 100 pixels big.
fn drawn(graphic: &str) -> (WordView, Vec<Item>) {
    let source = anchored(OVER, &at(("page", 100), ("page", 200)), (200, 100), graphic) + "<w:p/>";
    drawn_from(&source)
}

fn drawn_from(source: &str) -> (WordView, Vec<Item>) {
    let mut v = WordView::open(&doc(source, "<w:p/>")).unwrap();
    let items = v.paint(&mut FixedMeasurer::default(), 0).items;
    (v, items)
}

/// Every layer drawn, at any depth, from the back.
fn layers(items: &[Item]) -> Vec<&Layer> {
    items
        .iter()
        .flat_map(|i| match i {
            Item::Layer(l) => [vec![&**l], layers(&l.items)].concat(),
            Item::Group { items, .. } => layers(items),
            _ => Vec::new(),
        })
        .collect()
}

/// How far what's in a layer is moved: by its own place in it, the layer's, and that one's matrix.
fn moved(l: &Layer) -> (f64, f64) {
    let (x, y) = if let Some(Item::Path { x, y, .. }) = l.items.first() { (*x, *y) } else { (0.0, 0.0) };
    l.m.map_or((l.x + x, l.y + y), |m| (l.x + x + m[4], l.y + y + m[5]))
}

fn fills(items: &[Item]) -> Vec<String> {
    let of = |i: &Item| match i {
        Item::Rect { fill, .. } => fill.iter().cloned().collect(),
        Item::Group { items, .. } => fills(items),
        Item::Layer(l) => fills(&l.items),
        _ => Vec::new(),
    };
    items.iter().flat_map(of).collect()
}

/// Checks gradients' stops against the ones they were made with: between two there are more, as colors don't
/// go in a straight line.
fn assert_stops(got: &[String], want: &[&str]) {
    let parts = |css: &str| css.trim_end_matches(')').split(',').map(str::to_string).collect::<Vec<_>>();
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (got, want) in got.iter().zip(want) {
        let (g, w) = (parts(got), parts(want));
        assert!(w.iter().all(|s| g.contains(s)) && g[..2] == w[..2] && g.last() == w.last(), "{got} isn't {want}");
    }
}

fn gradient(rest: &str) -> String {
    let stop = |at: u32, c: &str| format!(r#"<a:gs pos="{at}"><a:srgbClr val="{c}"/></a:gs>"#);
    format!(
        r#"<a:prstGeom prst="rect"/><a:gradFill rotWithShape="1"><a:gsLst>{}{}</a:gsLst>{rest}</a:gradFill>"#,
        stop(0, "FF0000"),
        stop(100_000, "0000FF")
    )
}

const SHADOW: &str =
    r#"<a:effectLst><a:outerShdw dist="95250" dir="0" algn="ctr" rotWithShape="0"><a:srgbClr val="808080"/></a:outerShdw></a:effectLst>"#;

fn word_art(size: (f64, f64), attrs: &str, inner: &str, text: &str) -> String {
    format!(
        r##"<w:p><w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:shape type="#_x0000_t136" style="position:absolute;width:{}pt;height:{}pt" {attrs}>{inner}<v:textpath style="font-family:Arial" string="{text}"/></v:shape></w:pict></w:r></w:p><w:p/>"##,
        size.0 * 0.75,
        size.1 * 0.75
    )
}
