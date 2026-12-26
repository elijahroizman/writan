//! LibreOffice's own metafile (StarView's), as an Enhanced Metafile that Office shows. It's how
//! LibreOffice keeps the pictures of charts and formulas.
//!
//! Both are lists of drawing steps. This one's have their colors and fonts set by steps before them,
//! and can change what a unit is on the way. Clipping is left out.

/// How deep pictures in the picture may go.
const DEEPEST: usize = 4;
/// The largest metafile to write.
const MOST: usize = 64 << 20;

type Point = (i32, i32);

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let out = self.data.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(out)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn i32(&mut self) -> Option<i32> {
        self.u32().map(|v| v as i32)
    }

    fn point(&mut self) -> Option<Point> {
        Some((self.i32()?, self.i32()?))
    }

    /// A part that says how long it is: its version, and what's in it.
    fn part(&mut self) -> Option<(u16, Reader<'a>)> {
        let version = self.u16()?;
        let size = self.u32()? as usize;
        Some((version, Reader { data: self.take(size.min(self.data.len() - self.at))?, at: 0 }))
    }

    fn wide(&mut self, n: usize) -> Option<Vec<u16>> {
        self.take(n.checked_mul(2)?).map(|b| b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect())
    }

    fn bytes(&mut self) -> Option<String> {
        let n = self.u16()? as usize;
        self.take(n).map(|b| String::from_utf8_lossy(b).into_owned())
    }

    fn words(&mut self) -> Option<Vec<u16>> {
        let n = self.u16()? as usize;
        self.wide(n)
    }

    fn polygon(&mut self) -> Option<Vec<Point>> {
        let n = self.u16()? as usize;
        (0..n).map(|_| self.point()).collect()
    }

    /// One whose points can be the handles of curves, which come out as short lines.
    fn curved(&mut self) -> Option<Vec<Point>> {
        let (_, mut part) = self.part()?;
        let points = part.polygon()?;
        if part.u8() != Some(1) {
            return Some(points);
        }
        let flags = part.take(points.len())?;
        let mut out: Vec<Point> = Vec::with_capacity(points.len());
        let mut i = 0;
        while i < points.len() {
            let handles = flags.get(i) == Some(&2) && flags.get(i + 1) == Some(&2);
            let (true, Some(&from), Some(&to)) = (handles, out.last(), points.get(i + 2)) else {
                out.push(points[i]);
                i += 1;
                continue;
            };
            let (a, b) = (points[i], points[i + 1]);
            for step in 1..=12 {
                let t = step as f64 / 12.0;
                let u = 1.0 - t;
                let at = |p: fn(Point) -> i32| {
                    let [f, a, b, t2] = [from, a, b, to].map(|q| p(q) as f64);
                    (u * u * u * f + 3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t * t2).round() as i32
                };
                out.push((at(|p| p.0), at(|p| p.1)));
            }
            i += 3;
        }
        Some(out)
    }

    /// Several polygons. From version 2 on, those with curves come once more after the rest.
    fn polygons(&mut self, curves: bool) -> Option<Vec<Vec<Point>>> {
        let n = self.u16()? as usize;
        let mut out: Vec<Vec<Point>> = (0..n).map(|_| self.polygon()).collect::<Option<_>>()?;
        if curves {
            for _ in 0..self.u16().unwrap_or(0) {
                let i = self.u16()? as usize;
                let curved = self.curved()?;
                *out.get_mut(i)? = curved;
            }
        }
        Some(out)
    }

    /// How wide a line is, and its dashes.
    fn line(&mut self) -> Option<(i32, Vec<i32>)> {
        let (version, mut part) = self.part()?;
        let style = part.u16()?;
        let width = part.i32()?;
        let mut dashes = Vec::new();
        if version >= 2 && style == 2 {
            let (long, length) = (part.u16()?, part.i32()?);
            let (short, dot) = (part.u16()?, part.i32()?);
            let gap = part.i32()?;
            for (count, length) in [(long, length), (short, dot)] {
                (0..count.min(4)).for_each(|_| dashes.extend([length, gap]));
            }
        }
        Some((width, dashes))
    }

    /// The color in the middle of a gradient.
    fn gradient(&mut self) -> Option<[u8; 3]> {
        let (_, mut part) = self.part()?;
        part.u16()?;
        let mut color = || {
            let kind = part.u16()?;
            if kind & 0x8000 == 0 {
                return Some([0; 3]);
            }
            Some([(part.u16()? >> 8) as u8, (part.u16()? >> 8) as u8, (part.u16()? >> 8) as u8])
        };
        let (a, b): ([u8; 3], [u8; 3]) = (color()?, color()?);
        Some(std::array::from_fn(|i| ((a[i] as u16 + b[i] as u16) / 2) as u8))
    }
}

