//! One part being written (a slide, a master, a layout or a page of notes), and the shapes in it.

use std::collections::HashMap;
use std::fmt::Write;

use super::color::Scheme;
use super::deck::{text_of, Deck, Page, Source};
use super::geometry::{geometry, is_line};
use super::package::{Package, Relations, LARGEST_PART};
use super::paint::{self, Pattern, Pictures};
use super::picture::{self, Store};
use super::shape::{prop, Drawing, Group, Props, Rect, Shape};
use super::style::{self, para_xml, write_chars, Chars, Levels, Para};
use super::text::{role, Click, Footers, Mark, Now, Text};
use super::xml::{escape, Units};

/// The placeholder a shape is: its tag, the formatting its text gets from there, and whether its
/// fill, line and margins come from there too.
pub struct Holder {
    pub tag: String,
    pub levels: Levels,
    pub inherits: bool,
}

pub struct Part<'p, 'd, 'a> {
    pub deck: &'d Deck<'a>,
    package: &'p mut Package,
    store: &'p mut Store<'a>,
    /// Each slide's number, by its id.
    slides: &'p HashMap<u32, usize>,
    now: Now,
    pub master: Option<usize>,
    pub scheme: Scheme,
    /// From this part's folder to the slides'.
    to_slides: &'static str,
    pub relations: Relations,
    pub texts: Vec<Option<Text<'a>>>,
    pub footers: Footers,
    /// The slide's number, on a slide.
    pub number: Option<i64>,
    /// Formatting for a master's own placeholder to pass on to the ones that follow it.
    pub lead: Option<Levels>,
    last_id: u32,
    /// What the shapes being written are measured in.
    units: Units,
    /// How much is written around the group being written.
    around: usize,
    /// Each shape's id here, by its number in the file.
    ids: HashMap<u32, u32>,
    /// The shapes each line is held to at its ends.
    ends: HashMap<u32, [(u32, u32); 2]>,
}

impl Pictures for Part<'_, '_, '_> {
    fn picture(&mut self, props: &Props, id: u16) -> Option<String> {
        self.picture_id(props.get(id)?)
    }

    fn pattern(&mut self, props: &Props, id: u16, front: [u8; 3], back: [u8; 3]) -> Option<Pattern> {
        let dots = picture::dots(&self.store.get(props.get(id)?)?)?;
        if let Some(name) = picture::pattern_name(dots) {
            return Some(Pattern::Preset(name));
        }
        let name = self.store.pattern(self.package, dots, front, back)?;
        Some(Pattern::Picture(self.relations.to("image", &format!("../media/{name}"))))
    }
}

/// What someone reading the slide would call a shape of this kind.
fn kind_name(shape: &Shape) -> &'static str {
    match shape.kind {
        _ if shape.group.is_some() => "Group",
        1 => "Rectangle",
        3 => "Oval",
        20 => "Line",
        32..=40 => "Connector",
        75 => "Picture",
        136..=175 => "WordArt",
        202 => "Text Box",
        0 => "Freeform",
        _ => "Shape",
    }
}

/// DrawingML's name for how a WordArt shape bends its text.
fn warp(kind: u16) -> &'static str {
    const NAMES: [&str; 40] = [
        "textPlain",
        "textStop",
        "textTriangle",
        "textTriangleInverted",
        "textChevron",
        "textChevronInverted",
        "textRingInside",
        "textRingOutside",
        "textArchUp",
        "textArchDown",
        "textCircle",
        "textButton",
        "textArchUpPour",
        "textArchDownPour",
        "textCirclePour",
        "textButtonPour",
        "textCurveUp",
        "textCurveDown",
        "textCascadeUp",
        "textCascadeDown",
        "textWave1",
        "textWave2",
        "textDoubleWave1",
        "textWave4",
        "textInflate",
        "textDeflate",
        "textInflateBottom",
        "textDeflateBottom",
        "textInflateTop",
        "textDeflateTop",
        "textDeflateInflate",
        "textDeflateInflateDeflate",
        "textFadeRight",
        "textFadeLeft",
        "textFadeUp",
        "textFadeDown",
        "textSlantUp",
        "textSlantDown",
        "textCanUp",
        "textCanDown",
    ];
    NAMES.get((kind as usize).wrapping_sub(136)).unwrap_or(&"textPlain")
}

/// The box a shape is drawn in before it's turned. One that ends up nearer to lying on its side is
/// stored with the box it has then: from 45 degrees up to 135, and the same on the other side.
fn upright(r: Rect, props: &Props) -> Rect {
    if !(45.0..135.0).contains(&props.fixed(prop::ROTATION).unwrap_or(0.0).rem_euclid(180.0)) {
        return r;
    }
    let (w, h) = (r.width() as i64, r.height() as i64);
    let left = r.left as i64 + (w - h) / 2;
    let top = r.top as i64 + (h - w) / 2;
    let fit = |v: i64| v.clamp(i32::MIN as i64 / 4, i32::MAX as i64 / 4) as i32;
    Rect { left: fit(left), top: fit(top), right: fit(left + h), bottom: fit(top + w) }
}

