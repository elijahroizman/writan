//! What a page has beside its text, placed where the page has it instead of taking room between the
//! paragraphs: pictures, lines, frames and turned text. For pages followed line by line ([`set_lines`]).
use office_core::opc::{content_types::types, Package};
use office_core::Layer;

use super::look::{horizontal, mid_y};
use super::*;

pub(super) enum What {
    Picture(usize),
    /// A line or a box: its color and how thick its line is, and what it's filled with.
    Shape {
        line: Option<(Rgb, f64)>,
        fill: Option<Rgb>,
    },
    /// A drawing of many lines of one color and thickness: where each goes from and to.
    Lines(Vec<[f64; 4]>, Rgb, f64),
    /// Text typed on the page, in a box of its own.
    Note(NoteIn),
    /// Text turned so many degrees clockwise.
    Turned(Vec<Piece>, f64),
}

pub(super) struct Float {
    pub b: BBox,
    pub what: What,
}

/// Text typed on the page: a free text annotation.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NoteIn {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    text: String,
    size: f64,
    font: String,
    #[serde(default)]
    bold: bool,
    #[serde(default)]
    italic: bool,
    #[serde(default)]
    align: String,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    fill: Option<String>,
}

impl NoteIn {
    pub(super) fn float(mut self) -> Option<Float> {
        let sound = [self.x, self.y, self.w, self.h, self.size].iter().all(|v| v.is_finite()) && self.w > 0.0 && self.h > 0.0;
        self.text = xml_text(&self.text);
        self.font = xml_text(&self.font);
        let b = BBox { x: self.x, y: self.y, w: self.w, h: self.h };
        (sound && !self.text.trim().is_empty()).then_some(Float { b, what: What::Note(self) })
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A color as `#RRGGBB`, as Word has it.
fn hex(color: &Option<String>) -> Option<String> {
    Rgb::parse(color.as_deref()?.trim_start_matches('#')).map(|c| c.hex())
}

/// Takes what floats out of a page's items, and finds the lines and boxes that nothing used.
pub(super) fn take(items: &mut Vec<Item>, rules: &[Rule], boxes: &[PageBox], figures: &[BBox]) -> Vec<Float> {
    let mut out = Vec::new();
    let mut held: Vec<BBox> = figures.to_vec();
    held.extend(items.iter().filter(|i| matches!(i.kind, ItemKind::Table(_) | ItemKind::Callout(_))).map(|i| i.b));
    let free = |b: BBox| {
        let (x, y) = (b.x + b.w * 0.5, b.y + b.h * 0.5);
        !held.iter().any(|h| x > h.x - 4.0 && x < h.right() + 4.0 && y > h.y - 4.0 && y < h.bottom() + 4.0)
    };
    let underlines = |r: &Rule| {
        items.iter().filter_map(|i| if let ItemKind::Para(l) = &i.kind { Some(l) } else { None }).flatten().flat_map(|p| &p.spans).any(
            |s| {
                s.underline
                    && r.b.y >= s.baseline - 1.0
                    && r.b.y <= s.baseline + s.size * 0.4
                    && overlap_x(r.b, BBox { x: s.x, y: 0.0, w: s.w, h: 0.0 }) > 0.0
            },
        )
    };
    for b in boxes.iter().filter(|b| b.b.w.min(b.b.h) > 4.0 && free(b.b)) {
        let line = b.stroke.map(|c| (c, b.stroke_width));
        if line.is_some() || b.fill.is_some_and(|f| f.0.min(f.1).min(f.2) < 250) {
            out.push(Float { b: b.b, what: What::Shape { line, fill: b.fill } });
        }
    }
    let framed: Vec<BBox> = out.iter().map(|f| f.b).collect();
    for r in rules.iter().filter(|r| r.b.w.max(r.b.h) >= 12.0 && free(r.b) && !underlines(r)) {
        // A box's own sides are lines too.
        let near = |a: f64, b: f64| (a - b).abs() < 1.5;
        let side = |f: &BBox| {
            if horizontal(r) {
                near(r.b.w, f.w) && near(r.b.x, f.x) && (near(mid_y(r), f.y) || near(mid_y(r), f.bottom()))
            } else {
                near(r.b.h, f.h) && near(r.b.y, f.y) && (near(r.b.x + r.b.w * 0.5, f.x) || near(r.b.x + r.b.w * 0.5, f.right()))
            }
        };
        if framed.iter().any(side) {
            continue;
        }
        let color = r.color.unwrap_or(Rgb::BLACK);
        let flat = horizontal(r);
        let (b, thick) =
            if flat { (BBox { y: mid_y(r), h: 0.0, ..r.b }, r.b.h) } else { (BBox { x: r.b.x + r.b.w * 0.5, w: 0.0, ..r.b }, r.b.w) };
        out.push(Float { b, what: What::Shape { line: Some((color, thick.max(0.25))), fill: None } });
    }
    gather(&mut out);
    // A drawing with more parts than this is slow to open: its smallest go.
    const MOST: usize = 300;
    if out.len() > MOST {
        let area = |f: &Float| (f.b.w + 1.0) * (f.b.h + 1.0);
        let mut areas: Vec<f64> = out.iter().map(area).collect();
        areas.sort_by(|a, b| b.total_cmp(a));
        let least = areas[MOST];
        out.retain(|f| area(f) > least);
    }
    let mut kept = Vec::with_capacity(items.len());
    for item in items.drain(..) {
        match item.kind {
            ItemKind::Picture(i) => out.push(Float { b: item.b, what: What::Picture(i) }),
            ItemKind::Para(lines) if lines.iter().all(|l| l.angle.abs() > 1.0) => {
                let angle = lines[0].angle;
                out.push(Float { b: item.b, what: What::Turned(lines, angle) });
            }
            kind => kept.push(Item { kind, ..item }),
        }
    }
    *items = kept;
    out
}

/// Whether an item is the same in a box of its own: text with no formula, field, link, line under it or drop cap.
pub(super) fn can_place(item: &Item) -> bool {
    let plain = |s: &Span| {
        s.link.is_none() && !s.underline && !s.text.contains(|c| math::stands_for(c).is_some() || fields::stands_for(c).is_some())
    };
    match &item.kind {
        ItemKind::Para(lines) => lines.iter().all(|l| l.cap.is_none() && l.tabs.is_empty() && l.spans.iter().all(plain)),
        ItemKind::Callout(callout) => callout.items.iter().all(can_place),
        ItemKind::Picture(_) => true,
        ItemKind::Table(_) => false,
    }
}

/// What an item is when it's placed on the page: its text in boxes, over what's behind it.
pub(super) fn whole(item: Item, out: &mut Vec<Float>) {
    out.extend(item.floats);
    match item.kind {
        ItemKind::Para(lines) => out.push(Float { b: item.b, what: What::Turned(lines, 0.0) }),
        ItemKind::Picture(i) => out.push(Float { b: item.b, what: What::Picture(i) }),
        ItemKind::Callout(callout) => {
            let line = callout.borders.iter().flatten().next().map(|b| (b.color.unwrap_or(Rgb::BLACK), b.width_pt));
            out.push(Float { b: callout.b, what: What::Shape { line, fill: callout.fill } });
            callout.items.into_iter().for_each(|i| whole(i, out));
        }
        ItemKind::Table(_) => {}
    }
}

/// Makes a page's lines one drawing for each color and thickness when there are a lot of them.
fn gather(floats: &mut Vec<Float>) {
    const MOST: usize = 40;
    let loose = |f: &Float| matches!(&f.what, What::Shape { line: Some(_), fill: None }) && (f.b.w == 0.0 || f.b.h == 0.0);
    if floats.iter().filter(|f| loose(f)).count() <= MOST {
        return;
    }
    let mut drawings: Vec<Float> = Vec::new();
    for float in std::mem::take(floats) {
        let What::Shape { line: Some((color, width)), .. } = float.what else {
            floats.push(float);
            continue;
        };
        if !loose(&float) {
            floats.push(float);
            continue;
        }
        let b = float.b;
        let at = [b.x, b.y, b.right(), b.bottom()];
        let like = |f: &&mut Float| {
            let What::Lines(_, c, w) = &f.what else { return false };
            let apart = |x: u8, y: u8| x.abs_diff(y) < 24;
            (w - width).abs() < 0.3 && apart(c.0, color.0) && apart(c.1, color.1) && apart(c.2, color.2)
        };
        match drawings.iter_mut().find(like) {
            Some(drawing) => {
                drawing.b = union(drawing.b, b);
                if let What::Lines(all, ..) = &mut drawing.what {
                    all.push(at);
                }
            }
            None => drawings.push(Float { b, what: What::Lines(vec![at], color, width) }),
        }
    }
    floats.extend(drawings);
}

const NAMES: &str = concat!(
    r#"xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" "#,
    r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
    r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
    r#"xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape""#,
);

/// In the unit drawings use. Places go up to twice Word's largest page, and it can't open a file
/// where one is over 32 bits.
fn emu(points: f64) -> i64 {
    const MOST: f64 = 3168.0;
    Emu::from_points(if points.is_finite() { points.clamp(-MOST, MOST) } else { 0.0 }).0
}

/// A line, box or text box in its place on the page, as Word writes one.
pub(super) fn shape(float: &Float, id: usize) -> Option<Element> {
    let (b, shape, behind) = match &float.what {
        What::Picture(_) => return None,
        What::Shape { line, fill } => {
            let kind = if float.b.w == 0.0 || float.b.h == 0.0 { "line" } else { "rect" };
            let fill = fill.map_or("<a:noFill/>".into(), |c| format!(r#"<a:solidFill><a:srgbClr val="{}"/></a:solidFill>"#, c.hex()));
            let line = line.map_or("<a:ln><a:noFill/></a:ln>".into(), |(c, w)| {
                format!(r#"<a:ln w="{}"><a:solidFill><a:srgbClr val="{}"/></a:solidFill></a:ln>"#, emu(w), c.hex())
            });
            let (w, h) = (emu(float.b.w), emu(float.b.h));
            let shape = format!(
                r#"<wps:cNvSpPr/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="{kind}"><a:avLst/></a:prstGeom>{fill}{line}</wps:spPr><wps:bodyPr/>"#
            );
            (float.b, shape, "1")
        }
        What::Lines(lines, color, width) => {
            let (w, h) = (emu(float.b.w).max(1), emu(float.b.h).max(1));
            let mut path = String::new();
            for [x0, y0, x1, y1] in lines {
                let point = |x: f64, y: f64| format!(r#"<a:pt x="{}" y="{}"/>"#, emu(x - float.b.x), emu(y - float.b.y));
                path.push_str(&format!("<a:moveTo>{}</a:moveTo><a:lnTo>{}</a:lnTo>", point(*x0, *y0), point(*x1, *y1)));
            }
            let shape = format!(
                concat!(
                    r#"<wps:cNvSpPr/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:custGeom><a:avLst/><a:gdLst/><a:ahLst/><a:cxnLst/>"#,
                    r#"<a:rect l="0" t="0" r="r" b="b"/><a:pathLst><a:path w="{w}" h="{h}" fill="none">{path}</a:path></a:pathLst></a:custGeom>"#,
                    r#"<a:noFill/><a:ln w="{line}"><a:solidFill><a:srgbClr val="{color}"/></a:solidFill></a:ln></wps:spPr><wps:bodyPr/>"#
                ),
                w = w,
                h = h,
                path = path,
                line = emu(*width),
                color = color.hex()
            );
            (float.b, shape, "1")
        }
        What::Note(note) => {
            let align = if matches!(note.align.as_str(), "center" | "right") { &note.align } else { "left" };
            let color = hex(&note.color).map_or(String::new(), |c| format!(r#"<w:color w:val="{c}"/>"#));
            let (bold, italic) = (if note.bold { "<w:b/>" } else { "" }, if note.italic { "<w:i/>" } else { "" });
            let (font, half) = (escape(&note.font), (note.size.clamp(1.0, 400.0) * 2.0).round() as i64);
            let mut text = String::new();
            for line in note.text.split('\n') {
                text.push_str(&format!(
                    concat!(
                        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/><w:jc w:val="{}"/></w:pPr>"#,
                        r#"<w:r><w:rPr><w:rFonts w:ascii="{}" w:hAnsi="{}"/>{}{}{}<w:sz w:val="{}"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#
                    ),
                    align,
                    font,
                    font,
                    bold,
                    italic,
                    color,
                    half,
                    escape(line)
                ));
            }
            let fill = hex(&note.fill).map_or("<a:noFill/>".into(), |c| format!(r#"<a:solidFill><a:srgbClr val="{c}"/></a:solidFill>"#));
            let shape = format!(
                concat!(
                    r#"<wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#,
                    r#"{}<a:ln><a:noFill/></a:ln></wps:spPr><wps:txbx><w:txbxContent>{}</w:txbxContent></wps:txbx>"#,
                    r#"<wps:bodyPr rot="0" vert="horz" wrap="square" lIns="12700" tIns="0" rIns="12700" bIns="0" anchor="t" anchorCtr="0"/>"#
                ),
                emu(float.b.w),
                emu(float.b.h),
                fill,
                text
            );
            (float.b, shape, "0")
        }
        What::Turned(lines, angle) => {
            // Text turned a quarter runs up (270) or down (90) its box. Turned otherwise, the box is.
            let angle = angle.rem_euclid(360.0);
            let (vert, rot) = match angle {
                264.0..=276.0 => ("vert270", 0.0),
                84.0..=96.0 => ("vert", 0.0),
                _ => ("horz", angle),
            };
            let size = lines.iter().map(|l| l.size).fold(1.0, f64::max);
            // A little longer than the text, so other fonts fit on its line.
            let b = if rot == 0.0 {
                BBox { x: float.b.x - size * 0.1, y: float.b.y - size, w: float.b.w + size * 0.3, h: float.b.h + size * 2.0 }
            } else {
                // As long as its longest line, from corner to corner of the box around that.
                let long = lines.iter().map(|l| l.b.w.hypot(l.b.h)).fold(size, f64::max) + size * 2.0;
                let high = size * 1.3 * lines.len() as f64;
                let (x, y) = (float.b.x + float.b.w * 0.5, float.b.y + float.b.h * 0.5);
                BBox { x: x - long * 0.5, y: y - high * 0.5, w: long, h: high }
            };
            let turn = if rot == 0.0 { String::new() } else { format!(r#" rot="{}""#, (rot * 60_000.0).round() as i64) };
            let mut text = String::new();
            let align = if angle == 0.0 { "left" } else { "center" };
            for l in lines {
                text.push_str(&format!(
                    r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/><w:jc w:val="{align}"/></w:pPr>"#,
                ));
                for s in &l.spans {
                    let escaped = s.text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                    let color =
                        s.color.filter(|c| *c != Rgb::BLACK).map_or(String::new(), |c| format!(r#"<w:color w:val="{}"/>"#, c.hex()));
                    let font = s.font.as_deref().map_or(String::new(), |f| {
                        let f = f.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;");
                        format!(r#"<w:rFonts w:ascii="{f}" w:hAnsi="{f}"/>"#)
                    });
                    let bold = if s.bold { "<w:b/>" } else { "" };
                    let italic = if s.italic { "<w:i/>" } else { "" };
                    let half = (s.size * 2.0).round() as i64;
                    text.push_str(&format!(r#"<w:r><w:rPr>{font}{bold}{italic}{color}<w:sz w:val="{half}"/></w:rPr><w:t xml:space="preserve">{escaped}</w:t></w:r>"#));
                }
                text.push_str("</w:p>");
            }
            let shape = format!(
                concat!(
                    r#"<wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm{}><a:off x="0" y="0"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#,
                    r#"<a:noFill/><a:ln><a:noFill/></a:ln></wps:spPr><wps:txbx><w:txbxContent>{}</w:txbxContent></wps:txbx>"#,
                    r#"<wps:bodyPr rot="0" vert="{}" wrap="none" lIns="0" tIns="0" rIns="0" bIns="0" anchor="ctr" anchorCtr="0"/>"#
                ),
                turn,
                emu(b.w),
                emu(b.h),
                text,
                vert
            );
            (b, shape, "0")
        }
    };
    let xml = format!(
        concat!(
            r#"<w:r><w:rPr><w:noProof/></w:rPr><mc:AlternateContent {}><mc:Choice Requires="wps"><w:drawing>{}"#,
            r#"<wp:extent cx="{}" cy="{}"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapNone/><wp:docPr id="{}" name="Shape {}"/><wp:cNvGraphicFramePr/>"#,
            r#"<a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp>{}</wps:wsp></a:graphicData></a:graphic>"#,
            r#"</wp:anchor></w:drawing></mc:Choice></mc:AlternateContent></w:r>"#
        ),
        NAMES,
        anchor(b, id, behind),
        emu(b.w),
        emu(b.h),
        50_000 + id,
        id + 1,
        shape
    );
    office_core::xml::word_markup(&xml).into()
}

/// The start of an anchor at a place on the page.
fn anchor(b: BBox, order: usize, behind: &str) -> String {
    format!(
        concat!(
            r#"<wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="{}" behindDoc="{}" locked="0" layoutInCell="1" allowOverlap="1">"#,
            r#"<wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="page"><wp:posOffset>{}</wp:posOffset></wp:positionH>"#,
            r#"<wp:positionV relativeFrom="page"><wp:posOffset>{}</wp:posOffset></wp:positionV>"#
        ),
        order + 1,
        behind,
        emu(b.x),
        emu(b.y)
    )
}

/// What the name of a picture starts with until [`Placed`] puts it in its place.
const PLACE: &str = "writan-at:";

/// `over` the text, or behind it.
pub(super) fn picture(b: BBox, media: String, n: usize, over: bool) -> Inline {
    Inline::Image(Image {
        media,
        width: Emu::from_points(b.w),
        height: Emu::from_points(b.h),
        name: format!("{PLACE}{},{},{}:Picture {n}", emu(b.x), emu(b.y), over as u8),
        description: None,
        decorative: false,
        origin: Origin::default(),
    })
}

/// Makes the pictures that float anchored ones, once the writer has given them their parts.
pub(super) struct Placed;

impl Placed {
    /// The document with its pictures in their places. It's the text that is changed: reading the document again for
    /// a few pictures would take longer than writing it did.
    fn place(xml: &str) -> Option<String> {
        const OPEN: &str = "<wp:inline";
        const CLOSE: &str = "</wp:inline>";
        const NAME: &str = "<wp:docPr";
        let mark = format!("name=\"{PLACE}");
        xml.contains(&mark).then(|| {
            let mut out = String::with_capacity(xml.len() + 1024);
            let mut rest = xml;
            while let Some(start) = rest.find(OPEN) {
                let Some(end) = rest[start..].find(CLOSE).map(|n| start + n) else { break };
                let (before, picture) = (&rest[..start], &rest[start..end]);
                rest = &rest[end + CLOSE.len()..];
                out.push_str(before);
                let placed = || {
                    let (tag, inner) = picture.split_once('>')?;
                    // Only what it names its own parts by stays of the old tag.
                    let names: String = tag.split_whitespace().filter(|a| a.starts_with("xmlns")).map(|a| format!(" {a}")).collect();
                    let (size, about) = inner.split_at(inner.find(NAME)?);
                    let (said, after) = about.split_once(&mark)?;
                    let (at, after) = after.split_once(':')?;
                    // (The picture inside has the name too.)
                    let after = after.replace(&format!("{PLACE}{at}:"), "");
                    let mut at = at.split(',');
                    let (x, y, over) = (at.next()?, at.next()?, at.next()?);
                    let behind = if over == "1" { "0" } else { "1" };
                    let effect = if size.contains("<wp:effectExtent") { "" } else { r#"<wp:effectExtent l="0" t="0" r="0" b="0"/>"# };
                    Some(format!(
                        concat!(
                            r#"<wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="1" behindDoc="{}" locked="0" "#,
                            r#"layoutInCell="1" allowOverlap="1"{}><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="page"><wp:posOffset>{}</wp:posOffset>"#,
                            r#"</wp:positionH><wp:positionV relativeFrom="page"><wp:posOffset>{}</wp:posOffset></wp:positionV>{}{}<wp:wrapNone/>{}name="{}</wp:anchor>"#
                        ),
                        behind, names, x, y, size, effect, said, after
                    ))
                };
                match placed() {
                    Some(anchor) => out.push_str(&anchor),
                    None => {
                        out.push_str(picture);
                        out.push_str(CLOSE);
                    }
                }
            }
            out.push_str(rest);
            out
        })
    }
}

impl Layer for Placed {
    fn name(&self) -> &'static str {
        "floating pictures"
    }
    fn kinds(&self) -> &[Kind] {
        &[Kind::Word]
    }
    fn edits_before_write(&self, _: Kind) -> bool {
        false
    }
    fn write_parts(&self, _: &Document, pkg: &mut Package, _: Kind) -> office_core::Result<()> {
        let main = pkg.main_part()?;
        let placed = std::str::from_utf8(pkg.part(&main)?).ok().and_then(Self::place);
        if let Some(xml) = placed {
            pkg.put(&main, xml.into_bytes(), types::DOCX_MAIN);
        }
        Ok(())
    }
}