/// From the file's units to thousandths of a millimeter.
#[derive(Clone, Copy)]
struct Units {
    scale: (f64, f64),
    /// Added before scaling.
    origin: (f64, f64),
    /// Added after.
    place: (f64, f64),
}

impl Units {
    fn read(reader: &mut Reader, before: Option<&Units>) -> Option<Units> {
        let (_, mut part) = reader.part()?;
        let unit = part.u16()?;
        let origin = part.point()?;
        let mut share = || {
            let (n, d) = part.point()?;
            Some(if d == 0 { 1.0 } else { n as f64 / d as f64 })
        };
        let (x, y) = (share()?, share()?);
        let each = match unit {
            0 => 10.0,
            1 => 100.0,
            2 => 1000.0,
            3 => 10_000.0,
            4 => 25.4,
            5 => 254.0,
            6 => 2540.0,
            7 => 25_400.0,
            8 => 25_400.0 / 72.0,
            9 => 25_400.0 / 1440.0,
            // On top of the one before.
            13 => {
                let b = before?;
                return Some(Units {
                    scale: (b.scale.0 * x, b.scale.1 * y),
                    origin: (b.origin.0 / x.abs().max(1e-9) + origin.0 as f64, b.origin.1 / y.abs().max(1e-9) + origin.1 as f64),
                    place: b.place,
                });
            }
            _ => 25_400.0 / 96.0,
        };
        let place = before.map_or((0.0, 0.0), |b| b.place);
        Some(Units { scale: (each * x, each * y), origin: (origin.0 as f64, origin.1 as f64), place })
    }

    fn point(&self, p: Point) -> Point {
        let at = |v: i32, o: f64, s: f64, to: f64| ((v as f64 + o) * s + to).round().clamp(-1e9, 1e9) as i32;
        (at(p.0, self.origin.0, self.scale.0, self.place.0), at(p.1, self.origin.1, self.scale.1, self.place.1))
    }

    fn length(&self, v: i32) -> i32 {
        (v as f64 * self.scale.0.abs()).round().clamp(-1e9, 1e9) as i32
    }
}

#[derive(Clone, PartialEq)]
struct Font {
    name: String,
    height: i32,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    /// Tenths of a degree, turning left.
    turn: i16,
    /// Text in it is kept as Unicode.
    wide: bool,
}

/// How things are drawn from here on.
#[derive(Clone)]
struct State {
    line: Option<[u8; 3]>,
    fill: Option<[u8; 3]>,
    text: [u8; 3],
    align: u16,
    font: Font,
    units: Units,
}

type Pen = (Option<[u8; 3]>, i32, Vec<i32>);

struct Writer {
    out: Vec<u8>,
    records: u32,
    pen: Option<Pen>,
    brush: Option<Option<[u8; 3]>>,
    font: Option<Font>,
    text: Option<([u8; 3], u16)>,
}

