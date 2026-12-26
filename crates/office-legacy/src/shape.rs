//! Drawings: a slide's shapes, each with its place and its properties ([MS-ODRAW]).

use crate::records::{i32_at, kind, records, u16_at, u32_at, Bytes, Record, Records};

/// How deep groups may nest. PowerPoint's own files stay far under it.
const DEEPEST: usize = 48;

/// Properties by number ([MS-ODRAW] 2.3).
pub mod prop {
    pub const ROTATION: u16 = 0x0004;
    pub const TEXT_LEFT: u16 = 0x0081;
    pub const TEXT_TOP: u16 = 0x0082;
    pub const TEXT_RIGHT: u16 = 0x0083;
    pub const TEXT_BOTTOM: u16 = 0x0084;
    pub const WRAP: u16 = 0x0085;
    pub const TEXT_ANCHOR: u16 = 0x0087;
    pub const TEXT_FLOW: u16 = 0x0088;
    pub const TEXT_DIRECTION: u16 = 0x0089;
    /// How many columns, and the space between them. The specification calls both unused.
    pub const COLUMNS: u16 = 0x008C;
    pub const COLUMN_GAP: u16 = 0x008D;
    pub const TEXT_FLAGS: u16 = 0x00BF;
    pub const ART_TEXT: u16 = 0x00C0;
    pub const ART_ALIGN: u16 = 0x00C2;
    pub const ART_SIZE: u16 = 0x00C3;
    pub const ART_FONT: u16 = 0x00C5;
    pub const ART_FLAGS: u16 = 0x00FF;
    pub const CROP_TOP: u16 = 0x0100;
    pub const CROP_BOTTOM: u16 = 0x0101;
    pub const CROP_LEFT: u16 = 0x0102;
    pub const CROP_RIGHT: u16 = 0x0103;
    pub const PICTURE: u16 = 0x0104;
    pub const CLEAR_COLOR: u16 = 0x0107;
    pub const CONTRAST: u16 = 0x0108;
    pub const BRIGHTNESS: u16 = 0x0109;
    pub const PICTURE_FLAGS: u16 = 0x013F;
    pub const GEO_LEFT: u16 = 0x0140;
    pub const GEO_TOP: u16 = 0x0141;
    pub const GEO_RIGHT: u16 = 0x0142;
    pub const GEO_BOTTOM: u16 = 0x0143;
    pub const SHAPE_PATH: u16 = 0x0144;
    pub const VERTICES: u16 = 0x0145;
    pub const SEGMENTS: u16 = 0x0146;
    pub const ADJUST: u16 = 0x0147;
    pub const GUIDES: u16 = 0x0156;
    pub const TEXT_RECTS: u16 = 0x0157;
    pub const GEO_FLAGS: u16 = 0x017F;
    pub const FILL_TYPE: u16 = 0x0180;
    pub const FILL_COLOR: u16 = 0x0181;
    pub const FILL_OPACITY: u16 = 0x0182;
    pub const FILL_BACK: u16 = 0x0183;
    pub const FILL_BACK_OPACITY: u16 = 0x0184;
    pub const FILL_PICTURE: u16 = 0x0186;
    pub const FILL_ANGLE: u16 = 0x018B;
    pub const FILL_FOCUS: u16 = 0x018C;
    pub const FILL_TO_LEFT: u16 = 0x018D;
    pub const FILL_TO_TOP: u16 = 0x018E;
    pub const FILL_TO_RIGHT: u16 = 0x018F;
    pub const FILL_TO_BOTTOM: u16 = 0x0190;
    pub const FILL_STOPS: u16 = 0x0197;
    pub const FILL_FLAGS: u16 = 0x01BF;
    pub const LINE_COLOR: u16 = 0x01C0;
    pub const LINE_OPACITY: u16 = 0x01C1;
    pub const LINE_BACK: u16 = 0x01C2;
    pub const LINE_TYPE: u16 = 0x01C4;
    pub const LINE_PICTURE: u16 = 0x01C5;
    pub const LINE_WIDTH: u16 = 0x01CB;
    pub const LINE_STYLE: u16 = 0x01CD;
    pub const LINE_DASH: u16 = 0x01CE;
    pub const LINE_CUSTOM_DASH: u16 = 0x01CF;
    pub const LINE_START: u16 = 0x01D0;
    pub const LINE_END: u16 = 0x01D1;
    pub const LINE_START_WIDTH: u16 = 0x01D2;
    pub const LINE_START_LENGTH: u16 = 0x01D3;
    pub const LINE_END_WIDTH: u16 = 0x01D4;
    pub const LINE_END_LENGTH: u16 = 0x01D5;
    pub const LINE_JOIN: u16 = 0x01D6;
    pub const LINE_CAP: u16 = 0x01D7;
    pub const LINE_FLAGS: u16 = 0x01FF;
    pub const SHADOW_COLOR: u16 = 0x0201;
    pub const SHADOW_OPACITY: u16 = 0x0204;
    pub const SHADOW_X: u16 = 0x0205;
    pub const SHADOW_Y: u16 = 0x0206;
    pub const SHADOW_SOFTNESS: u16 = 0x021C;
    pub const SHADOW_FLAGS: u16 = 0x023F;
    pub const MASTER_SHAPE: u16 = 0x0301;
    pub const NAME: u16 = 0x0380;
    pub const DESCRIPTION: u16 = 0x0381;
    /// How close text may come to it, in Word.
    pub const GAP_LEFT: u16 = 0x0384;
    pub const GAP_TOP: u16 = 0x0385;
    pub const GAP_RIGHT: u16 = 0x0386;
    pub const GAP_BOTTOM: u16 = 0x0387;
    /// Which side it's at in Word, and of what.
    pub const PLACE_H: u16 = 0x038F;
    pub const PLACE_H_FROM: u16 = 0x0390;
    pub const PLACE_V: u16 = 0x0391;
    pub const PLACE_V_FROM: u16 = 0x0392;
    pub const RULE_SHARE: u16 = 0x0393;
    pub const TABLE_FLAGS: u16 = 0x039F;
    pub const MODERN: u16 = 0x03A9;
    pub const SHAPE_FLAGS: u16 = 0x03BF;
    pub const IN_LINE_FLAGS: u16 = 0x053F;
}