impl<'p, 'd, 'a> Part<'p, 'd, 'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        deck: &'d Deck<'a>,
        package: &'p mut Package,
        store: &'p mut Store<'a>,
        slides: &'p HashMap<u32, usize>,
        now: Now,
        master: Option<usize>,
        scheme: Scheme,
        to_slides: &'static str,
    ) -> Self {
        Part {
            deck,
            package,
            store,
            slides,
            now,
            master,
            scheme,
            to_slides,
            relations: Relations::default(),
            texts: Vec::new(),
            footers: Footers::default(),
            number: None,
            lead: None,
            last_id: 1,
            units: Units::Master,
            around: 0,
            ids: HashMap::new(),
            ends: HashMap::new(),
        }
    }

    /// Past what a part may come to, the whole file is refused: there's no use going on.
    fn full(&self, out: &str) -> bool {
        self.around + out.len() > LARGEST_PART
    }

    pub fn next_id(&mut self) -> u32 {
        self.last_id += 1;
        self.last_id
    }

    /// Gives every shape its id, so that a line can name the shapes it joins before they're written.
    pub fn name_shapes(&mut self, drawing: &Drawing) {
        fn each(part: &mut Part, shapes: &[Shape]) {
            for s in shapes {
                let id = part.next_id();
                part.ids.entry(s.id).or_insert(id);
                if let Some(g) = &s.group {
                    each(part, &g.shapes);
                }
            }
        }
        each(self, &drawing.shapes);
        self.ends = drawing.connections.iter().map(|c| (c.line, [c.start, c.end])).collect();
    }

    fn picture_id(&mut self, number: u32) -> Option<String> {
        let name = self.store.stored(self.package, number)?;
        Some(self.relations.to("image", &format!("../media/{name}")))
    }

    /// A shape's properties: its own, then its master shape's.
    ///
    /// The deck has some for every shape too. They're only what a new shape starts with: PowerPoint
    /// draws the ones in the file as if they weren't there.
    fn props(&self, shape: &Shape<'a>) -> Props<'a> {
        let base = match shape.kind {
            // A picture has no fill or line unless it says.
            75 => Props::off(&[(prop::FILL_FLAGS, 0x10), (prop::LINE_FLAGS, 0x8)]),
            _ => Props::default(),
        };
        let from = shape.props.get(prop::MASTER_SHAPE).filter(|&id| id != 0).and_then(|id| self.master_shape(id));
        match from {
            Some(master) => shape.props.over(&master.props.over(&base)),
            None => shape.props.over(&base),
        }
    }

    fn master_shape(&self, id: u32) -> Option<&'d Shape<'a>> {
        let deck = self.deck;
        let m = &deck.masters[self.master?];
        m.page.shape(id).or_else(|| deck.masters[m.main?].page.shape(id))
    }

    pub fn write_background(&mut self, out: &mut String, page: &Page<'a>) {
        let Some(props) = &page.drawing.background else {
            // A page with nothing to show has its scheme's background color.
            out.push_str("<p:bg><p:bgPr><a:solidFill><a:schemeClr val=\"bg1\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>");
            return;
        };
        out.push_str("<p:bg><p:bgPr>");
        let (scheme, mut fill) = (self.scheme, String::new());
        paint::write_fill(&mut fill, props, &scheme, self);
        // A slide always has something behind it.
        out.push_str(if fill == "<a:noFill/>" { "<a:solidFill><a:schemeClr val=\"bg1\"/></a:solidFill>" } else { &fill });
        out.push_str("<a:effectLst/></p:bgPr></p:bg>");
    }

    pub fn write_shape(&mut self, out: &mut String, shape: &Shape<'a>, holder: Option<&Holder>) {
        if self.full(out) {
            return;
        }
        if let Some(group) = &shape.group {
            self.write_group(out, shape, group);
            return;
        }
        let Some(anchor) = shape.anchor else {
            // Nowhere to be, but its text still counts.
            if let Some(text) = self.take_text(shape).filter(|t| !t.is_blank()) {
                let (w, h) = self.deck.size;
                self.write_text_shape(out, &text, holder, Rect { left: 0, top: 0, right: w, bottom: h / 8 });
            }
            return;
        };
        let props = self.props(shape);
        let text = self.take_text(shape);
        let shown = |t: &Option<Text>| t.as_ref().is_some_and(|t| !t.is_blank());
        // Its look is written already, and what's left is text over it.
        let mut bare = false;
        if (136..=175).contains(&shape.kind) {
            if let Some(words) = props.text(prop::ART_TEXT) {
                self.write_word_art(out, shape, anchor, &props, &words);
                bare = true;
            }
        }
        let picture = match props.get(prop::PICTURE) {
            _ if bare => None,
            Some(number) => self.store.stored(self.package, number),
            None => props.data(prop::PICTURE).and_then(|d| self.store.inline(self.package, d)),
        };
        if let Some(name) = picture {
            let id = self.relations.to("image", &format!("../media/{name}"));
            self.write_picture(out, shape, anchor, &props, &id);
            bare = true;
        }
        if bare {
            if !shown(&text) {
                return;
            }
            // The text is a shape of its own, with its own id.
            self.ids.remove(&shape.id);
        }
        if is_line(shape.kind) && !shown(&text) {
            self.write_connector(out, shape, anchor, &props);
            return;
        }

        let own = holder.is_none_or(|h| !h.inherits);
        out.push_str(if paint::shows_background(&props) && !bare { "<p:sp useBgFill=\"1\"><p:nvSpPr>" } else { "<p:sp><p:nvSpPr>" });
        self.write_name(out, shape, &props);
        let _ = write!(
            out,
            "{}<p:nvPr>{}</p:nvPr></p:nvSpPr>",
            match (holder, shape.kind) {
                (Some(_), _) => "<p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr>",
                (None, 202) => "<p:cNvSpPr txBox=\"1\"/>",
                _ => "<p:cNvSpPr/>",
            },
            holder.map_or("", |h| h.tag.as_str())
        );
        out.push_str("<p:spPr>");
        self.write_place(out, shape, anchor);
        let r = upright(anchor, &props);
        out.push_str(&geometry(shape.kind, &props, r.width() as f64, r.height() as f64));
        if bare {
            out.push_str("<a:noFill/><a:ln><a:noFill/></a:ln>");
        } else {
            self.write_looks(out, shape, &props, own);
        }
        out.push_str("</p:spPr>");
        if text.is_some() || holder.is_some() {
            let text = text.unwrap_or_else(|| Text::of(role::OTHER, Vec::new()));
            self.write_body(out, "p:txBody", &text, if own { &props } else { &shape.props }, holder);
        }
        out.push_str("</p:sp>");
    }

    /// A shape's text: its own, or the one it names in the slide's list, which only one can show.
    fn take_text(&mut self, shape: &Shape<'a>) -> Option<Text<'a>> {
        let mut text = match text_of(shape)? {
            Source::Own(text) => text,
            Source::Outline(at, ruler) => {
                let mut text = self.texts.get_mut(at as usize)?.take()?;
                text.ruler = ruler.or(text.ruler);
                text
            }
        };
        text.margins = shape.props.data(prop::MODERN).and_then(|d| super::modern::margins(d, &text.units, &mut self.store.room));
        Some(text)
    }

    /// `p:cNvPr`: the shape's id, its name, its description and what clicking it does.
    fn write_name(&mut self, out: &mut String, shape: &Shape<'a>, props: &Props) {
        // A slide's footer comes from a shape on its master, which has no id here.
        let id = match self.ids.remove(&shape.id) {
            Some(id) => id,
            None => self.next_id(),
        };
        self.ids.insert(shape.id, id);
        let name = props.text(prop::NAME).unwrap_or_else(|| format!("{} {}", kind_name(shape), id - 1));
        let _ = write!(out, "<p:cNvPr id=\"{id}\" name=\"{}\"", escape(&name));
        if let Some(text) = props.text(prop::DESCRIPTION) {
            let _ = write!(out, " descr=\"{}\"", escape(&text));
        }
        if props.flag(prop::SHAPE_FLAGS, 0x2) == Some(true) {
            out.push_str(" hidden=\"1\"");
        }
        match shape.client().find_map(|r| Click::read(&r)).and_then(|c| self.click(&c)) {
            Some(link) => _ = write!(out, ">{link}</p:cNvPr>"),
            None => out.push_str("/>"),
        }
    }

    fn write_place(&self, out: &mut String, shape: &Shape, anchor: Rect) {
        let turn = turned(shape, &shape.props);
        out.push_str(&paint::placed_in("a:xfrm", self.units, upright(anchor, &shape.props), Some((turn, shape.flipped())), None));
    }

    /// Fill, line and shadow. A placeholder that has none of its own gets its master's.
    fn write_looks(&mut self, out: &mut String, shape: &Shape<'a>, props: &Props<'a>, all: bool) {
        let scheme = self.scheme;
        if is_line(shape.kind) {
            // Nothing inside a line to fill.
        } else if all || shape.props.has(0x0180..=0x01BF) {
            paint::write_fill(out, props, &scheme, self);
        }
        if all || shape.props.has(0x01C0..=0x01FF) {
            paint::write_line(out, "ln", props, &scheme, self);
        }
        if all || shape.props.has(0x0200..=0x023F) {
            paint::write_shadow(out, props, &scheme);
        }
    }

    fn write_picture(&mut self, out: &mut String, shape: &Shape<'a>, anchor: Rect, props: &Props<'a>, id: &str) {
        out.push_str("<p:pic><p:nvPicPr>");
        self.write_name(out, shape, props);
        let _ = write!(
            out,
            "<p:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"{id}\">"
        );
        let scheme = self.scheme;
        if let Some(clear) = props.get(prop::CLEAR_COLOR).and_then(|c| paint::color(props, &scheme, c, 0)) {
            out.push_str("<a:clrChange><a:clrFrom>");
            clear.write(out, None);
            out.push_str("</a:clrFrom><a:clrTo>");
            clear.write(out, Some(0));
            out.push_str("</a:clrTo></a:clrChange>");
        }
        if props.flag(prop::PICTURE_FLAGS, 0x4) == Some(true) {
            out.push_str("<a:grayscl/>");
        }
        if props.flag(prop::PICTURE_FLAGS, 0x2) == Some(true) {
            out.push_str("<a:biLevel thresh=\"50000\"/>");
        }
        let bright = props.int(prop::BRIGHTNESS).unwrap_or(0).clamp(-0x8000, 0x8000) as f64 / 32768.0;
        let contrast = match props.int(prop::CONTRAST).unwrap_or(0x1_0000).max(0) as f64 / 65536.0 {
            c if c <= 1.0 => c - 1.0,
            c => 1.0 - 1.0 / c,
        };
        if bright != 0.0 || contrast != 0.0 {
            let _ = write!(out, "<a:lum bright=\"{:.0}\" contrast=\"{:.0}\"/>", bright * 100_000.0, contrast * 100_000.0);
        }
        out.push_str("</a:blip><a:srcRect");
        for (name, id) in [("l", prop::CROP_LEFT), ("t", prop::CROP_TOP), ("r", prop::CROP_RIGHT), ("b", prop::CROP_BOTTOM)] {
            if let Some(v) = props.fixed(id).filter(|v| v.abs() > 0.000_005) {
                let _ = write!(out, " {name}=\"{:.0}\"", v.clamp(-100.0, 100.0) * 100_000.0);
            }
        }
        out.push_str("/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>");
        self.write_place(out, shape, anchor);
        let kind = if shape.kind == 75 { 1 } else { shape.kind };
        let r = upright(anchor, props);
        out.push_str(&geometry(kind, props, r.width() as f64, r.height() as f64));
        self.write_looks(out, shape, props, true);
        out.push_str("</p:spPr></p:pic>");
    }

    fn write_connector(&mut self, out: &mut String, shape: &Shape<'a>, anchor: Rect, props: &Props<'a>) {
        out.push_str("<p:cxnSp><p:nvCxnSpPr>");
        self.write_name(out, shape, props);
        out.push_str("<p:cNvCxnSpPr>");
        let ends = self.ends.get(&shape.id).filter(|_| shape.is_connector());
        for (tag, (to, site)) in ["stCxn", "endCxn"].into_iter().zip(ends.copied().unwrap_or_default()) {
            if let Some(id) = self.ids.get(&to).filter(|_| to != 0 && site < 64) {
                let _ = write!(out, "<a:{tag} id=\"{id}\" idx=\"{site}\"/>");
            }
        }
        out.push_str("</p:cNvCxnSpPr><p:nvPr/></p:nvCxnSpPr><p:spPr>");
        self.write_place(out, shape, anchor);
        let r = upright(anchor, props);
        out.push_str(&geometry(shape.kind, props, r.width() as f64, r.height() as f64));
        self.write_looks(out, shape, props, true);
        out.push_str("</p:spPr></p:cxnSp>");
    }

    fn write_group(&mut self, out: &mut String, shape: &Shape<'a>, group: &Group<'a>) {
        let anchor = shape.anchor.unwrap_or(group.bounds);
        if shape.props.get(prop::TABLE_FLAGS).is_some_and(|f| f & 1 != 0) && self.write_table(out, shape, group, anchor) {
            return;
        }
        let mut inside = String::new();
        // Shapes are placed in their group's own box, whatever its units. PowerPoint 2007 and later
        // use the ones DrawingML does, which are far larger numbers.
        let b = group.bounds;
        let largest = [b.left, b.top, b.right, b.bottom].into_iter().map(i32::unsigned_abs).max().unwrap_or(0);
        let units = if largest > 0x1_0000 { Units::Fine } else { Units::Master };
        let outer = std::mem::replace(&mut self.units, units);
        self.around += out.len();
        for s in &group.shapes {
            self.write_shape(&mut inside, s, None);
        }
        self.around -= out.len();
        self.units = outer;
        if inside.is_empty() {
            return;
        }
        out.push_str("<p:grpSp><p:nvGrpSpPr>");
        self.write_name(out, shape, &shape.props);
        let turn = turned(shape, &shape.props);
        let _ = write!(
            out,
            "<p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr>{}</p:grpSpPr>{inside}</p:grpSp>",
            paint::placed_in("a:xfrm", outer, upright(anchor, &shape.props), Some((turn, shape.flipped())), Some((units, b)))
        );
    }

    /// WordArt: text stretched to fill its shape. Its look is the shape's own fill and line.
    fn write_word_art(&mut self, out: &mut String, shape: &Shape<'a>, anchor: Rect, props: &Props<'a>, words: &str) {
        out.push_str("<p:sp><p:nvSpPr>");
        self.write_name(out, shape, props);
        out.push_str("<p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>");
        self.write_place(out, shape, anchor);
        let _ = write!(
            out,
            "<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/></p:spPr><p:txBody><a:bodyPr wrap=\"none\" lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\">\
             <a:prstTxWarp prst=\"{}\"><a:avLst/></a:prstTxWarp></a:bodyPr><a:lstStyle/>",
            warp(shape.kind)
        );
        let flag = |bit| props.flag(prop::ART_FLAGS, bit).unwrap_or(false) as u8;
        let size = (props.fixed(prop::ART_SIZE).unwrap_or(36.0).clamp(1.0, 4000.0) * 100.0) as u32;
        let align = ["ctr", "l", "ctr", "r", "just", "just"].get(props.get(prop::ART_ALIGN).unwrap_or(2) as usize).unwrap_or(&"ctr");
        let scheme = self.scheme;
        for line in words.split(['\r', '\n', '\u{b}']).filter(|l| !l.is_empty()) {
            if self.full(out) {
                break;
            }
            let _ = write!(
                out,
                "<a:p><a:pPr algn=\"{align}\"><a:buNone/></a:pPr><a:r><a:rPr sz=\"{size}\" b=\"{}\" i=\"{}\">",
                flag(0x20),
                flag(0x10)
            );
            paint::write_line(out, "ln", props, &scheme, self);
            paint::write_fill(out, props, &scheme, self);
            paint::write_shadow(out, props, &scheme);
            if let Some(font) = props.text(prop::ART_FONT) {
                let font = escape(&font).into_owned();
                let _ = write!(out, "<a:latin typeface=\"{font}\"/><a:ea typeface=\"{font}\"/><a:cs typeface=\"{font}\"/>");
            }
            let _ = write!(out, "</a:rPr><a:t>{}</a:t></a:r></a:p>", escape(line));
        }
        if !words.contains(|c| !matches!(c, '\r' | '\n' | '\u{b}')) {
            out.push_str("<a:p/>");
        }
        out.push_str("</p:txBody></p:sp>");
    }

    /// A shape a slide has because its master does: a footer, placed and styled by the layout. `mark`
    /// is what it shows where the master's shape has no text to say so.
    pub fn write_placed(&mut self, out: &mut String, shape: &Shape<'a>, holder: &Holder, mark: Mark) {
        let text = match text_of(shape) {
            Some(Source::Own(text)) if !text.is_blank() => text,
            _ => {
                let mut text = Text::of(role::OTHER, vec![b'*' as u16]);
                text.marks.push((0, mark));
                text
            }
        };
        let id = self.next_id();
        let _ = write!(
            out,
            "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Footer {}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr>{}</p:nvPr></p:nvSpPr><p:spPr/>",
            id - 1,
            holder.tag
        );
        self.write_body(out, "p:txBody", &text, &Props::default(), Some(holder));
        out.push_str("</p:sp>");
    }

    /// A text with no shape of its own.
    pub fn write_text_shape(&mut self, out: &mut String, text: &Text<'a>, holder: Option<&Holder>, at: Rect) {
        let id = self.next_id();
        let _ = write!(out, "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Text {}\"/>", id - 1);
        match holder {
            Some(h) => _ = write!(out, "<p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr>{}</p:nvPr></p:nvSpPr><p:spPr/>", h.tag),
            None => {
                let _ = write!(
                    out,
                    "<p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr><p:spPr>{}<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/></p:spPr>",
                    paint::placed("a:xfrm", at, None)
                );
            }
        }
        self.write_body(out, "p:txBody", text, &Props::default(), holder);
        out.push_str("</p:sp>");
    }

    // ---- text ----

    pub fn write_levels(&mut self, out: &mut String, now: &Levels, base: &Levels, count: usize) {
        let deck = self.deck;
        style::write_levels(out, &deck.fonts, now, base, count, &mut |n| self.bullet(n));
    }

    fn bullet(&mut self, number: u16) -> Option<String> {
        let data = self.deck.bullets.iter().find(|b| b.0 == number)?.1;
        let name = self.store.inline(self.package, data)?;
        Some(self.relations.to("image", &format!("../media/{name}")))
    }

    /// A text body (`tag`): its box's settings from `props`, then its paragraphs.
    pub fn write_body(&mut self, out: &mut String, tag: &str, text: &Text<'a>, props: &Props, holder: Option<&Holder>) {
        let own = holder.is_none_or(|h| !h.inherits);
        let _ = write!(out, "<{tag}><a:bodyPr");
        paint::body_attrs(out, props, own);
        match props.flag(prop::TEXT_FLAGS, 0x2) {
            Some(true) => out.push_str("><a:spAutoFit/></a:bodyPr>"),
            _ => out.push_str("/>"),
        }
        let deck = self.deck;
        let mut now = deck.styles(self.master)[text.role as usize].clone();
        if let Some(ruler) = &text.ruler {
            for (level, ruler) in now.iter_mut().zip(ruler) {
                level.0 = ruler.over(&level.0);
            }
        }
        // What the text would look like with nothing said: a placeholder's, or the deck's own style.
        let base = holder.map_or(&deck.plain[role::OTHER as usize], |h| &h.levels);
        out.push_str("<a:lstStyle>");
        // A master's footers pass on what's in their text, which is all that says it.
        let lead = self.lead.take();
        let outer = lead.as_ref().unwrap_or(&now);
        // Otherwise only the levels it uses.
        let used = |runs: &style::Runs| runs.paras.iter().map(|p| p.1.min(4) as usize + 1).max().unwrap_or(1);
        self.write_levels(out, outer, base, if lead.is_some() { 9 } else { used(&text.runs()) });
        out.push_str("</a:lstStyle>");
        self.write_paragraphs(out, text, &now, lead.as_ref().unwrap_or(&now));
        let _ = write!(out, "</{tag}>");
    }

    /// A text's paragraphs. `now` is how they look before their own formatting, and `base` as much of
    /// that as they get without saying so.
    pub fn write_paragraphs(&mut self, out: &mut String, text: &Text<'a>, now: &Levels, base: &Levels) {
        let deck = self.deck;
        let runs = text.runs();
        let mut paras = Walk::new(runs.paras.iter().map(|(n, level, para)| (*n, (*level, para))));
        let mut chars = Walk::new(runs.chars.iter().map(|(n, c)| (*n, c)));
        let mut languages = Walk::new(text.languages.iter().copied());
        let mut marks = text.marks.clone();
        marks.sort_by_key(|m| m.0);
        let mut marks = marks.into_iter().peekable();
        let mut clicks = text.clicks.clone();
        clicks.sort_by_key(|c| c.0);
        let mut clicks = clicks.into_iter().peekable();
        let mut link: (u32, Option<String>) = (0, None);

        let units = &text.units;
        let mut margins = text.margins.iter().flatten();
        let mut at = 0;
        while !self.full(out) {
            let end = units[at..].iter().position(|&u| u == 13).map_or(units.len(), |n| at + n);
            let (level, own) = paras.at(at).unwrap_or((0, &NO_PARA));
            let level = level.min(4) as usize;
            let mut own = own.over(&now[level].0);
            if let Some(Some((margin, indent))) = margins.next() {
                (own.margin, own.indent) = (Some(*margin), Some(*indent));
            }
            let (attrs, inner) = para_xml(&deck.fonts, &own, &base[level].0, &mut |n| self.bullet(n));
            out.push_str("<a:p>");
            if level > 0 || !attrs.is_empty() || !inner.is_empty() {
                let lvl = if level > 0 { format!(" lvl=\"{level}\"") } else { String::new() };
                let _ = write!(out, "<a:pPr{lvl}{attrs}>{inner}</a:pPr>");
            }
            let mut run = at;
            // Text in one look, not written yet: what comes next can look the same.
            let mut held: Option<(usize, String)> = None;
            // A run ends where its formatting, its language or its link does.
            while run < end {
                let own = chars.at(run).unwrap_or(&NO_CHARS);
                let lang = languages.at(run).flatten().or(deck.language).and_then(style::language_tag);
                while clicks.peek().is_some_and(|c| c.0 as usize <= run) {
                    let (_, to, click) = clicks.next().expect("one was there");
                    link = (to, self.click(&click));
                }
                let linked = run < link.0 as usize;
                let mut to = end.min(chars.end(run)).min(languages.end(run));
                if linked {
                    to = to.min(link.0 as usize);
                }
                if let Some(next) = clicks.peek() {
                    to = to.min(next.0 as usize);
                }
                while marks.peek().is_some_and(|m| (m.0 as usize) < run) {
                    marks.next();
                }
                let mark = match marks.peek() {
                    Some(&(place, mark)) if place as usize == run => {
                        to = run + 1;
                        Some(mark)
                    }
                    Some(&(place, _)) => {
                        to = to.min(place as usize);
                        None
                    }
                    None => None,
                };
                let look = own.over(&now[level].1);
                let inner = link.1.as_deref().filter(|_| linked).unwrap_or("");
                let mut props = String::new();
                write_chars(&mut props, &deck.fonts, "rPr", lang, &look, &base[level].1, inner);
                if mark.is_some() || held.as_ref().is_none_or(|h| h.1 != props) {
                    if let Some((from, look)) = held.take() {
                        write_run(out, &units[from..run], &look);
                    }
                }
                match mark {
                    Some(mark) => self.write_mark(out, mark, &props, lang.unwrap_or("")),
                    None => _ = held.get_or_insert((run, props)),
                }
                run = to;
            }
            if let Some((from, look)) = held {
                write_run(out, &units[from..end], &look);
            }
            let own = chars.at(end).unwrap_or(&NO_CHARS);
            let mut last = String::new();
            write_chars(&mut last, &deck.fonts, "endParaRPr", None, &own.over(&now[level].1), &base[level].1, "");
            if last != "<a:endParaRPr/>" {
                out.push_str(&last);
            }
            out.push_str("</a:p>");
            if end >= units.len() {
                return;
            }
            at = end + 1;
        }
    }

    /// A character that stands for a number, a date or a footer.
    fn write_mark(&mut self, out: &mut String, mark: Mark, props: &str, lang: &str) {
        let field = |out: &mut String, kind: &str, text: &str| {
            let id = if kind == "slidenum" { "B6F15528-21DE-4FAA-801E-634DDDAF4B2B" } else { "BB962C8B-B14F-4D97-AF65-F5344CB8AC3E" };
            let _ = write!(out, "<a:fld id=\"{{{id}}}\" type=\"{kind}\">{props}<a:t>{}</a:t></a:fld>", escape(text));
        };
        let date = |out: &mut String, format: u8| field(out, &format!("datetime{}", format.min(12) + 1), &self.now.text(format, lang));
        match mark {
            Mark::SlideNumber => field(out, "slidenum", &self.number.map_or("‹#›".into(), |n| n.to_string())),
            Mark::Date(format) => date(out, format),
            Mark::FooterDate => match self.footers.today {
                Some(format) => date(out, format),
                None => write_run(out, &self.footers.own_date.encode_utf16().collect::<Vec<_>>(), props),
            },
            Mark::Header => write_run(out, &self.footers.header.encode_utf16().collect::<Vec<_>>(), props),
            Mark::Footer => write_run(out, &self.footers.footer.as_deref().unwrap_or("").encode_utf16().collect::<Vec<_>>(), props),
        }
    }

    /// `a:hlinkClick` for what a click does.
    fn click(&mut self, click: &Click) -> Option<String> {
        const JUMPS: [&str; 7] = ["", "nextslide", "previousslide", "firstslide", "lastslide", "lastslideviewed", "endshow"];
        let jump = |n: usize| {
            let name = JUMPS.get(n).filter(|n| !n.is_empty())?;
            Some(format!("<a:hlinkClick r:id=\"\" action=\"ppaction://hlinkshowjump?jump={name}\"/>"))
        };
        match (click.action, click.to) {
            (3, _) if click.jump != 0 => return jump(click.jump as usize),
            (4, 0..=3) => return jump(click.to as usize + 1),
            (3 | 4 | 7, _) => {}
            _ => return None,
        }
        let target = self.deck.targets.get(&click.link)?;
        if target.file.is_empty() {
            // A slide, by its id, its number and its title.
            let id = target.place.split(',').next()?.trim().parse().ok()?;
            let name = format!("{}slide{}.xml", self.to_slides, self.slides.get(&id)?);
            let id = self.relations.to("slide", &name);
            return Some(format!("<a:hlinkClick r:id=\"{id}\" action=\"ppaction://hlinksldjump\"/>"));
        }
        let id = self.relations.web(&address(&with_scheme(&target.file), &target.place));
        Some(format!("<a:hlinkClick r:id=\"{id}\"/>"))
    }
}

/// How far a shape is turned, in degrees to the right. A mirrored one is stored turning left.
fn turned(shape: &Shape, props: &Props) -> f64 {
    let degrees = props.fixed(prop::ROTATION).unwrap_or(0.0);
    let (h, v) = shape.flipped();
    if h != v {
        -degrees
    } else {
        degrees
    }
}

/// An address someone typed, with what a browser would add.
fn with_scheme(file: &str) -> String {
    if file.starts_with("www.") {
        format!("http://{file}")
    } else if file.contains('@') && !file.contains([':', '/', '\\', ' ']) {
        format!("mailto:{file}")
    } else {
        file.to_string()
    }
}

/// A link's address, with what an address can't hold written the way it can.
fn address(file: &str, place: &str) -> String {
    let path = file.starts_with("\\\\") || file.as_bytes().get(1..3).is_some_and(|b| b[0] == b':' && matches!(b[1], b'\\' | b'/'));
    let mut out = String::from(if path { "file:///" } else { "" });
    let mut add = |text: &str, hash: bool| {
        for c in text.chars() {
            let kept = c.is_ascii_alphanumeric() || "-._~:/?[]@!$&'()*+,;=%\\".contains(c) || c == '#' && hash;
            if kept {
                out.push(c);
            } else {
                c.encode_utf8(&mut [0; 4]).bytes().for_each(|b| _ = write!(out, "%{b:02X}"));
            }
        }
    };
    add(file, place.is_empty());
    if !place.is_empty() {
        add("#", true);
        add(place, false);
    }
    out
}

/// Text in one look: runs, with a break wherever a line ends.
fn write_run(out: &mut String, units: &[u16], props: &str) {
    for (i, line) in units.split(|&u| u == 11).enumerate() {
        if i > 0 {
            let _ = write!(out, "<a:br>{props}</a:br>");
        }
        let text = String::from_utf16_lossy(line);
        let text = escape(&text);
        if !text.is_empty() {
            let _ = write!(out, "<a:r>{props}<a:t>{text}</a:t></a:r>");
        }
    }
}

const NO_PARA: Para = Para::NONE;
const NO_CHARS: Chars = Chars::NONE;

/// Goes along runs that each cover some characters.
struct Walk<T, I: Iterator<Item = (u32, T)>> {
    runs: I,
    now: Option<T>,
    end: usize,
}

impl<T: Copy, I: Iterator<Item = (u32, T)>> Walk<T, I> {
    fn new(runs: I) -> Self {
        Walk { runs, now: None, end: 0 }
    }

    /// The run a character is in. The last one goes on to the end.
    fn at(&mut self, place: usize) -> Option<T> {
        while place >= self.end {
            let Some((len, run)) = self.runs.next() else {
                self.end = usize::MAX;
                break;
            };
            self.end = self.end.saturating_add(len as usize);
            self.now = Some(run);
        }
        self.now
    }

    /// Where the run `place` is in ends.
    fn end(&self, place: usize) -> usize {
        self.end.max(place + 1)
    }
}

// ---- tables ----

/// The places of a table's columns or rows, joining ones a unit or two apart.
fn edges(mut all: Vec<i32>) -> Vec<i32> {
    all.sort_unstable();
    let mut out: Vec<i32> = Vec::new();
    for v in all {
        if out.last().is_none_or(|last| v.saturating_sub(*last) > 2) {
            out.push(v);
        }
    }
    out
}

fn nearest(edges: &[i32], v: i32) -> usize {
    let at = edges.partition_point(|e| *e < v);
    let off = |i: usize| edges.get(i).map_or(i64::MAX, |e| (*e as i64 - v as i64).abs());
    if at > 0 && off(at - 1) <= off(at) {
        at - 1
    } else {
        at
    }
}

struct Cell<'s, 'a> {
    shape: &'s Shape<'a>,
    col: usize,
    row: usize,
    cols: usize,
    rows: usize,
}

impl<'a> Part<'_, '_, 'a> {
    /// A table: a group of boxes for its cells and lines for their edges. False when they don't make
    /// one, and then it's written as the group it is.
    fn write_table(&mut self, out: &mut String, shape: &Shape<'a>, group: &Group<'a>, anchor: Rect) -> bool {
        let (lines, boxes): (Vec<_>, Vec<_>) =
            group.shapes.iter().filter(|s| s.anchor.is_some() && s.group.is_none()).partition(|s| is_line(s.kind));
        let place = |s: &Shape| s.anchor.unwrap_or_default();
        let xs = edges(boxes.iter().flat_map(|s| [place(s).left, place(s).right]).collect());
        let ys = edges(boxes.iter().flat_map(|s| [place(s).top, place(s).bottom]).collect());
        let (cols, rows) = (xs.len().saturating_sub(1), ys.len().saturating_sub(1));
        // PowerPoint's largest is 75 by 75.
        if boxes.is_empty() || cols == 0 || rows == 0 || cols.saturating_mul(rows) > 10_000 {
            return false;
        }
        let mut owners: Vec<Option<usize>> = vec![None; cols * rows];
        let mut cells = Vec::with_capacity(boxes.len());
        for s in &boxes {
            let r = place(s);
            let (col, row) = (nearest(&xs, r.left), nearest(&ys, r.top));
            let (right, bottom) = (nearest(&xs, r.right), nearest(&ys, r.bottom));
            if right <= col || bottom <= row {
                return false;
            }
            let cell = Cell { shape: s, col, row, cols: right - col, rows: bottom - row };
            for y in row..bottom {
                for owner in &mut owners[y * cols + col..y * cols + right] {
                    if owner.replace(cells.len()).is_some() {
                        // Cells over each other aren't a table.
                        return false;
                    }
                }
            }
            cells.push(cell);
        }

        // The line along each edge: above each row (and under the last), and left of each column.
        let mut above: Vec<Option<&Shape>> = vec![None; cols * (rows + 1)];
        let mut before: Vec<Option<&Shape>> = vec![None; (cols + 1) * rows];
        // The lines across each cell: down from its left, and up.
        let mut across: Vec<[Option<&Shape>; 2]> = vec![[None; 2]; cells.len()];
        for line in &lines {
            let r = place(line);
            let (l, t, right, b) = (nearest(&xs, r.left), nearest(&ys, r.top), nearest(&xs, r.right), nearest(&ys, r.bottom));
            if t == b {
                (l..right.min(cols)).for_each(|x| above[t * cols + x] = Some(line));
            } else if l == right {
                (t..b.min(rows)).for_each(|y| before[y * (cols + 1) + l] = Some(line));
            } else if let Some(cell) = owners.get(t * cols + l).copied().flatten() {
                let (h, v) = line.flipped();
                across[cell][(h != v) as usize] = Some(line);
            }
        }

        out.push_str("<p:graphicFrame><p:nvGraphicFramePr>");
        self.write_name(out, shape, &shape.props);
        let _ = write!(
            out,
            "<p:cNvGraphicFramePr><a:graphicFrameLocks noGrp=\"1\"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr>{}\
             <a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr{}>\
             <a:tableStyleId>{{2D5ABB26-0587-4C30-8999-92F81FD0307C}}</a:tableStyleId></a:tblPr><a:tblGrid>",
            paint::placed_in("p:xfrm", self.units, anchor, None, None),
            if shape.props.get(prop::TABLE_FLAGS).is_some_and(|f| f & 4 != 0) { " rtl=\"1\"" } else { "" }
        );
        // The group can be drawn at another size than its shapes' own.
        let scale = |size: i32, own: i32| if own > 0 { size as f64 / own as f64 } else { 1.0 };
        let (sx, sy) = (scale(anchor.width(), group.bounds.width()), scale(anchor.height(), group.bounds.height()));
        let units = self.units;
        let length = |a: i32, b: i32, by: f64| (units.emu(1000) as f64 / 1000.0 * b.saturating_sub(a) as f64 * by).round() as i64;
        for x in xs.windows(2) {
            let _ = write!(out, "<a:gridCol w=\"{}\"/>", length(x[0], x[1], sx));
        }
        out.push_str("</a:tblGrid>");
        for row in 0..rows {
            if self.full(out) {
                break;
            }
            let _ = write!(out, "<a:tr h=\"{}\">", length(ys[row], ys[row + 1], sy));
            for col in 0..cols {
                let Some((cell, across)) = owners[row * cols + col].map(|i| (&cells[i], across[i])) else {
                    out.push_str("<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p/></a:txBody><a:tcPr/></a:tc>");
                    continue;
                };
                out.push_str("<a:tc");
                for (name, span) in [("rowSpan", cell.rows), ("gridSpan", cell.cols)] {
                    if span > 1 && (row, col) == (cell.row, cell.col) {
                        let _ = write!(out, " {name}=\"{span}\"");
                    }
                }
                if col > cell.col {
                    out.push_str(" hMerge=\"1\"");
                }
                if row > cell.row {
                    out.push_str(" vMerge=\"1\"");
                }
                out.push('>');
                let props = self.props(cell.shape);
                let first = (row, col) == (cell.row, cell.col);
                self.write_cell_text(out, first.then_some(cell.shape));
                let edges = [
                    ("lnL", before[row * (cols + 1) + col]),
                    ("lnR", before[row * (cols + 1) + col + 1]),
                    ("lnT", above[row * cols + col]),
                    ("lnB", above[(row + 1) * cols + col]),
                ];
                self.write_cell(out, &props, edges, if first { across } else { [None; 2] });
                out.push_str("</a:tc>");
            }
            out.push_str("</a:tr>");
        }
        out.push_str("</a:tbl></a:graphicData></a:graphic></p:graphicFrame>");
        // Anything else in the group: another group, or a shape with no place.
        for s in group.shapes.iter().filter(|s| s.anchor.is_none() || s.group.is_some()) {
            self.write_shape(out, s, None);
        }
        true
    }

    fn write_cell_text(&mut self, out: &mut String, shape: Option<&Shape<'a>>) {
        out.push_str("<a:txBody><a:bodyPr/><a:lstStyle/>");
        match shape.and_then(|s| self.take_text(s)) {
            Some(text) => {
                let mut now = self.deck.styles(self.master)[text.role as usize].clone();
                if let Some(ruler) = &text.ruler {
                    for (level, ruler) in now.iter_mut().zip(ruler) {
                        level.0 = ruler.over(&level.0);
                    }
                }
                // Text in a cell starts from nothing, so it says everything.
                self.write_paragraphs(out, &text, &now, &Levels::default());
            }
            None => out.push_str("<a:p/>"),
        }
        out.push_str("</a:txBody>");
    }

    fn write_cell(&mut self, out: &mut String, props: &Props<'a>, edges: [(&str, Option<&Shape<'a>>); 4], across: [Option<&Shape<'a>>; 2]) {
        out.push_str("<a:tcPr");
        let margins = [
            ("marL", prop::TEXT_LEFT, 91440),
            ("marR", prop::TEXT_RIGHT, 91440),
            ("marT", prop::TEXT_TOP, 45720),
            ("marB", prop::TEXT_BOTTOM, 45720),
        ];
        for (name, id, default) in margins {
            let _ = write!(out, " {name}=\"{}\"", props.int(id).unwrap_or(default));
        }
        let mut body = String::new();
        paint::body_attrs(&mut body, props, true);
        // Of a text box's settings, a cell has these two.
        for name in ["vert=", "anchor=", "anchorCtr="] {
            if let Some(attr) = body.split(' ').find(|a| a.starts_with(name)) {
                let _ = write!(out, " {attr}");
            }
        }
        out.push_str(" horzOverflow=\"overflow\">");
        let scheme = self.scheme;
        for (tag, line) in edges {
            match line {
                Some(line) => {
                    let props = self.props(line);
                    paint::write_line(out, tag, &props, &scheme, self);
                }
                None => _ = write!(out, "<a:{tag}><a:noFill/></a:{tag}>"),
            }
        }
        for (tag, line) in ["lnTlToBr", "lnBlToTr"].into_iter().zip(across) {
            if let Some(line) = line {
                let props = self.props(line);
                paint::write_line(out, tag, &props, &scheme, self);
            }
        }
        paint::write_fill(out, props, &scheme, self);
        out.push_str("</a:tcPr>");
    }
}