fn words(values: impl IntoIterator<Item = i32>) -> Vec<u8> {
    values.into_iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn ink([r, g, b]: [u8; 3]) -> i32 {
    i32::from_le_bytes([r, g, b, 0])
}

impl Writer {
    fn record(&mut self, kind: i32, data: &[u8]) {
        let padded = data.len().next_multiple_of(4);
        self.out.extend(kind.to_le_bytes());
        self.out.extend((padded as u32 + 8).to_le_bytes());
        self.out.extend(data);
        self.out.resize(self.out.len() + padded - data.len(), 0);
        self.records += 1;
    }

    /// Puts something new in one of the three places for a pen, a brush and a font.
    fn object(&mut self, place: i32, plain: i32, kind: i32, data: Option<Vec<u8>>, used: bool) {
        if used {
            self.record(37, &words([plain]));
            self.record(40, &words([place]));
        }
        if let Some(data) = data {
            self.record(kind, &[words([place]), data].concat());
            self.record(37, &words([place]));
        }
    }

    fn line(&mut self, color: Option<[u8; 3]>, width: i32, dashes: Vec<i32>) {
        let pen = (color, width.max(20), dashes);
        if self.pen.as_ref() == Some(&pen) {
            return;
        }
        let nothing = 0x8000_0008u32 as i32;
        let used = self.pen.as_ref().is_some_and(|p| p.0.is_some());
        let data = color.map(|c| {
            // As wide as it says, with flat ends.
            let style = 0x1_0000 | 0x200 | if pen.2.is_empty() { 0 } else { 7 };
            words([0, 0, 0, 0, style, pen.1, 0, ink(c), 0, pen.2.len() as i32].into_iter().chain(pen.2.iter().map(|d| (*d).max(1))))
        });
        if data.is_none() && !used {
            self.record(37, &words([nothing]));
        }
        self.object(1, nothing, 95, data, used);
        self.pen = Some(pen);
    }

    fn fill(&mut self, color: Option<[u8; 3]>) {
        if self.brush == Some(color) {
            return;
        }
        let nothing = 0x8000_0005u32 as i32;
        let used = self.brush.flatten().is_some();
        if color.is_none() && !used {
            self.record(37, &words([nothing]));
        }
        self.object(2, nothing, 39, color.map(|c| words([0, ink(c), 0])), used);
        self.brush = Some(color);
    }

    fn shape(&mut self, kind: i32, points: Vec<Point>) {
        let all = points.into_iter().flat_map(|p| [p.0, p.1]);
        self.record(kind, &words(all));
    }

    fn polygon(&mut self, points: &[Point], closed: bool) {
        if points.len() < 2 {
            return;
        }
        let head = bounds(points.iter()).into_iter().chain([points.len() as i32]);
        let data = words(head.chain(points.iter().flat_map(|p| [p.0, p.1])));
        self.record(if closed { 3 } else { 4 }, &data);
    }

    fn polygons(&mut self, all: &[Vec<Point>]) {
        let all: Vec<&Vec<Point>> = all.iter().filter(|p| p.len() > 1).collect();
        if let [one] = all[..] {
            return self.polygon(one, true);
        }
        if all.is_empty() {
            return;
        }
        let count: usize = all.iter().map(|p| p.len()).sum();
        let head = bounds(all.iter().flat_map(|p| p.iter())).into_iter().chain([all.len() as i32, count as i32]);
        let sizes = all.iter().map(|p| p.len() as i32);
        self.record(8, &words(head.chain(sizes).chain(all.iter().flat_map(|p| p.iter()).flat_map(|p| [p.0, p.1]))));
    }

    /// Text at a point, with how far each letter is from the next.
    fn text(&mut self, state: &State, at: Point, text: &[u16], steps: Option<Vec<i32>>) {
        if text.is_empty() {
            return;
        }
        if self.font.as_ref() != Some(&state.font) {
            let f = &state.font;
            let mut data = words([-f.height.max(1), 0, f.turn as i32, f.turn as i32, if f.bold { 700 } else { 400 }]);
            data.extend([f.italic as u8, f.underline as u8, f.strike as u8, 1, 0, 0, 0, 0]);
            let mut name: Vec<u16> = f.name.encode_utf16().take(31).collect();
            name.resize(32, 0);
            data.extend(name.iter().flat_map(|c| c.to_le_bytes()));
            // The rest says more about the font than anyone needs.
            data.resize(320, 0);
            let used = self.font.is_some();
            self.object(3, 0x8000_000Du32 as i32, 82, Some(data), used);
            self.font = Some(f.clone());
        }
        if self.text != Some((state.text, state.align)) {
            self.record(24, &words([ink(state.text)]));
            self.record(22, &words([[0, 24, 8][(state.align as usize).min(2)]]));
            self.text = Some((state.text, state.align));
        }
        let steps = steps.unwrap_or_else(|| vec![state.font.height / 2; text.len()]);
        let string = (text.len() * 2).next_multiple_of(4);
        let mut data = words([0, 0, -1, -1, 1]);
        data.extend((100.0f32 / 26.458).to_le_bytes().repeat(2));
        data.extend(words([at.0, at.1, text.len() as i32, 76, 0, 0, 0, -1, -1, 76 + string as i32]));
        data.extend(text.iter().flat_map(|c| c.to_le_bytes()));
        data.resize(68 + string, 0);
        data.extend(words(steps));
        self.record(84, &data);
    }
}

fn bounds<'a>(points: impl Iterator<Item = &'a Point>) -> [i32; 4] {
    points.fold([i32::MAX, i32::MAX, i32::MIN, i32::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)])
}

