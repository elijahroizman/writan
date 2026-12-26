//! Pictures, text boxes, shapes and groups, and where Word puts them.

use std::rc::Rc;

use crate::odf::draw::{self, Look, Placed};
use crate::odf::text::{border, chars, para};
use crate::odf::{math, path, percent, xml, Element, Node};
use crate::word::model::Place as At;
use crate::word::model::{Anchor, Block, Chars, Drawing, Ink, Inline, Member, Para, Paragraph, Picture, Shape, Shown, Wrap};

use super::{measure, Odt, Place};

const TWIP: f64 = 635.0;

/// The formatting text in a shape starts from, which is its shape's.
pub type Around = Option<Rc<(Para, Chars)>>;

impl<'a> Odt<'a> {
    pub fn look_of(&self, e: &Element) -> Look<'a> {
        Look::of(&self.scope.styles, "graphic", e.attr("draw:style-name"), "style:graphic-properties")
    }

    /// What a drawing becomes in the paragraph it's anchored to.
    pub fn drawing(&mut self, e: &'a Element, chars: &Chars) -> Vec<Inline> {
        if e.name == "draw:a" {
            let mut out: Vec<Inline> = e.elements().flat_map(|e| self.drawing(e, chars)).collect();
            let to = e.attr("xlink:href").map(crate::odf::address).filter(|t| !t.is_empty() && !t.starts_with('#'));
            for i in &mut out {
                if let Inline::Drawing(_, d) = i {
                    d.link.clone_from(&to);
                }
            }
            return out;
        }
        if let Some(formula) = self.formula(e) {
            return vec![Inline::Math(chars.clone(), formula)];
        }
        let look = self.look_of(e);
        // Word has no text box in another, nor in a note.
        let boxed = matches!(self.place, Place::TextBox | Place::Note | Place::Comment);
        if boxed && e.name != "draw:g" {
            if let Some(text) = e.child("draw:text-box").or(Some(e).filter(|e| has_text(e))) {
                let mut blocks = Vec::new();
                self.blocks(text, &mut blocks);
                if self.place != Place::TextBox {
                    return flat(blocks);
                }
                self.after.append(&mut blocks);
                return Vec::new();
            }
        }
        let mut at = Placed::of(e);
        let Some(content) = self.shown(e, &look, &mut at) else { return Vec::new() };
        // Turned shapes are placed by their box as it was, except that a group's is the one around it.
        let as_char = e.attr("text:anchor-type").or_else(|| look.get("text:anchor-type")) == Some("as-char");
        let mut chars = chars.clone();
        let anchor = if as_char || boxed {
            // How far its bottom is above the line.
            if as_char && look.is("style:vertical-pos", "from-top") && !matches!(content, Shown::Group { .. }) {
                let below = (at.y + at.h) / 6350.0;
                if below.abs() >= 1.0 {
                    chars.position = Some((-below).clamp(-3000.0, 3000.0) as i32);
                }
            }
            None
        } else {
            Some(self.anchor(e, &look, &at))
        };
        let text = |name: &str| e.child(name).map(|t| t.text()).filter(|t| !t.trim().is_empty());
        let drawing = Drawing {
            width: at.w as i64,
            height: at.h as i64,
            anchor,
            name: e.attr("draw:name").unwrap_or("").to_string(),
            description: text("svg:desc").or_else(|| text("svg:title")).unwrap_or_default(),
            link: None,
            content,
        };
        let mut out = vec![Inline::Drawing(chars, Box::new(drawing))];
        // In a text box it's in the line now, with what goes under it on the next.
        if boxed && !as_char {
            out.push(Inline::Text(Chars::default(), "\n".into()));
        }
        out
    }

    fn anchor(&mut self, e: &Element, look: &Look, at: &Placed) -> Anchor {
        let kind = e.attr("text:anchor-type").or_else(|| look.get("text:anchor-type")).unwrap_or("paragraph");
        let page = kind == "page";
        let far = |side: &str| {
            look.get(&format!("fo:margin-{side}")).or_else(|| look.get("fo:margin")).and_then(crate::odf::emu).unwrap_or(0).max(0)
        };
        let distance = ["top", "bottom", "left", "right"].map(far);
        let h_from = match look.get("style:horizontal-rel") {
            Some("page") => "page",
            Some("page-content") => "margin",
            Some("page-start-margin") => "leftMargin",
            Some("page-end-margin") => "rightMargin",
            Some("char") => "character",
            None if page => "page",
            _ => "column",
        };
        let v_from = match look.get("style:vertical-rel") {
            Some("page") => "page",
            Some("page-content") => "margin",
            Some("line" | "char" | "baseline" | "text") => "line",
            None if page => "page",
            _ => "paragraph",
        };
        let h = match look.get("style:horizontal-pos") {
            // The space beside it counts from the edge.
            Some("left") if distance[2] > 0 => At::At(distance[2]),
            Some("left") => At::Align("left"),
            Some("center") => At::Align("center"),
            Some("right") => At::Align("right"),
            Some("inside") => At::Align("inside"),
            Some("outside") => At::Align("outside"),
            _ => At::At(at.x as i64),
        };
        let on_page = matches!(v_from, "page" | "margin");
        let v = match look.get("style:vertical-pos") {
            Some("top") if on_page && distance[0] == 0 => At::Align("top"),
            Some("top") => At::At(distance[0]),
            Some("middle") if on_page => At::Align("center"),
            Some("bottom") if on_page => At::Align("bottom"),
            // Word has these only on a page.
            Some("middle" | "bottom") => At::At(0),
            _ => At::At(at.y as i64),
        };
        let through = look.is("style:run-through", "background");
        let wrap = match look.get("style:wrap") {
            Some("none") => Wrap::TopAndBottom,
            Some("left") => Wrap::Square("left"),
            Some("right") => Wrap::Square("right"),
            Some("parallel") => Wrap::Square("bothSides"),
            Some("dynamic" | "biggest") => Wrap::Square("largest"),
            None if e.name == "draw:frame" => Wrap::Square("bothSides"),
            _ => Wrap::None,
        };
        self.order += 1;
        let order = e.attr("draw:z-index").and_then(|v| v.parse::<u32>().ok()).map_or(self.order, |z| z.min(1 << 28) + 1);
        Anchor {
            h_from,
            v_from,
            h,
            v,
            behind: through && wrap == Wrap::None,
            wrap,
            distance,
            order,
            in_cell: !look.is("style:flow-with-text", "false") || self.place != Place::Cell,
            overlap: !look.is("loext:allow-overlap", "false"),
        }
    }

    /// A formula, when that's what the frame has.
    fn formula(&mut self, e: &Element) -> Option<String> {
        let object = e.child("draw:object").filter(|_| e.name == "draw:frame")?;
        if let Some(own) = object.elements().find(|o| o.name.ends_with("math")) {
            return math::omml(own);
        }
        let name = object.attr("xlink:href")?.trim_end_matches('/');
        // The part is small, and one that isn't is no formula.
        let part = self.media.parts.part(&format!("{name}/content.xml")).filter(|p| p.len() < 1 << 20)?;
        math::omml(&xml::parse(&part).ok()?)
    }

    /// What's drawn. `at` gets the size it has when the file doesn't say.
    fn shown(&mut self, e: &'a Element, look: &Look<'a>, at: &mut Placed) -> Option<Shown> {
        let share = |name: &str| e.attr(name).and_then(percent).map(|p| p / 100.0);
        match e.name.as_str() {
            "draw:g" => return self.group(e, at),
            "draw:frame" => {}
            "draw:control" => return self.control(e),
            "draw:rect"
            | "draw:ellipse"
            | "draw:circle"
            | "draw:line"
            | "draw:polygon"
            | "draw:polyline"
            | "draw:path"
            | "draw:regular-polygon"
            | "draw:connector"
            | "draw:custom-shape"
            | "draw:caption"
            | "draw:measure" => return Some(self.shape(e, look, at)),
            _ => return None,
        }
        if at.w == 0.0 {
            at.w = share("style:rel-width").unwrap_or(0.0) * self.width as f64 * TWIP;
        }
        if let Some(text) = e.child("draw:text-box") {
            if matches!(self.place, Place::TextBox | Place::Note | Place::Comment) {
                // In a group here. Its text comes after.
                let mut blocks = Vec::new();
                self.blocks(text, &mut blocks);
                self.after.append(&mut blocks);
                return None;
            }
            return Some(self.text_box(text, look, at));
        }
        let Some(picture) = self.media.best(e.all("draw:image")) else {
            // One that's in another file, or that nothing here can read. What's around it stays in place.
            let empty = e.child("draw:image").is_some() || e.child("draw:object").is_some();
            return (empty && at.w > 1.0 && at.h > 1.0).then(|| {
                Shown::Shape(Shape {
                    geometry: path::preset("rect"),
                    look: "<a:noFill/><a:ln w=\"6350\"><a:solidFill><a:srgbClr val=\"BFBFBF\"/></a:solidFill></a:ln>".into(),
                    ..Shape::default()
                })
            });
        };
        let (w, h) = picture.size.map_or((0.0, 0.0), |s| (s.0 * 12_700.0, s.1 * 12_700.0));
        match (at.w > 0.0, at.h > 0.0) {
            (true, false) if w > 0.0 => at.h = at.w * h / w,
            (false, true) if h > 0.0 => at.w = at.h * w / h,
            (false, false) => (at.w, at.h) = (w, h),
            _ => {}
        }
        if at.w < 1.0 || at.h < 1.0 {
            return None;
        }
        let mirror = look.get("style:mirror").unwrap_or("none");
        Some(Shown::Picture(Picture {
            file: picture.file,
            crop: draw::crop(look.get("fo:clip"), picture.size),
            rotation: at.turn,
            flip: (at.flip.0 ^ mirror.contains("horizontal"), at.flip.1 ^ mirror.contains("vertical")),
            line: frame_line(look).unwrap_or_default() + &draw::shadow(look),
            colors: draw::recolored(look),
        }))
    }

    fn text_box(&mut self, e: &'a Element, look: &Look<'a>, at: &mut Placed) -> Shown {
        if at.w == 0.0 {
            at.w = e.attr("fo:min-width").and_then(crate::odf::emu).filter(|w| *w > 0).unwrap_or(self.width as i64 * 635) as f64;
        }
        let padding = look.sides("fo:padding").map(|p| p.and_then(crate::odf::emu).unwrap_or(0).max(0));
        let inside = ((at.w as i64 - padding[1] - padding[3]) / 635).clamp(200, 30_000) as i32;
        let text = self.boxed(e, inside, None);
        let mut grows = at.h == 0.0;
        if grows {
            let least = e.attr("fo:min-height").and_then(crate::odf::emu).unwrap_or(0) as f64;
            let tall = measure::height(&self.doc, &self.style_at, &text, inside) as f64 * TWIP + (padding[0] + padding[2]) as f64;
            at.h = least.max(tall);
            grows = tall > least;
        }
        let see = look.get("style:background-transparency").and_then(percent).map_or(1.0, |p| 1.0 - p / 100.0);
        let size = (at.w, at.h);
        let fill = draw::fill(look, &self.scope.styles, &mut self.media, size, "").unwrap_or_else(|| {
            let color = look.get("fo:background-color").and_then(crate::odf::color);
            color.map_or("<a:noFill/>".into(), |c| draw::solid(c, see))
        });
        let line =
            frame_line(look).or_else(|| draw::line(look, &self.scope.styles, "")).unwrap_or_else(|| "<a:ln><a:noFill/></a:ln>".into());
        let (body, _) = draw::body(look);
        // A frame always wraps its text.
        let body = body.replace("wrap=\"none\"", "wrap=\"square\"");
        let body_inner = if grows { "<a:spAutoFit/>" } else { "<a:noAutofit/>" }.into();
        Shown::Shape(Shape {
            geometry: path::preset("rect"),
            look: fill + &line + &draw::shadow(look),
            rotation: at.turn,
            flip: at.flip,
            body,
            body_inner,
            text: Some(text),
        })
    }

    /// The text in a box of its own.
    fn boxed(&mut self, e: &'a Element, width: i32, around: Around) -> Vec<Block> {
        let mut out = Vec::new();
        let whole = std::mem::replace(&mut self.width, width);
        let around = std::mem::replace(&mut self.around, around);
        self.inside(Place::TextBox, |odt| {
            odt.blocks(e, &mut out);
            let left = std::mem::take(&mut odt.waiting);
            if !left.is_empty() {
                out.push(Block::Paragraph(Paragraph { content: left, ..Paragraph::default() }));
            }
        });
        self.around = around;
        self.width = whole;
        out
    }

    fn shape(&mut self, e: &'a Element, look: &Look<'a>, at: &mut Placed) -> Shown {
        let warp = draw::warp(e);
        let (mut fill, mut edge) = if draw::is_line(e) {
            ("<a:noFill/>".into(), String::new())
        } else {
            (draw::fill(look, &self.scope.styles, &mut self.media, (at.w, at.h), "solid").unwrap_or_default(), String::new())
        };
        edge += &draw::line(look, &self.scope.styles, "solid").unwrap_or_default();
        let mut geometry = draw::outline(e, look, at);
        let (mut around, mode) = self.shape_text(e);
        if warp.is_some() {
            // The letters have the shape's fill, and there's nothing else.
            around.1.color = look.get("draw:fill-color").and_then(crate::odf::text::ink).or(around.1.color);
            (fill, edge) = ("<a:noFill/>".into(), "<a:ln><a:noFill/></a:ln>".into());
            geometry = path::preset("rect");
        }
        let boxed = matches!(self.place, Place::TextBox | Place::Note | Place::Comment);
        if boxed && has_text(e) {
            // A shape in a group here can't have text: it comes after.
            let mut blocks = Vec::new();
            self.blocks(e, &mut blocks);
            self.after.append(&mut blocks);
        }
        let text = (has_text(e) && !boxed).then(|| {
            let inside = (at.w.max(at.h * 0.1) / TWIP).clamp(200.0, 30_000.0) as i32;
            self.boxed(e, inside, Some(Rc::new(around)))
        });
        let (mut body, body_inner) = draw::body(look);
        body.insert_str(
            0,
            if body.starts_with("vert=") {
                ""
            } else {
                [draw::vertical(mode), draw::text_turn(e)].iter().find(|v| !v.is_empty()).unwrap_or(&"")
            },
        );
        let body_inner = warp.unwrap_or_default() + &body_inner;
        Shown::Shape(Shape { geometry, look: fill + &edge + &draw::shadow(look), rotation: at.turn, flip: at.flip, body, body_inner, text })
    }

    /// The formatting a shape's style gives its text, and which way its lines run.
    fn shape_text(&self, e: &Element) -> ((Para, Chars), Option<&'a str>) {
        let mut mode = None;
        let styles = &self.scope.styles;
        let chain = e.attr("draw:style-name").map(|n| styles.chain("graphic", n)).unwrap_or_default();
        let (mut p, mut c) = (Para::default(), Chars::default());
        for s in styles.family_default("graphic").into_iter().chain(chain.into_iter().rev()) {
            if let Some(g) = s.child("style:paragraph-properties") {
                p = para(g).over(&p);
                mode = g.attr("style:writing-mode").or(mode);
            }
            if let Some(g) = s.child("style:text-properties") {
                c = chars(g, &self.fonts, c.size.unwrap_or(24)).over(&c);
            }
        }
        ((p, c), mode)
    }

    fn group(&mut self, e: &'a Element, at: &mut Placed) -> Option<Shown> {
        let mut members = Vec::new();
        if self.groups < draw::DEEPEST_GROUP {
            self.groups += 1;
            self.members(e, &mut members);
            self.groups -= 1;
        }
        if members.is_empty() {
            return None;
        }
        // The box around everything in it, turned as it is.
        let mut all = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for (_, b) in &members {
            all = [all[0].min(b[0]), all[1].min(b[1]), all[2].max(b[2]), all[3].max(b[3])];
        }
        let [l, t, r, b] = all;
        *at = Placed { x: l, y: t, w: (r - l).max(1.0), h: (b - t).max(1.0), ..Placed::default() };
        Some(Shown::Group {
            x: l as i64,
            y: t as i64,
            width: at.w as i64,
            height: at.h as i64,
            members: members.into_iter().map(|m| m.0).collect(),
        })
    }

    fn members(&mut self, e: &'a Element, out: &mut Vec<(Member, [f64; 4])>) {
        for e in e.elements() {
            if e.name == "draw:a" {
                self.members(e, out);
                continue;
            }
            let look = self.look_of(e);
            let mut at = Placed::of(e);
            let Some(content) = self.shown(e, &look, &mut at) else { continue };
            let member = Member {
                x: at.x as i64,
                y: at.y as i64,
                width: at.w as i64,
                height: at.h as i64,
                name: e.attr("draw:name").unwrap_or("Shape").to_string(),
                content,
            };
            out.push((member, at.bounds()));
        }
    }

    /// A form's button or field, as a box with what it says.
    fn control(&mut self, e: &Element) -> Option<Shown> {
        fn find<'e>(e: &'e Element, id: &str) -> Option<&'e Element> {
            e.elements().find_map(|e| {
                let own = e.attr("form:id").or_else(|| e.attr("xml:id")) == Some(id);
                if own && e.name.starts_with("form:") {
                    Some(e)
                } else {
                    find(e, id)
                }
            })
        }
        let id = e.attr("draw:control")?;
        let forms = self.file.body("office:text")?.child("office:forms")?;
        let control = find(forms, id)?;
        let label = ["form:label", "form:current-value", "form:value"].iter().find_map(|n| control.attr(n)).unwrap_or("");
        let on = control.attr("form:current-state") == Some("checked") || control.attr("form:current-selected") == Some("true");
        let (mark, edge) = match control.name.as_str() {
            "form:checkbox" => (if on { "☒ " } else { "☐ " }, false),
            "form:radio" => (if on { "◉ " } else { "○ " }, false),
            "form:fixed-text" => ("", false),
            "form:hidden" => return None,
            _ => ("", true),
        };
        let text = Paragraph { content: vec![Inline::Text(Chars::default(), format!("{mark}{label}"))], ..Paragraph::default() };
        let edge = if edge {
            "<a:ln w=\"6350\"><a:solidFill><a:srgbClr val=\"808080\"/></a:solidFill></a:ln>"
        } else {
            "<a:ln><a:noFill/></a:ln>"
        };
        Some(Shown::Shape(Shape {
            geometry: path::preset("rect"),
            look: format!("<a:noFill/>{edge}"),
            body: "lIns=\"18000\" tIns=\"0\" rIns=\"18000\" bIns=\"0\" anchor=\"ctr\"".into(),
            text: Some(vec![Block::Paragraph(text)]),
            ..Shape::default()
        }))
    }
}

