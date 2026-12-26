//! What's on a sheet besides its cells: shapes and pictures ([MS-ODRAW]), notes, and where charts are.
//!
//! A sheet keeps its drawing in pieces. After each one comes the record that says what the shape at its
//! end is (`Obj`), or its text (`TxO`), so those are found by how much of the drawing was read before.

use std::collections::HashMap;
use std::fmt::Write;

use office_legacy::color::DEFAULT_SCHEME;
use office_legacy::geometry::{geometry, is_line, warp};
use office_legacy::package::{Relations, LARGEST_PART};
use office_legacy::paint::{self, Pattern, Pictures};
use office_legacy::picture::{self, Store};
use office_legacy::records::{kind, records, u16_at, u32_at, Bytes};
use office_legacy::shape::{prop, Drawing, Group, Props, Rect, Shape};
use office_legacy::xml::{escape, Units};

use super::super::book::*;
use super::super::chart::{self, solid, Chart};
use super::super::place::{digit, Corner, Grid};
use super::biff::{id, utf16, Rec, Recs};
use super::look::Looks;
use super::Globals;

/// What `Obj` says a shape is ([MS-XLS] 2.5.143).
const CHART: u16 = 5;
const NOTE: u16 = 0x19;

struct Object {
    kind: u16,
    id: u16,
    /// The record, for a control.
    data: Vec<u8>,
    /// Where its chart starts in the stream.
    chart: Option<usize>,
}

#[derive(Default)]
struct Words {
    text: String,
    runs: Vec<(u16, u16)>,
    /// Left, center, right and so on, from 1, and the same from the top.
    across: u16,
    down: u16,
    turned: u16,
}

/// A note before its text is found.
struct Noted {
    row: u32,
    col: u32,
    visible: bool,
    object: u16,
    author: String,
    text: Option<String>,
}

#[derive(Default)]
pub struct Drawn {
    drawing: Vec<u8>,
    /// By how much of the drawing came before them.
    objects: HashMap<usize, Object>,
    words: HashMap<usize, Words>,
    last: Option<usize>,
    notes: Vec<Noted>,
    /// Charts of Excel 5 and 95, whose objects have their place themselves.
    old: Vec<([u16; 8], Option<usize>)>,
}

/// Colors by their place in the palette, made plain ones.
pub fn own_colors(props: &mut Props, looks: &Looks) {
    for id in [prop::FILL_COLOR, prop::FILL_BACK, prop::LINE_COLOR, prop::LINE_BACK, prop::SHADOW_COLOR, prop::CLEAR_COLOR] {
        let Some(value) = props.get(id).filter(|v| v >> 24 == 8) else { continue };
        let rgb = match value & 0xFF {
            // What tips are shown in.
            80 => Some([255, 255, 225]),
            n => looks.rgb(n as u16),
        };
        let [r, g, b] = rgb.unwrap_or(if matches!(id, prop::FILL_COLOR | prop::FILL_BACK) { [255; 3] } else { [0; 3] });
        props.put(id, u32::from_le_bytes([r, g, b, 0]));
    }
}

impl Drawn {
    /// Notes where the chart of the last object starts.
    pub fn chart(&mut self, at: usize) {
        if let Some(object) = self.last.and_then(|l| self.objects.get_mut(&l)) {
            object.chart.get_or_insert(at);
        } else if let Some(old) = self.old.last_mut() {
            old.1.get_or_insert(at);
        }
    }