pub fn to_emf(data: &[u8]) -> Option<Vec<u8>> {
    let mut w = Writer { out: Vec::new(), records: 0, pen: None, brush: None, font: None, text: None };
    let mut reader = Reader { data, at: 0 };
    let (units, size, count) = head(&mut reader)?;
    let (from, to) = (units.point((0, 0)), units.point(size));
    let from = (from.0.min(to.0), from.1.min(to.1));
    let (width, height) = ((to.0 - from.0).max(1), (to.1 - from.1).max(1));
    // It starts at its own corner, wherever that is.
    let units = Units { place: (-(from.0 as f64), -(from.1 as f64)), ..units };
    // A screen's dots, 96 to an inch.
    let dots = |v: i32| (v as f64 * 96.0 / 25_400.0).ceil().max(1.0) as i32;
    w.record(17, &words([8]));
    w.record(10, &words([0, 0]));
    w.record(9, &words([width, height]));
    w.record(12, &words([0, 0]));
    w.record(11, &words([dots(width), dots(height)]));
    w.record(18, &words([1]));
    play(&mut reader, count, units, &mut w, 0);
    if w.records <= 6 {
        return None;
    }
    w.record(14, &words([0, 16, 20]));

    let all = w.out.len() + 108;
    let mut out = words([1, 108, 0, 0, dots(width), dots(height), 0, 0, width / 10, height / 10]);
    out.extend(b" EMF");
    out.extend(words([0x1_0000, all as i32, w.records as i32 + 1, 4, 0, 0, 0, 1920, 1080, 508, 286, 0, 0, 0, 508_000, 285_750]));
    out.extend(w.out);
    Some(out)
}

/// A metafile's units, its size in them, and how many steps it has.
fn head(reader: &mut Reader) -> Option<(Units, Point, u32)> {
    if reader.take(6)? != b"VCLMTF" {
        return None;
    }
    let (_, mut part) = reader.part()?;
    part.u32()?;
    let units = Units::read(&mut part, None)?;
    Some((units, part.point()?, part.u32()?))
}

fn play(reader: &mut Reader, count: u32, units: Units, w: &mut Writer, depth: usize) {
    let font =
        Font { name: "Arial".into(), height: 4000, bold: false, italic: false, underline: false, strike: false, turn: 0, wide: false };
    let mut state = State { line: Some([0; 3]), fill: Some([255; 3]), text: [0; 3], align: 0, font, units };
    let mut kept = Vec::new();
    for _ in 0..count {
        if w.out.len() > MOST {
            break;
        }
        let Some(kind) = reader.u16() else { break };
        let Some((version, mut part)) = reader.part() else { break };
        // A step that's cut short is left out.
        let _ = step(kind, version, &mut part, &mut state, &mut kept, w, depth);
    }
}