#[derive(Clone, Copy)]
enum Value<'a> {
    Plain(u32),
    /// Data after the list, for what doesn't fit in it.
    Data(&'a [u8]),
}

/// A shape's properties, by number. The last list to set one wins.
#[derive(Clone, Default)]
pub struct Props<'a>(Vec<(u16, Value<'a>)>);

impl<'a> Props<'a> {
    /// Adds a list (`OfficeArtRGFOPTE`): six bytes for each property, then the data of the longer ones.
    pub fn read(&mut self, record: &Record<'a>) {
        let count = (record.instance as usize).min(record.data.len() / 6);
        let mut data = Bytes(&record.data[count * 6..]);
        for entry in record.data[..count * 6].as_chunks::<6>().0 {
            let (id, value) = (u16::from_le_bytes([entry[0], entry[1]]), u32::from_le_bytes([entry[2], entry[3], entry[4], entry[5]]));
            let value = if id & 0x8000 == 0 {
                Value::Plain(value)
            } else {
                let len = (value as usize).saturating_add(uncounted_header(id & 0x3FFF, data.0, value)).min(data.0.len());
                Value::Data(data.take(len).unwrap_or(&[]))
            };
            self.set(id & 0x3FFF, value);
        }
    }

    /// Properties that say only that these flags are off.
    pub fn off(flags: &[(u16, u32)]) -> Props<'a> {
        let mut out = Props::default();
        flags.iter().for_each(|(id, bit)| out.set(*id, Value::Plain(bit << 16)));
        out
    }

    /// Plain values, for a shape that isn't from an old file.
    pub fn of(values: impl IntoIterator<Item = (u16, i32)>) -> Props<'a> {
        let mut out = Props::default();
        values.into_iter().for_each(|(id, v)| out.set(id, Value::Plain(v as u32)));
        out
    }

    fn set(&mut self, id: u16, value: Value<'a>) {
        match self.0.binary_search_by_key(&id, |p| p.0) {
            Ok(at) => {
                self.0[at].1 = match (value, self.0[at].1) {
                    // Flags count one by one.
                    (Value::Plain(new), Value::Plain(old)) if id & 0x3F == 0x3F => {
                        let set = new >> 16;
                        Value::Plain((old | new) & 0xFFFF_0000 | (old & !set | new & set) & 0xFFFF)
                    }
                    _ => value,
                }
            }
            // There are far fewer properties than this. A master shape's are copied for each shape that has it.
            Err(at) if self.0.len() < 512 => self.0.insert(at, (id, value)),
            Err(_) => {}
        }
    }

    /// Sets one, for a format that has these properties in a way of its own.
    pub fn put(&mut self, id: u16, value: u32) {
        self.set(id, Value::Plain(value));
    }

    pub fn put_data(&mut self, id: u16, data: &'a [u8]) {
        self.set(id, Value::Data(data));
    }

    fn value(&self, id: u16) -> Option<Value<'a>> {
        self.0.binary_search_by_key(&id, |p| p.0).ok().map(|at| self.0[at].1)
    }

    pub fn has(&self, ids: std::ops::RangeInclusive<u16>) -> bool {
        let at = self.0.partition_point(|p| p.0 < *ids.start());
        self.0.get(at).is_some_and(|p| ids.contains(&p.0))
    }

    pub fn get(&self, id: u16) -> Option<u32> {
        match self.value(id)? {
            Value::Plain(v) => Some(v),
            Value::Data(_) => None,
        }
    }

    pub fn int(&self, id: u16) -> Option<i32> {
        self.get(id).map(|v| v as i32)
    }

    /// A 16.16 fixed-point number.
    pub fn fixed(&self, id: u16) -> Option<f64> {
        self.int(id).map(|v| v as f64 / 65536.0)
    }

    pub fn data(&self, id: u16) -> Option<&'a [u8]> {
        match self.value(id)? {
            Value::Data(d) => Some(d),
            Value::Plain(_) => None,
        }
    }

    pub fn text(&self, id: u16) -> Option<String> {
        self.data(id).map(crate::records::utf16).filter(|t| !t.is_empty())
    }

    /// One of the flags kept together in a number: its upper half says which of the lower half count.
    pub fn flag(&self, id: u16, bit: u32) -> Option<bool> {
        self.get(id).filter(|v| v & bit << 16 != 0).map(|v| v & bit != 0)
    }

    /// These properties, and `base`'s where they say nothing.
    pub fn over(&self, base: &Props<'a>) -> Props<'a> {
        let mut out = base.clone();
        for &(id, value) in &self.0 {
            out.set(id, value);
        }
        out
    }
}