    pub fn record<'a>(&mut self, globals: &Globals<'a>, rec: Rec<'a>, recs: &mut Recs<'a>, sheet: &mut Sheet, parts: &mut Parts) {
        match rec.id {
            id::DRAWING => self.drawing.extend(recs.whole(rec)),
            id::OBJECT if globals.version == 8 => {
                let (kind, id) = (u16_at(rec.data, 4).unwrap_or(0), u16_at(rec.data, 6).unwrap_or(0));
                self.last = Some(self.drawing.len());
                self.objects.insert(
                    self.drawing.len(),
                    Object { kind, id, data: if matches!(kind, 7 | 0xB..=0x14) { rec.data.to_vec() } else { Vec::new() }, chart: None },
                );
                // More of the drawing can follow in place of a record of its own.
                while let Some(more) = recs.next_if(id::CONTINUE) {
                    self.drawing.extend(more.data);
                }
            }
            id::OBJECT if globals.version == 5 => {
                if u16_at(rec.data, 4) == Some(CHART) {
                    let anchor = std::array::from_fn(|n| u16_at(rec.data, 10 + n * 2).unwrap_or(0));
                    self.old.push((anchor, None));
                }
            }
            id::TEXT_OBJECT => {
                let at = self.drawing.len();
                let words = self.words(rec, recs);
                self.words.insert(at, words);
            }
            id::NOTE => _ = self.note(globals, rec.data),
            id::BACKGROUND => {
                let data = recs.whole(rec);
                sheet.background = background(&data, parts);
            }
            _ => {}
        }
    }

    fn words<'a>(&mut self, rec: Rec<'a>, recs: &mut Recs<'a>) -> Words {
        let short = |at: usize| u16_at(rec.data, at).unwrap_or(0);
        let flags = short(0);
        let mut out = Words { across: flags >> 1 & 7, down: flags >> 4 & 7, turned: short(2), ..Words::default() };
        let (mut left, mut runs) = (short(10) as usize, short(12) as usize);
        while left > 0 {
            let Some(more) = recs.next_if(id::CONTINUE) else { return out };
            let Some((wide, bytes)) = more.data.split_first() else { continue };
            let text: String = if wide & 1 != 0 {
                utf16(&bytes[..bytes.len().min(left * 2)])
            } else {
                bytes[..bytes.len().min(left)].iter().map(|b| *b as char).collect()
            };
            left -= text.encode_utf16().count().clamp(1, left);
            out.text.push_str(&text);
        }
        while runs > 0 {
            let Some(more) = recs.next_if(id::CONTINUE) else { break };
            runs -= more.data.len().clamp(1, runs);
            out.runs
                .extend(more.data.as_chunks::<8>().0.iter().map(|r| (u16::from_le_bytes([r[0], r[1]]), u16::from_le_bytes([r[2], r[3]]))));
        }
        while let Some(more) = recs.next_if(id::CONTINUE) {
            self.drawing.extend(more.data);
        }
        out
    }

    fn note(&mut self, globals: &Globals, d: &[u8]) -> Option<()> {
        let mut data = Bytes(d);
        let (row, col, flags) = (data.u16()? as u32, data.u16()? as u32, data.u16()?);
        if globals.version < 8 {
            // Its text is here, and goes on in others that say they have no row.
            let text = globals.letters.decode(data.0);
            match self.notes.last_mut().and_then(|n| n.text.as_mut()).filter(|_| row == 0xFFFF) {
                Some(last) => last.push_str(&text),
                None => self.notes.push(Noted { row, col, visible: false, object: 0, author: String::new(), text: Some(text) }),
            }
            return Some(());
        }
        let object = data.u16()?;
        let author = globals.letters.counted(&mut data, false).unwrap_or_default();
        self.notes.push(Noted { row, col, visible: flags & 2 != 0, object, author, text: None });
        Some(())
    }

    pub fn finish(mut self, globals: &Globals, sheet: &mut Sheet, book: &mut Book, parts: &mut Parts, store: &mut Store) {
        let notes = std::mem::take(&mut self.notes);
        let grid = Grid::new(sheet, digit(book));
        let mut writer = Writer {
            globals,
            drawn: &self,
            grid: &grid,
            book,
            parts,
            store,
            relations: Relations::default(),
            defaults: Props::default(),
            last_id: 0,
            boxes: HashMap::new(),
            controls: Vec::new(),
            around: 0,
        };
        let defaults = records(&globals.pictures).next().and_then(|r| r.child(kind::PROPS));
        if let Some(d) = defaults {
            writer.defaults.read(&d);
        }
        let mut xml = String::new();
        if let Some(container) = records(&self.drawing).find(|r| r.kind == kind::SLIDE_DRAWING) {
            for shape in &Drawing::of(&container).shapes {
                writer.anchored(&mut xml, shape);
            }
        }
        for (anchor, at) in &self.old {
            writer.old_chart(&mut xml, *anchor, *at);
        }
        let Writer { boxes, controls, relations, .. } = writer;
        sheet.controls = controls;
        if !xml.is_empty() {
            sheet.drawing = Some(Linked { xml, relations });
        }
        for n in notes {
            let found = boxes.get(&n.object);
            let mut text = match (&n.text, found.and_then(|b| self.words.get(&b.words?))) {
                (Some(text), _) => Text::plain(text.clone()),
                (None, Some(w)) => globals.looks.rich(&w.text, &w.runs),
                _ => Text::default(),
            };
            text.0.retain(|p| !p.0.is_empty());
            if text.is_empty() {
                text = Text::plain("");
            }
            let anchor = found.map(|b| pixels(&b.corners));
            let (author, color) = (n.author, found.and_then(|b| b.color));
            sheet.notes.push(Note { row: n.row, col: n.col, author, text, visible: n.visible, anchor, color });
        }
    }
}