fn step(kind: u16, version: u16, r: &mut Reader, state: &mut State, kept: &mut Vec<State>, w: &mut Writer, depth: usize) -> Option<()> {
    let units = state.units;
    let map = |points: Vec<Point>| -> Vec<Point> { points.into_iter().map(|p| units.point(p)).collect() };
    let rgb = |v: u32| [(v >> 16) as u8, (v >> 8) as u8, v as u8];
    match kind {
        102 => {
            let points = vec![r.point()?, r.point()?];
            let (width, dashes) = if version >= 2 { r.line()? } else { (0, Vec::new()) };
            w.line(state.line, units.length(width), dashes.iter().map(|d| units.length(*d)).collect());
            w.polygon(&map(points), false);
        }
        103..=108 => {
            let mut points = map(vec![r.point()?, r.point()?]);
            match kind {
                104 => {
                    let (x, y) = r.point()?;
                    points.push((units.length(x).saturating_mul(2), units.length(y).saturating_mul(2)));
                }
                106..=108 => points.extend(map(vec![r.point()?, r.point()?])),
                _ => {}
            }
            w.line(state.line, 0, Vec::new());
            w.fill(state.fill);
            w.shape([43, 44, 42, 45, 47, 46][kind as usize - 103], points);
        }
        109 => {
            let mut points = r.polygon()?;
            let (width, dashes) = if version >= 2 { r.line()? } else { (0, Vec::new()) };
            if version >= 3 && r.u8()? == 1 {
                points = r.curved()?;
            }
            w.line(state.line, units.length(width), dashes.iter().map(|d| units.length(*d)).collect());
            w.polygon(&map(points), false);
        }
        110 | 111 | 142 => {
            let all = if kind == 110 {
                let mut points = r.polygon()?;
                if version >= 2 && r.u8()? == 1 {
                    points = r.curved()?;
                }
                vec![points]
            } else {
                r.polygons(kind == 111 && version >= 2)?
            };
            let mut fill = state.fill;
            if kind == 142 {
                // How clear it is, in percent: mixed with the paper.
                let clear = r.u16()?.min(100) as u32;
                if clear == 100 {
                    return None;
                }
                fill = fill.map(|c| c.map(|v| ((v as u32 * (100 - clear) + 255 * clear) / 100) as u8));
            }
            w.line(state.line, 0, Vec::new());
            w.fill(fill);
            w.polygons(&all.into_iter().map(map).collect::<Vec<_>>());
        }
        112..=114 => {
            let at = units.point(r.point()?);
            let plain = if state.font.wide {
                let n = r.u32()? as usize;
                r.wide(n)?
            } else {
                r.bytes()?.encode_utf16().collect()
            };
            let whole = if kind == 114 { r.u32()? as i32 } else { 0 };
            let (from, len) = (r.u16()? as usize, r.u16()? as usize);
            let mut steps = None;
            if kind == 113 {
                let n = r.i32()?.max(0) as usize;
                let ends: Vec<i32> =
                    r.take(n.checked_mul(4)?)?.as_chunks::<4>().0.iter().map(|c| units.length(i32::from_le_bytes(*c))).collect();
                let mut before = 0;
                steps = Some(ends.into_iter().map(|e| e - std::mem::replace(&mut before, e)).collect::<Vec<i32>>());
            }
            let text = if version >= 2 { r.words()? } else { plain };
            let text = text.get(from..(from + len).min(text.len()))?;
            if whole > 0 {
                steps = Some(vec![units.length(whole) / text.len().max(1) as i32; text.len()]);
            }
            w.text(state, at, text, steps.filter(|s| s.len() == text.len()));
        }
        117 | 120 => {
            let mut dib = bitmap(r)?;
            if kind == 120 {
                if let Some(mask) = mask(r)? {
                    blend(&mut dib, &mask);
                }
            }
            let (at, size) = (r.point()?, r.point()?);
            let (from, to) = (units.point(at), units.point((at.0.saturating_add(size.0), at.1.saturating_add(size.1))));
            let side = |i: usize| i32::from_le_bytes([dib.0[i], dib.0[i + 1], dib.0[i + 2], dib.0[i + 3]]);
            let head = dib.0.len() as i32;
            let mut data =
                words([0, 0, -1, -1, from.0, from.1, 0, 0, side(4), side(8).abs(), 80, head, 80 + head, dib.1.len() as i32, 0, 0xCC_0020]);
            data.extend(words([to.0 - from.0, to.1 - from.1]));
            data.extend(dib.0);
            data.extend(dib.1);
            w.record(81, &data);
        }
        125 => {
            let (a, b) = (units.point(r.point()?), units.point(r.point()?));
            let color = r.gradient()?;
            w.line(None, 0, Vec::new());
            w.fill(Some(color));
            w.polygon(&[a, (b.0, a.1), b, (a.0, b.1)], true);
        }
        148 => {
            let all = r.polygons(false)?;
            let color = r.gradient()?;
            w.line(None, 0, Vec::new());
            w.fill(Some(color));
            w.polygons(&all.into_iter().map(map).collect::<Vec<_>>());
        }
        132 | 133 => {
            let color = rgb(r.u32()?);
            let color = (r.u8() == Some(1)).then_some(color);
            *(if kind == 132 { &mut state.line } else { &mut state.fill }) = color;
        }
        134 => state.text = rgb(r.u32()?),
        136 => state.align = r.u16()?,
        137 => state.units = Units::read(r, Some(&units))?,
        138 => {
            let (_, mut f) = r.part()?;
            let name = f.bytes()?;
            f.bytes()?;
            let height = f.point()?.1;
            let wide = f.u16()? == 0xFFFF;
            f.take(4)?;
            let (weight, underline, strike, italic) = (f.u16()?, f.u16()?, f.u16()?, f.u16()?);
            f.take(4)?;
            state.font = Font {
                name: name.split(';').next().unwrap_or("").to_string(),
                height: (height as f64 * units.scale.1.abs()).round().clamp(1.0, 1e8) as i32,
                bold: weight >= 7,
                italic: italic != 0,
                underline: !matches!(underline, 0 | 4),
                strike: !matches!(strike, 0 | 3),
                turn: f.u16()? as i16,
                wide,
            };
        }
        139 if kept.len() < 1000 => kept.push(state.clone()),
        140 => *state = kept.pop()?,
        147 if depth < DEEPEST => {
            // A picture in this one.
            let (own, size, count) = head(r)?;
            let start = r.at;
            // Its place comes after its steps.
            let mut after = Reader { data: r.data, at: start };
            for _ in 0..count {
                after.u16()?;
                after.part()?;
            }
            let (at, to) = (after.point()?, after.point()?);
            let (from, till) = (units.point(at), units.point((at.0.saturating_add(to.0), at.1.saturating_add(to.1))));
            let (a, b) = (own.point((0, 0)), own.point(size));
            let share = |to: i32, own: i32| if own == 0 { 1.0 } else { to as f64 / own as f64 };
            let (x, y) = (share(till.0 - from.0, b.0 - a.0), share(till.1 - from.1, b.1 - a.1));
            let scale = (own.scale.0 * x, own.scale.1 * y);
            let place = (from.0 as f64 - own.origin.0 * scale.0, from.1 as f64 - own.origin.1 * scale.1);
            play(r, count, Units { scale, origin: own.origin, place }, w, depth + 1);
        }
        _ => {}
    }
    Some(())
}