/// Some files leave an array's own header out of its length. Its count says so.
fn uncounted_header(id: u16, data: &[u8], len: u32) -> usize {
    use prop::*;
    let arrays = [VERTICES, SEGMENTS, GUIDES, TEXT_RECTS, FILL_STOPS, LINE_CUSTOM_DASH];
    let full = || Some(u16_at(data, 0)? as u32 * u16_at(data, 4).map(|n| if n == 0xFFF0 { 4 } else { n as u32 })?);
    if len > 0 && arrays.contains(&id) && full() == Some(len) {
        6
    } else {
        0
    }
}

/// An array in a property's data (`IMsoArray`): its elements, each `size` bytes long.
pub fn array(data: &[u8]) -> Option<(usize, impl Iterator<Item = &[u8]>)> {
    let size = match u16_at(data, 4)? {
        // Eight bytes cut to the four that matter.
        0xFFF0 => 4,
        n => n as usize,
    };
    let count = u16_at(data, 0)? as usize;
    (size > 0).then(|| (size, data[6..].chunks_exact(size).take(count)))
}

/// A box on the slide, or in a group's own units.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        self.right.saturating_sub(self.left)
    }

    pub fn height(&self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }

    /// The box with its sides the right way round, and none so far out that sums with it overflow.
    fn ordered(self) -> Rect {
        let fit = |v: i32| v.clamp(-(1 << 28), 1 << 28);
        Rect {
            left: fit(self.left.min(self.right)),
            top: fit(self.top.min(self.bottom)),
            right: fit(self.left.max(self.right)),
            bottom: fit(self.top.max(self.bottom)),
        }
    }
}

