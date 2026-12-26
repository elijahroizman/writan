//! How sheets are printed (`style:master-page`), and how the window shows them (`settings.xml`).

use super::super::book::*;
use super::super::formula::prefix;
use super::formula::Names;
use super::{area_of, split_list};
use crate::odf::{color, points, Element, File, Node, Styles};

const PAGE: &str = "style:page-layout-properties";

/// A sheet's own settings and its page's.
pub fn read(s: &mut Sheet, table: &Element, file: &File, styles: &Styles, n: usize, names: &Names, book: &mut Book) {
    let own = |p: &str| table.attr("table:style-name").and_then(|n| styles.property("table", n, "style:table-properties", p));
    if own("table:display") == Some("false") {
        s.shown = Shown::Hidden;
    }
    s.view.right_to_left = own("style:writing-mode") == Some("rl-tb");
    s.tab = own("tableooo:tab-color").or(own("table:tab-color")).and_then(color).map(Color::Rgb);
    if table.attr("table:protected") == Some("true") {
        let options = table.child("loext:table-protection").or_else(|| table.child("table:table-protection"));
        let on = |a: &str, b: &str| options.and_then(|o| o.attr(a).or(o.attr(b))).map(|v| v == "true");
        let mut attrs = String::new();
        if on("loext:select-protected-cells", "table:select-protected-cells") == Some(false) {
            attrs.push_str(" selectLockedCells=\"1\"");
        }
        if on("loext:select-unprotected-cells", "table:select-unprotected-cells") == Some(false) {
            attrs.push_str(" selectUnlockedCells=\"1\"");
        }
        s.protection = Some(Protection { password: 0, objects: true, scenarios: true, attrs });
    }
    if let Some(ranges) = table.attr("table:print-ranges").filter(|r| !r.trim().is_empty()) {
        let fixed = |a: Area| {
            let end = |row: u32, col: u32| format!("${}${}", Column(col), row + 1);
            format!("{}{}:{}", prefix(None, &s.name, None), end(a.top, a.left), end(a.bottom, a.right))
        };
        let areas: Vec<String> = split_list(ranges).iter().filter_map(|r| area_of(r, names)).map(|(_, a)| fixed(a)).collect();
        if !areas.is_empty() {
            let formula = areas.join(",");
            book.names.push(Name { name: "_xlnm.Print_Area".into(), sheet: Some(n), formula, hidden: false, note: String::new() });
        }
    }

    let style = table.attr("table:style-name").map(|n| styles.chain("table", n)).unwrap_or_default();
    let master = style.iter().find_map(|s| s.attr("style:master-page-name")).unwrap_or("Default");
    let masters = file.styles.child("office:master-styles");
    let master = masters
        .and_then(|m| m.all("style:master-page").find(|p| p.attr("style:name") == Some(master)).or_else(|| m.child("style:master-page")));
    let Some(master) = master else { return };
    let layout = master.attr("style:page-layout-name").and_then(|n| {
        let holder = |p: &str| file.styles.child(p);
        [holder("office:automatic-styles"), holder("office:styles")]
            .into_iter()
            .flatten()
            .find_map(|l| l.all("style:page-layout").find(|p| p.attr("style:name") == Some(n)))
    });
    let (header, footer) = (shown(master.child("style:header")), shown(master.child("style:footer")));
    let p = &mut s.page;
    p.odd = [marked(header), marked(footer)];
    let two = |a: &str, b: &str| {
        let (a, b) = (shown(master.child(a)), shown(master.child(b)));
        (a.is_some() || b.is_some()).then(|| [marked(a), marked(b)])
    };
    p.even = two("style:header-left", "style:footer-left");
    p.start = two("style:header-first", "style:footer-first");
    let Some(layout) = layout else { return };
    let get = |name: &str| layout.child(PAGE).and_then(|l| l.attr(name));
    let inches = |name: &str| get(name).or_else(|| get("fo:margin")).and_then(points).map(|p| p / 72.0);
    for (at, name) in ["fo:margin-left", "fo:margin-right", "fo:margin-top", "fo:margin-bottom"].iter().enumerate() {
        p.margins[at] = inches(name).unwrap_or(p.margins[at]);
    }
    (p.margins[4], p.margins[5]) = (p.margins[2], p.margins[3]);
    // A header is inside the margin here, and in it in Excel.
    for (at, on, name, gap) in
        [(2, header.is_some(), "style:header-style", "fo:margin-bottom"), (3, footer.is_some(), "style:footer-style", "fo:margin-top")]
    {
        let look = layout.child(name).and_then(|s| s.child("style:header-footer-properties"));
        if let Some(look) = look.filter(|_| on) {
            let size = |n: &str| look.attr(n).and_then(points).unwrap_or(0.0) / 72.0;
            // Its height has the space below it in it.
            p.margins[at] += size("svg:height").max(size("fo:min-height")).max(size(gap));
        }
    }
    let size = |name: &str| get(name).and_then(points).unwrap_or(0.0);
    let (wide, tall) = (size("fo:page-width"), size("fo:page-height"));
    const PAPERS: [(u16, f64, f64); 9] = [
        (1, 612.0, 792.0),
        (5, 612.0, 1008.0),
        (9, 595.3, 841.9),
        (8, 841.9, 1190.6),
        (11, 419.5, 595.3),
        (13, 515.9, 728.5),
        (3, 792.0, 1224.0),
        (7, 522.0, 756.0),
        (66, 1190.6, 1683.8),
    ];
    let same = |a: f64, b: f64| (a - b).abs() < 4.0;
    p.paper = PAPERS.iter().find(|(_, w, h)| same(wide.min(tall), *w) && same(wide.max(tall), *h)).map(|p| p.0);
    p.landscape = Some(if wide > 0.0 { wide > tall } else { get("style:print-orientation") == Some("landscape") });
    let printed: Vec<&str> = get("style:print").unwrap_or("").split_whitespace().collect();
    (p.gridlines, p.headings) = (printed.contains(&"grid"), printed.contains(&"headers"));
    if printed.contains(&"annotations") {
        p.notes = 2;
    }
    p.center = match get("style:table-centering") {
        Some("both") => (true, true),
        Some("horizontal") => (true, false),
        Some("vertical") => (false, true),
        _ => (false, false),
    };
    p.across_first = get("style:print-page-order") == Some("ltr");
    p.first = get("style:first-page-number").and_then(|n| n.parse().ok()).filter(|n| *n > 0 && *n < 32_768);
    if let Some(scale) = get("style:scale-to").and_then(crate::odf::percent) {
        p.scale = scale.round().clamp(10.0, 400.0) as u16;
    }
    let number = |name: &str| get(name).and_then(|n| n.parse::<u16>().ok());
    if let Some(all) = number("style:scale-to-pages").filter(|n| *n > 0) {
        p.fit = Some((1, all));
    }
    let side = |name: &str| number(&format!("style:{name}")).or_else(|| number(&format!("loext:{name}")));
    if let (x @ Some(_), y) | (x, y @ Some(_)) = (side("scale-to-X"), side("scale-to-Y")) {
        p.fit = Some((x.unwrap_or(0), y.unwrap_or(0)));
    }
}