/// A bitmap: its header with its colors, and its dots.
fn bitmap(r: &mut Reader) -> Option<Dib> {
    let start = r.at;
    if r.take(2)? != b"BM" {
        return None;
    }
    r.take(8)?;
    let dots = r.u32()? as usize;
    let head = r.data.get(r.at..start.checked_add(dots)?)?.to_vec();
    if head.len() < 40 || head[..4] != 40u32.to_le_bytes() {
        return None;
    }
    let number = |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
    let depth = u16::from_le_bytes([head[14], head[15]]) as u64;
    r.at = start + dots;
    // Packed in a way of LibreOffice's own.
    if number(16) == 0x0100_4453 {
        return None;
    }
    let line = (number(4) as u64 * depth).div_ceil(32) * 4;
    let size = usize::try_from(line.checked_mul((number(8) as i32).unsigned_abs() as u64)?).ok()?;
    let data = if number(16) == 0 { r.take(size)? } else { r.take(number(20) as usize)? };
    Some((head, data.to_vec()))
}

type Dib = (Vec<u8>, Vec<u8>);

/// What says how clear each of a bitmap's dots is.
fn mask(r: &mut Reader) -> Option<Option<Dib>> {
    let start = r.at;
    if (r.u32()?, r.u32()?) != (0x2509_1962, 0xACB2_0201) {
        r.at = start;
        return Some(None);
    }
    match r.u8()? {
        2 => bitmap(r).map(Some),
        1 => r.take(8).map(|_| None),
        _ => Some(None),
    }
}