pub struct Shape<'a> {
    pub id: u32,
    pub kind: u16,
    flags: u32,
    pub props: Props<'a>,
    pub anchor: Option<Rect>,
    /// The anchor as the file has it. Excel's says which cells it's over.
    pub anchor_data: &'a [u8],
    pub client: &'a [u8],
    pub text_box: Option<&'a [u8]>,
    pub group: Option<Group<'a>>,
}

pub struct Group<'a> {
    /// The box its shapes' places are in.
    pub bounds: Rect,
    pub shapes: Vec<Shape<'a>>,
}

impl<'a> Shape<'a> {
    pub fn deleted(&self) -> bool {
        self.flags & 0x8 != 0
    }

    pub fn flipped(&self) -> (bool, bool) {
        (self.flags & 0x40 != 0, self.flags & 0x80 != 0)
    }

    pub fn is_connector(&self) -> bool {
        self.flags & 0x100 != 0
    }

    /// The records PowerPoint keeps with a shape.
    pub fn client(&self) -> Records<'a> {
        records(self.client)
    }

    /// Which placeholder it is ([MS-PPT] 2.13.21), and its place in the slide's list of them.
    pub fn placeholder(&self) -> Option<(u8, u32)> {
        let atom = self.client().find(|r| r.kind == kind::PLACEHOLDER)?;
        let (position, id) = (u32_at(atom.data, 0)?, *atom.data.get(4)?);
        (position != u32::MAX && id != 0).then_some((id, position))
    }

    /// Which footer it is, on a slide whose footers are shapes of its own, as PowerPoint 2007 saves them.
    pub fn footer(&self) -> Option<u8> {
        self.client().find(|r| r.kind == kind::FOOTER_PLACEHOLDER)?.data.first().copied()
    }

    /// One shape, from its own record.
    pub fn read(record: &Record<'a>) -> Option<Shape<'a>> {
        let atom = record.child(kind::SHAPE_ATOM)?;
        let mut shape = Shape {
            id: u32_at(atom.data, 0)?,
            kind: atom.instance,
            flags: u32_at(atom.data, 4)?,
            props: Props::default(),
            anchor: None,
            anchor_data: &[],
            client: &[],
            text_box: None,
            group: None,
        };
        for r in record.children() {
            match r.kind {
                kind::PROPS | kind::PROPS_2 | kind::PROPS_3 => shape.props.read(&r),
                kind::ANCHOR => {
                    shape.anchor_data = r.data;
                    let at =
                        |i: usize| if r.data.len() >= 16 { i32_at(r.data, i * 4) } else { u16_at(r.data, i * 2).map(|v| v as i16 as i32) };
                    shape.anchor =
                        (|| Some(Rect { top: at(0)?, left: at(1)?, right: at(2)?, bottom: at(3)? }.ordered()))().or(shape.anchor);
                }
                kind::CHILD_ANCHOR => shape.anchor = rect(r.data).map(Rect::ordered).or(shape.anchor),
                kind::CLIENT_DATA => shape.client = r.data,
                kind::TEXT_BOX => shape.text_box = Some(r.data),
                _ => {}
            }
        }
        Some(shape)
    }

    /// A group: its first shape is the group itself.
    fn read_group(record: &Record<'a>, depth: usize) -> Option<Shape<'a>> {
        let mut children = record.children();
        let first = children.next().filter(|r| r.kind == kind::SHAPE)?;
        let mut shape = Shape::read(&first)?;
        let bounds = first.child(kind::GROUP_BOUNDS).and_then(|r| rect(r.data)).unwrap_or_default();
        // A shape whose length is damaged can hold the ones after it.
        let swallowed = |r: Record<'a>| {
            if r.kind == kind::SHAPE { r.children() } else { records(&[]) }.filter(|r| matches!(r.kind, kind::SHAPE | kind::GROUP))
        };
        let shapes = children.flat_map(|r| std::iter::once(r).chain(swallowed(r)));
        shape.group = Some(Group { bounds, shapes: shapes.filter_map(|r| read_any(&r, depth + 1)).collect() });
        Some(shape)
    }
}