/// Two corners as VML has them: columns, rows, and pixels into them.
fn pixels([a, b]: &[Corner; 2]) -> [u32; 8] {
    let px = |v: i64| (v / 9525) as u32;
    [a.col, px(a.x), a.row, px(a.y), b.col, px(b.x), b.row, px(b.y)]
}

/// A picture behind the cells: a bitmap without its file's header.
fn background(d: &[u8], parts: &mut Parts) -> Option<String> {
    let mut data = Bytes(d);
    let (format, _, size) = (data.u16()?, data.u16()?, data.u32()?);
    let bitmap = data.take((size as usize).min(data.0.len()))?;
    let header = u32_at(bitmap, 0)?;
    if format != 9 || !matches!(header, 12 | 40) {
        return None;
    }
    let depth = if header == 12 { u16_at(bitmap, 10)? } else { u16_at(bitmap, 14)? };
    let colors = if depth <= 8 { 1u32 << depth } else { 0 };
    let mut file = b"BM".to_vec();
    file.extend((bitmap.len() as u32 + 14).to_le_bytes());
    file.extend([0; 4]);
    file.extend((14 + header + colors * if header == 12 { 3 } else { 4 }).to_le_bytes());
    file.extend(bitmap);
    parts.backgrounds += 1;
    let name = format!("background{}.bmp", parts.backgrounds);
    parts.package.media(&name, "bmp", &file).ok()?;
    Some(format!("../media/{name}"))
}

/// A note's shape: where its text is, its corners and its color.
struct Box_ {
    words: Option<usize>,
    corners: [Corner; 2],
    color: Option<[u8; 3]>,
}

struct Writer<'w, 'a, 'g> {
    globals: &'w Globals<'g>,
    drawn: &'w Drawn,
    grid: &'w Grid,
    book: &'w mut Book,
    parts: &'w mut Parts,
    store: &'w mut Store<'a>,
    relations: Relations,
    /// What shapes have that say nothing.
    defaults: Props<'w>,
    last_id: u32,
    boxes: HashMap<u16, Box_>,
    controls: Vec<Control>,
    /// How much is written around the group being written.
    around: usize,
}