/// The dots of a bitmap that says how often each repeats.
fn unpack(data: &[u8], line: usize, rows: usize) -> Vec<u8> {
    let mut out = vec![0; line * rows];
    let (mut at, mut row, mut i) = (0, 0, 0);
    while let Some(&[count, value]) = data.get(i..i + 2).and_then(|p| p.first_chunk::<2>()) {
        i += 2;
        let mut put = |v: u8| {
            if row < rows && at < line {
                out[row * line + at] = v;
            }
            at += 1;
        };
        match (count, value) {
            (1.., _) => (0..count).for_each(|_| put(value)),
            (0, 0) => (row, at) = (row + 1, 0),
            (0, 1) => break,
            (0, 2) => {
                let Some(&[x, y]) = data.get(i..i + 2).and_then(|p| p.first_chunk::<2>()) else { break };
                (row, at) = (row + y as usize, at + x as usize);
                i += 2;
            }
            (0, n) => {
                data[i..].iter().take(n as usize).for_each(|v| put(*v));
                i += (n as usize).next_multiple_of(2);
            }
        }
        if i >= data.len() {
            break;
        }
    }
    out
}

/// Puts a bitmap on white paper, where its mask lets that through.
fn blend(dib: &mut Dib, mask: &Dib) {
    let number = |d: &Dib, i: usize| u32::from_le_bytes([d.0[i], d.0[i + 1], d.0[i + 2], d.0[i + 3]]) as usize;
    let depth = |d: &Dib| d.0[14];
    if number(dib, 4) != number(mask, 4) || number(dib, 8) != number(mask, 8) || !matches!(depth(dib), 24 | 32) || depth(mask) != 8 {
        return;
    }
    let (width, bytes) = (number(dib, 4), depth(dib) as usize / 8);
    let (line, line_mask) = ((width * bytes).next_multiple_of(4), width.next_multiple_of(4));
    if line == 0 || dib.1.len() < line {
        return;
    }
    let unpacked;
    let clear = if number(mask, 16) == 1 {
        unpacked = unpack(&mask.1, line_mask, dib.1.len() / line);
        &unpacked
    } else {
        &mask.1
    };
    for (row, clear) in dib.1.chunks_mut(line).zip(clear.chunks(line_mask)) {
        for (dot, clear) in row.chunks_exact_mut(bytes).zip(clear) {
            let clear = *clear as u32;
            dot[..3].iter_mut().for_each(|c| *c = ((*c as u32 * (255 - clear) + 255 * clear) / 255) as u8);
        }
    }
}