fn has_text(e: &Element) -> bool {
    e.name != "draw:frame" && e.elements().any(|p| matches!(p.name.as_str(), "text:p" | "text:h" | "text:list") && !is_blank(p))
}

fn is_blank(e: &Element) -> bool {
    e.children.iter().all(|n| match n {
        Node::Text(t) => t.trim().is_empty(),
        Node::Element(e) => is_blank(e) && !e.name.starts_with("draw:") && !matches!(e.name.as_str(), "text:s" | "text:line-break"),
    })
}

/// A frame's border as a line around it, when it's on most sides.
fn frame_line(look: &Look) -> Option<String> {
    let sides = look.sides("fo:border");
    let drawn: Vec<_> = sides.iter().flatten().map(|v| border(v, None)).filter(|b| b.style != "nil").collect();
    if drawn.len() < 3 {
        return sides.iter().any(|s| s.is_some()).then(|| "<a:ln><a:noFill/></a:ln>".into());
    }
    let b = drawn[0];
    let Ink::Rgb(r, g, blue) = (if b.color == Ink::Auto { Ink::Rgb(0, 0, 0) } else { b.color }) else { return None };
    let (kind, width) = if b.style == "double" { (" cmpd=\"dbl\"", b.size as i64 * 3) } else { ("", b.size as i64) };
    let dash = match b.style {
        "dotted" => "<a:prstDash val=\"sysDot\"/>",
        "dashed" | "dashSmallGap" => "<a:prstDash val=\"dash\"/>",
        _ => "",
    };
    Some(format!("<a:ln w=\"{}\"{kind}>{}{dash}</a:ln>", width * 12_700 / 8, draw::solid([r, g, blue], 1.0)))
}

/// Blocks as what one paragraph can hold.
fn flat(blocks: Vec<Block>) -> Vec<Inline> {
    let mut out = Vec::new();
    for b in blocks {
        match b {
            Block::Paragraph(p) if p.content.is_empty() => continue,
            Block::Paragraph(p) => {
                if !out.is_empty() {
                    out.push(Inline::Text(Chars::default(), "\n".into()));
                }
                out.extend(p.content);
            }
            Block::Table(t) => {
                for c in t.rows.into_iter().flat_map(|r| r.cells) {
                    out.push(Inline::Text(Chars::default(), "\t".into()));
                    out.extend(flat(c.blocks));
                }
            }
        }
    }
    out
}