/// A header or footer that's on.
fn shown(e: Option<&Element>) -> Option<&Element> {
    e.filter(|e| e.attr("style:display") != Some("false"))
}

/// A header or footer as Excel has it: `&L`, `&C` and `&R` before each part's text.
fn marked(e: Option<&Element>) -> String {
    let Some(e) = e else { return String::new() };
    let mut out = String::new();
    let sides = [("style:region-left", "&L"), ("style:region-center", "&C"), ("style:region-right", "&R")];
    let mut any = false;
    for (name, mark) in sides {
        if let Some(text) = e.child(name).map(lines).filter(|t| !t.is_empty()) {
            out.push_str(mark);
            out.push_str(&text);
        }
        any |= e.child(name).is_some();
    }
    if !any {
        let text = lines(e);
        if !text.is_empty() {
            out = format!("&C{text}");
        }
    }
    out
}

fn lines(e: &Element) -> String {
    let list: Vec<String> = e
        .all("text:p")
        .map(|p| {
            let mut out = String::new();
            fields(p, &mut out, 0);
            out
        })
        .collect();
    list.join("\n").trim_end().to_string()
}

fn fields(e: &Element, out: &mut String, depth: usize) {
    for n in &e.children {
        match n {
            Node::Text(t) => {
                // A number right after a mark would be a font's size.
                if out.ends_with(['P', 'N', 'D', 'T', 'A', 'F']) && out.len() > 1 && t.starts_with(|c: char| c.is_ascii_digit()) {
                    out.push(' ');
                }
                out.push_str(&t.replace('&', "&&"));
            }
            Node::Element(c) => match c.name.as_str() {
                "text:page-number" => out.push_str("&P"),
                "text:page-count" => out.push_str("&N"),
                "text:date" => out.push_str("&D"),
                "text:time" => out.push_str("&T"),
                "text:sheet-name" => out.push_str("&A"),
                "text:file-name" | "text:title" => out.push_str("&F"),
                "text:s" => out.push(' '),
                "text:tab" => out.push('\t'),
                "text:line-break" => out.push('\n'),
                _ if depth < 32 => fields(c, out, depth + 1),
                _ => {}
            },
        }
    }
}