fn read_any<'a>(record: &Record<'a>, depth: usize) -> Option<Shape<'a>> {
    match record.kind {
        kind::SHAPE => Shape::read(record),
        kind::GROUP if depth < DEEPEST => Shape::read_group(record, depth),
        _ => None,
    }
    .filter(|s| !s.deleted())
}

pub fn rect(data: &[u8]) -> Option<Rect> {
    Some(Rect { left: i32_at(data, 0)?, top: i32_at(data, 4)?, right: i32_at(data, 8)?, bottom: i32_at(data, 12)? })
}

/// The box a shape is drawn in before it's turned. One that ends up nearer to lying on its side is
/// stored with the box it has then: from 45 degrees up to 135, and the same on the other side.
pub fn upright(r: Rect, props: &Props) -> Rect {
    if !(45.0..135.0).contains(&props.fixed(prop::ROTATION).unwrap_or(0.0).rem_euclid(180.0)) {
        return r;
    }
    let (w, h) = (r.width() as i64, r.height() as i64);
    let left = r.left as i64 + (w - h) / 2;
    let top = r.top as i64 + (h - w) / 2;
    let fit = |v: i64| v.clamp(i32::MIN as i64 / 4, i32::MAX as i64 / 4) as i32;
    Rect { left: fit(left), top: fit(top), right: fit(left + h), bottom: fit(top + w) }
}

/// How far a shape is turned, in degrees to the right. A mirrored one is stored turning left.
pub fn turned(shape: &Shape, props: &Props) -> f64 {
    let degrees = props.fixed(prop::ROTATION).unwrap_or(0.0);
    let (h, v) = shape.flipped();
    if h != v {
        -degrees
    } else {
        degrees
    }
}

/// A line from one shape to another: its own number, then for each end the shape and which of its
/// points it's held at.
pub struct Connection {
    pub line: u32,
    pub start: (u32, u32),
    pub end: (u32, u32),
}

/// What's drawn on a slide or a master.
#[derive(Default)]
pub struct Drawing<'a> {
    pub shapes: Vec<Shape<'a>>,
    pub background: Option<Props<'a>>,
    pub connections: Vec<Connection>,
}

impl<'a> Drawing<'a> {
    /// The drawing in a slide's record.
    pub fn read(slide: &Record<'a>) -> Drawing<'a> {
        slide.child(kind::DRAWING).and_then(|d| d.child(kind::SLIDE_DRAWING)).map(|d| Drawing::of(&d)).unwrap_or_default()
    }

    /// A drawing from its own record (`OfficeArtDgContainer`), as Word and Excel keep it.
    pub fn of(drawing: &Record<'a>) -> Drawing<'a> {
        let mut out = Drawing::default();
        for r in drawing.children() {
            match r.kind {
                kind::GROUP => {
                    if let Some(all) = Shape::read_group(&r, 0).and_then(|s| s.group) {
                        out.shapes.extend(all.shapes);
                    }
                }
                kind::SHAPE => {
                    if let Some(shape) = Shape::read(&r).filter(|s| s.flags & 0x400 != 0) {
                        out.background.get_or_insert(shape.props);
                    }
                }
                kind::SOLVER => out.connections.extend(r.children().filter(|r| r.kind == kind::CONNECTION).filter_map(|r| {
                    let at = |i: usize| u32_at(r.data, i * 4);
                    Some(Connection { start: (at(1)?, at(4)?), end: (at(2)?, at(5)?), line: at(3)? })
                })),
                _ => {}
            }
        }
        out
    }
}