impl Pictures for Writer<'_, '_, '_> {
    fn picture(&mut self, props: &Props, id: u16) -> Option<String> {
        let name = self.store.stored(&mut self.parts.package, props.get(id)?)?;
        Some(self.relations.to("image", &format!("../media/{name}")))
    }

    fn pattern(&mut self, props: &Props, id: u16, front: [u8; 3], back: [u8; 3]) -> Option<Pattern> {
        let dots = picture::dots(&self.store.get(props.get(id)?)?)?;
        if let Some(name) = picture::pattern_name(dots) {
            return Some(Pattern::Preset(name));
        }
        let name = self.store.pattern(&mut self.parts.package, dots, front, back)?;
        Some(Pattern::Picture(self.relations.to("image", &format!("../media/{name}"))))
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

/// The box a shape is drawn in before it's turned. One nearer to lying on its side is stored with the
/// box it has then.
fn upright(r: Rect, props: &Props) -> Rect {
    if !(45.0..135.0).contains(&props.fixed(prop::ROTATION).unwrap_or(0.0).rem_euclid(180.0)) {
        return r;
    }
    let (w, h) = (r.width() as i64, r.height() as i64);
    let (left, top) = (r.left as i64 + (w - h) / 2, r.top as i64 + (h - w) / 2);
    let fit = |v: i64| v.clamp(i32::MIN as i64 / 4, i32::MAX as i64 / 4) as i32;
    Rect { left: fit(left), top: fit(top), right: fit(left + h), bottom: fit(top + w) }
}

impl<'w> Writer<'w, '_, '_> {
    /// How far into the drawing a shape's own record ends. `inside` is empty, but knows where it is.
    fn offset(&self, inside: &[u8]) -> Option<usize> {
        let at = (inside.as_ptr() as usize).checked_sub(self.drawn.drawing.as_ptr() as usize)?;
        (at <= self.drawn.drawing.len()).then_some(at)
    }

    fn object(&self, shape: &Shape) -> Option<&'w Object> {
        self.drawn.objects.get(&self.offset(shape.client)?)
    }

    fn text(&self, shape: &Shape) -> Option<&'w Words> {
        self.drawn.words.get(&self.offset(shape.text_box?)?).filter(|w| !w.text.trim().is_empty())
    }

    fn full(&self, out: &str) -> bool {
        self.around + out.len() > LARGEST_PART / 2 || self.last_id > 65_000
    }

    fn next_id(&mut self) -> u32 {
        self.last_id += 1;
        self.last_id + 1
    }

    /// A shape with its place on the sheet.
    fn anchored(&mut self, out: &mut String, shape: &Shape) {
        if self.full(out) {
            return;
        }
        let at = |n: usize| u16_at(shape.anchor_data, n * 2);
        let Some(flags) = at(0).filter(|_| shape.anchor_data.len() >= 18) else { return };
        let corner = |n: usize| {
            let get = |i: usize| at(n + i).unwrap_or(0) as u32;
            self.grid.share(get(0), get(1) as f64 / 1024.0, get(2), get(3) as f64 / 256.0)
        };
        let corners = [corner(1), corner(5)];
        let object = self.object(shape);
        if let Some(Object { kind: NOTE, id, .. }) = object {
            let mut props = shape.props.clone();
            own_colors(&mut props, &self.globals.looks);
            let color = props.get(prop::FILL_COLOR).filter(|c| c >> 24 == 0).map(|c| [c as u8, (c >> 8) as u8, (c >> 16) as u8]);
            let words = shape.text_box.and_then(|t| self.offset(t));
            self.boxes.insert(*id, Box_ { words, corners, color });
            return;
        }
        if let Some(Object { kind: kind @ (7 | 0xB..=0x14), data, .. }) = object {
            let words = self.text(shape);
            let text = words.map(|w| self.globals.looks.rich(&w.text, &w.runs)).unwrap_or_default();
            let align = words.map_or((0, 0), |w| (w.across, w.down));
            let shown = shape.props.flag(prop::SHAPE_FLAGS, 0x2) != Some(true);
            self.controls.extend(super::control::read(self.globals, *kind, data, &text, align, pixels(&corners)).filter(|_| shown));
            return;
        }
        let rect = self.grid.rect(&corners);
        let mut inside = String::new();
        self.around += out.len();
        self.shape(&mut inside, shape, rect, false);
        self.around -= out.len();
        if inside.is_empty() {
            return;
        }
        let moves = match flags & 3 {
            0 => "",
            2 => " editAs=\"oneCell\"",
            _ => " editAs=\"absolute\"",
        };
        self.grid.anchor(out, moves, &corners, &inside);
    }

    fn old_chart(&mut self, out: &mut String, a: [u16; 8], at: Option<usize>) {
        let corner = |n: usize| self.grid.share(a[n] as u32, a[n + 1] as f64 / 1024.0, a[n + 2] as u32, a[n + 3] as f64 / 256.0);
        let corners = [corner(0), corner(4)];
        let mut inside = String::new();
        self.chart(&mut inside, at, "", None);
        if !inside.is_empty() {
            self.grid.anchor(out, "", &corners, &inside);
        }
    }

    fn chart(&mut self, out: &mut String, at: Option<usize>, xfrm: &str, name: Option<String>) -> Option<()> {
        let mut recs = Recs::new(self.globals.stream, at?);
        recs.next();
        let chart = super::chart::read(self.globals, recs, self.book)?;
        let target = chart.keep(self.parts);
        let id = self.next_id();
        let name = name.unwrap_or_else(|| format!("Chart {}", id - 1));
        out.push_str(&chart::frame(&mut self.relations, &target, id, &name, xfrm));
        Some(())
    }

    /// Writes a shape in `rect`, in DrawingML's units, or in its group's own.
    fn shape(&mut self, out: &mut String, shape: &Shape, rect: Rect, grouped: bool) {
        if self.full(out) {
            return;
        }
        let mut props = shape.props.over(&self.defaults);
        own_colors(&mut props, &self.globals.looks);
        let place = |tag: &str| {
            let turn = (turned(shape, &props), shape.flipped());
            paint::placed_in(tag, Units::Fine, upright(rect, &props), Some(turn), None)
        };
        if let Some(group) = &shape.group {
            self.group(out, shape, group, rect, &props);
            return;
        }
        let object = self.object(shape).map(|o| (o.kind, o.chart));
        match object {
            Some((CHART, at)) => {
                let xfrm = if grouped { place("xdr:xfrm") } else { String::new() };
                self.chart(out, at, &xfrm, props.text(prop::NAME));
                return;
            }
            // Controls in a group, which a new file can't have.
            Some((7 | 0xB..=0x14 | NOTE, _)) => return,
            _ if shape.kind == 201 => return,
            _ => {}
        }
        let words = self.text(shape);
        if (136..=175).contains(&shape.kind) {
            if let Some(words) = props.text(prop::ART_TEXT) {
                self.word_art(out, shape, &props, &words, &place("a:xfrm"));
                return;
            }
        }
        let r = upright(rect, &props);
        let (w, h) = (r.width() as f64, r.height() as f64);
        let picture = props.get(prop::PICTURE).and_then(|n| self.store.stored(&mut self.parts.package, n));
        if let Some(name) = picture {
            let id = self.relations.to("image", &format!("../media/{name}"));
            self.picture(out, shape, &props, &id, &place("a:xfrm"), (w, h));
            return;
        }
        // A picture that can't be shown.
        if shape.kind == 75 && words.is_none() {
            return;
        }
        let line = is_line(shape.kind) && words.is_none();
        let (open, close) = if line {
            ("<xdr:cxnSp macro=\"\"><xdr:nvCxnSpPr>", "<xdr:cNvCxnSpPr/></xdr:nvCxnSpPr><xdr:spPr>")
        } else if shape.kind == 202 {
            ("<xdr:sp macro=\"\" textlink=\"\"><xdr:nvSpPr>", "<xdr:cNvSpPr txBox=\"1\"/></xdr:nvSpPr><xdr:spPr>")
        } else {
            ("<xdr:sp macro=\"\" textlink=\"\"><xdr:nvSpPr>", "<xdr:cNvSpPr/></xdr:nvSpPr><xdr:spPr>")
        };
        out.push_str(open);
        self.name(out, shape, &props);
        out.push_str(close);
        out.push_str(&place("a:xfrm"));
        out.push_str(&geometry(shape.kind, &props, w, h));
        if !is_line(shape.kind) {
            paint::write_fill(out, &props, &DEFAULT_SCHEME, self);
        }
        paint::write_line(out, "ln", &props, &DEFAULT_SCHEME, self);
        paint::write_shadow(out, &props, &DEFAULT_SCHEME);
        out.push_str("</xdr:spPr>");
        if let Some(words) = words {
            self.body(out, words, &mut props);
        }
        out.push_str(if line { "</xdr:cxnSp>" } else { "</xdr:sp>" });
    }

    fn name(&mut self, out: &mut String, shape: &Shape, props: &Props) {
        let id = self.next_id();
        let name = props.text(prop::NAME).unwrap_or_else(|| {
            let kind = match shape.kind {
                _ if shape.group.is_some() => "Group",
                1 => "Rectangle",
                3 => "Oval",
                20 => "Line",
                32..=40 => "Connector",
                75 => "Picture",
                202 => "Text Box",
                _ => "Shape",
            };
            format!("{kind} {}", id - 1)
        });
        let _ = write!(out, "<xdr:cNvPr id=\"{id}\" name=\"{}\"", escape(&name));
        if let Some(text) = props.text(prop::DESCRIPTION) {
            let _ = write!(out, " descr=\"{}\"", escape(&text));
        }
        if props.flag(prop::SHAPE_FLAGS, 0x2) == Some(true) {
            out.push_str(" hidden=\"1\"");
        }
        out.push_str("/>");
    }

    fn group(&mut self, out: &mut String, shape: &Shape, group: &Group, rect: Rect, props: &Props) {
        let mut inside = String::new();
        self.around += out.len();
        for s in &group.shapes {
            if let Some(rect) = s.anchor {
                self.shape(&mut inside, s, rect, true);
            }
        }
        self.around -= out.len();
        if inside.is_empty() {
            return;
        }
        out.push_str("<xdr:grpSp><xdr:nvGrpSpPr>");
        self.name(out, shape, props);
        let turn = Some((turned(shape, props), shape.flipped()));
        let xfrm = paint::placed_in("a:xfrm", Units::Fine, upright(rect, props), turn, Some((Units::Fine, group.bounds)));
        let _ = write!(out, "<xdr:cNvGrpSpPr/></xdr:nvGrpSpPr><xdr:grpSpPr>{xfrm}</xdr:grpSpPr>{inside}</xdr:grpSp>");
    }

    fn picture(&mut self, out: &mut String, shape: &Shape, props: &Props, id: &str, xfrm: &str, (w, h): (f64, f64)) {
        out.push_str("<xdr:pic><xdr:nvPicPr>");
        self.name(out, shape, props);
        let _ = write!(
            out,
            "<xdr:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></xdr:cNvPicPr></xdr:nvPicPr><xdr:blipFill><a:blip r:embed=\"{id}\">"
        );
        if let Some(clear) = props.get(prop::CLEAR_COLOR).and_then(|c| paint::color(props, &DEFAULT_SCHEME, c, 0)) {
            out.push_str("<a:clrChange><a:clrFrom>");
            clear.write(out, None);
            out.push_str("</a:clrFrom><a:clrTo>");
            clear.write(out, Some(0));
            out.push_str("</a:clrTo></a:clrChange>");
        }
        for (bit, tag) in [(0x4, "<a:grayscl/>"), (0x2, "<a:biLevel thresh=\"50000\"/>")] {
            if props.flag(prop::PICTURE_FLAGS, bit) == Some(true) {
                out.push_str(tag);
            }
        }
        out.push_str("</a:blip><a:srcRect");
        for (name, id) in [("l", prop::CROP_LEFT), ("t", prop::CROP_TOP), ("r", prop::CROP_RIGHT), ("b", prop::CROP_BOTTOM)] {
            if let Some(v) = props.fixed(id).filter(|v| v.abs() > 0.000_005) {
                let _ = write!(out, " {name}=\"{:.0}\"", v.clamp(-100.0, 100.0) * 100_000.0);
            }
        }
        let _ = write!(out, "/><a:stretch><a:fillRect/></a:stretch></xdr:blipFill><xdr:spPr>{xfrm}");
        out.push_str(&geometry(if shape.kind == 75 { 1 } else { shape.kind }, props, w, h));
        // Unlike a shape, a picture has none of these unless it says so.
        if shape.props.flag(prop::FILL_FLAGS, 0x10) == Some(true) {
            paint::write_fill(out, props, &DEFAULT_SCHEME, self);
        }
        if shape.props.flag(prop::LINE_FLAGS, 0x8) == Some(true) {
            paint::write_line(out, "ln", props, &DEFAULT_SCHEME, self);
        }
        out.push_str("</xdr:spPr></xdr:pic>");
    }

    /// Text stretched to fill its shape. Its look is the shape's own fill and line.
    fn word_art(&mut self, out: &mut String, shape: &Shape, props: &Props, words: &str, xfrm: &str) {
        out.push_str("<xdr:sp macro=\"\" textlink=\"\"><xdr:nvSpPr>");
        self.name(out, shape, props);
        let _ = write!(
            out,
            "<xdr:cNvSpPr/></xdr:nvSpPr><xdr:spPr>{xfrm}<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/></xdr:spPr>\
             <xdr:txBody><a:bodyPr wrap=\"none\" lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\"><a:prstTxWarp prst=\"{}\"><a:avLst/></a:prstTxWarp>\
             </a:bodyPr><a:lstStyle/>",
            warp(shape.kind)
        );
        let flag = |bit| props.flag(prop::ART_FLAGS, bit).unwrap_or(false) as u8;
        let size = (props.fixed(prop::ART_SIZE).unwrap_or(36.0).clamp(1.0, 4000.0) * 100.0) as u32;
        for line in words.split(['\r', '\n', '\u{b}']).take(1000) {
            let _ = write!(
                out,
                "<a:p><a:pPr algn=\"ctr\"/><a:r><a:rPr lang=\"en-US\" sz=\"{size}\" b=\"{}\" i=\"{}\">",
                flag(0x20),
                flag(0x10)
            );
            paint::write_line(out, "ln", props, &DEFAULT_SCHEME, self);
            paint::write_fill(out, props, &DEFAULT_SCHEME, self);
            if let Some(font) = props.text(prop::ART_FONT) {
                let _ = write!(out, "<a:latin typeface=\"{}\"/>", escape(&font));
            }
            let _ = write!(out, "</a:rPr><a:t>{}</a:t></a:r></a:p>", escape(line));
        }
        out.push_str("</xdr:txBody></xdr:sp>");
    }

    fn body(&self, out: &mut String, words: &Words, props: &mut Props) {
        props.put(
            prop::TEXT_ANCHOR,
            match words.down {
                2 => 1,
                3 => 2,
                _ => 0,
            },
        );
        if let Some(flow) = [None, Some(5), Some(2), Some(3)].get(words.turned as usize).copied().flatten() {
            props.put(prop::TEXT_FLOW, flow);
        }
        out.push_str("<xdr:txBody><a:bodyPr");
        paint::body_attrs(out, props, true);
        out.push_str("/><a:lstStyle/>");
        let looks = &self.globals.looks;
        let align = ["l", "l", "ctr", "r", "just", "l", "l", "dist"][words.across as usize & 7];
        let text = looks.rich(&words.text, &words.runs);
        let _ = write!(out, "<a:p><a:pPr algn=\"{align}\"/>");
        for (piece, font) in &text.0 {
            let font = font.and_then(|f| self.book.styles.fonts.list.get(f as usize));
            for (n, line) in piece.split('\n').enumerate() {
                if n > 0 {
                    let _ = write!(out, "</a:p><a:p><a:pPr algn=\"{align}\"/>");
                }
                let line = line.trim_matches('\r');
                if line.is_empty() {
                    continue;
                }
                out.push_str("<a:r><a:rPr lang=\"en-US\"");
                if let Some(f) = font {
                    let _ = write!(out, " sz=\"{}\" b=\"{}\" i=\"{}\"", (f.size * 5).clamp(100, 400_000), f.bold as u8, f.italic as u8);
                    match f.underline {
                        0 => {}
                        2 | 0x22 => out.push_str(" u=\"dbl\""),
                        _ => out.push_str(" u=\"sng\""),
                    }
                    if f.strike {
                        out.push_str(" strike=\"sngStrike\"");
                    }
                    let face = escape(&f.name).into_owned();
                    out.push('>');
                    if let Some(Color::Rgb(c)) = f.color {
                        out.push_str(&solid(c));
                    }
                    let _ = write!(out, "<a:latin typeface=\"{face}\"/><a:cs typeface=\"{face}\"/></a:rPr>");
                } else {
                    out.push_str("/>");
                }
                let _ = write!(out, "<a:t>{}</a:t></a:r>", escape(line));
            }
        }
        out.push_str("</a:p></xdr:txBody>");
    }
}

/// A sheet that's one chart: a drawing with nothing else.
pub fn chart_sheet(sheet: &mut Sheet, chart: Chart, parts: &mut Parts) {
    let target = chart.keep(parts);
    let mut relations = Relations::default();
    let frame = chart::frame(&mut relations, &target, 2, "Chart 1", "");
    let xml = format!(
        "<xdr:absoluteAnchor><xdr:pos x=\"0\" y=\"0\"/><xdr:ext cx=\"9296400\" cy=\"6070600\"/>{frame}<xdr:clientData/></xdr:absoluteAnchor>"
    );
    sheet.drawing = Some(Linked { xml, relations });
}