/// What the window showed: each sheet's cursor, frozen rows and zoom, and which was in front.
pub fn view(settings: &Element, sheets: &mut [Sheet], tables: &[&Element], book: &mut Book) {
    fn find<'a>(e: &'a Element, tag: &str, name: &str, depth: usize) -> Option<&'a Element> {
        e.elements().filter(|_| depth < 12).find_map(|c| {
            if c.name == tag && c.attr("config:name") == Some(name) {
                return Some(c);
            }
            find(c, tag, name, depth + 1)
        })
    }
    let Some(views) = find(settings, "config:config-item-map-indexed", "Views", 0).and_then(|v| v.child("config:config-item-map-entry"))
    else {
        return;
    };
    let item = |e: &Element, name: &str| e.all("config:config-item").find(|i| i.attr("config:name") == Some(name)).map(|i| i.text());
    let active = item(views, "ActiveTable").unwrap_or_default();
    let list = find(views, "config:config-item-map-named", "Tables", 0);
    for (n, (s, table)) in sheets.iter_mut().zip(tables).enumerate() {
        let name = table.attr("table:name").unwrap_or("");
        if name == active {
            book.active = n;
        }
        let Some(own) = list.and_then(|l| l.all("config:config-item-map-entry").find(|e| e.attr("config:name") == Some(name))) else {
            continue;
        };
        let number = |name: &str| item(own, name).and_then(|v| v.trim().parse::<u32>().ok());
        let v = &mut s.view;
        if let Some(zoom) = number("ZoomValue").filter(|z| (10..=400).contains(z)) {
            v.zoom = zoom as u16;
        }
        v.gridlines = item(own, "ShowGrid").or_else(|| item(views, "ShowGrid")).as_deref() != Some("false");
        v.headings = item(views, "HasColumnRowHeaders").as_deref() != Some("false");
        v.zeros = item(own, "ShowZeroValues").or_else(|| item(views, "ShowZeroValues")).as_deref() != Some("false");
        let (across, down) = (number("HorizontalSplitMode").unwrap_or(0), number("VerticalSplitMode").unwrap_or(0));
        let cell = |row: &str, col: &str| (number(row).unwrap_or(0).min(ROWS - 1), number(col).unwrap_or(0).min(COLS - 1));
        let (top, left) = cell("PositionBottom", "PositionRight");
        if across == 2 || down == 2 {
            let x = if across == 2 { number("HorizontalSplitPosition").unwrap_or(0).min(COLS - 1) } else { 0 };
            let y = if down == 2 { number("VerticalSplitPosition").unwrap_or(0).min(ROWS - 1) } else { 0 };
            v.pane = Some(Pane {
                x: x as f64,
                y: y as f64,
                // The part that moves starts after the one that doesn't.
                top: if y > 0 { top.max(y) } else { 0 },
                left: if x > 0 { left.max(x) } else { 0 },
                frozen: true,
                active: match (x > 0, y > 0) {
                    (true, true) => 0,
                    (true, false) => 1,
                    _ => 2,
                },
            });
        } else {
            (v.top, v.left) = (top, number("PositionLeft").unwrap_or(0).min(COLS - 1));
        }
        let (row, col) = cell("CursorPositionY", "CursorPositionX");
        let part = v.pane.as_ref().map_or(3, |p| p.active);
        v.selections.push((part, Area::cell(row, col), vec![Area::cell(row, col)]));
    }
}
