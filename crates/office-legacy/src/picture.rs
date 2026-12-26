//! Pictures: where the file keeps them, and the files they become ([MS-ODRAW] 2.2.20 to 2.2.32).

use std::collections::HashMap;
use std::io::Read;

use crate::package::Package;
use crate::records::{i32_at, kind, records, u16_at, u32_at, Record};

/// The most one drawing, and all of a deck's, may come to once unpacked.
const LARGEST: u64 = 128 << 20;
const ALL: u64 = 512 << 20;

/// What makes a picture the same as another.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    /// Where its record is.
    Data(usize),
    Pattern(u64, [u8; 3], [u8; 3]),
}

/// A deck's pictures. Each is written once, when something first shows it.
pub struct Store<'a> {
    /// Each one's record, where it can be read.
    entries: Vec<Option<Record<'a>>>,
    written: HashMap<Key, Option<String>>,
    /// How much more may be unpacked, of everything in the deck.
    pub room: u64,
}

impl<'a> Store<'a> {
    /// Reads the store's list (`OfficeArtBStoreContainer`). Its pictures are in a stream of their own.
    pub fn read(list: Option<Record<'a>>, pictures: &'a [u8]) -> Store<'a> {
        let entries = list.into_iter().flat_map(|l| l.children()).map(|r| entry(&r, pictures)).collect();
        Store { entries, written: HashMap::new(), room: ALL + pictures.len() as u64 }
    }

    pub fn get(&self, number: u32) -> Option<Record<'a>> {
        *self.entries.get(number.checked_sub(1)? as usize)?
    }

    /// The media file of the picture with this number, counting from 1.
    pub fn stored(&mut self, package: &mut Package, number: u32) -> Option<String> {
        let record = self.get(number)?;
        self.write(package, Key::Data(record.data.as_ptr() as usize), |s| s.unpack(&record))
    }

    /// The media file of a picture kept where it's used.
    pub fn inline(&mut self, package: &mut Package, data: &'a [u8]) -> Option<String> {
        let record = records(data).next()?;
        let record = if record.kind == kind::PICTURE { entry(&record, &[])? } else { record };
        self.write(package, Key::Data(record.data.as_ptr() as usize), |s| s.unpack(&record))
    }

    /// The media file of a pattern's eight by eight dots.
    pub fn pattern(&mut self, package: &mut Package, dots: u64, front: [u8; 3], back: [u8; 3]) -> Option<String> {
        self.write(package, Key::Pattern(dots, front, back), |_| {
            let mut data = Vec::with_capacity(94);
            for v in [40u32, 8, 8, 1 | 1 << 16, 0, 32, 3780, 3780, 2, 2] {
                data.extend(v.to_le_bytes());
            }
            for [r, g, b] in [front, back] {
                data.extend([b, g, r, 0]);
            }
            for row in dots.to_be_bytes() {
                data.extend([row, 0, 0, 0]);
            }
            bitmap(&data)
        })
    }

    fn write(
        &mut self,
        package: &mut Package,
        key: Key,
        data: impl FnOnce(&mut Self) -> Option<(&'static str, Vec<u8>)>,
    ) -> Option<String> {
        if let Some(done) = self.written.get(&key) {
            return done.clone();
        }
        let name = data(self).and_then(|(extension, data)| {
            let name = format!("image{}.{extension}", self.written.len() + 1);
            package.media(&name, extension, &data).ok()?;
            Some(name)
        });
        self.written.insert(key, name.clone());
        name
    }

    /// A picture's file, from its record.
    fn unpack(&mut self, record: &Record) -> Option<(&'static str, Vec<u8>)> {
        // One or two checksums come first: an odd instance has the second.
        let data = record.data.get(if record.instance & 1 == 1 { 32 } else { 16 }..)?;
        if !matches!(record.kind, 0xF01A..=0xF01C) {
            let data = data.get(1..)?;
            self.room = self.room.checked_sub(data.len() as u64)?;
            return match data {
                [0x89, b'P', b'N', b'G', ..] => Some(("png", data.to_vec())),
                [0xFF, 0xD8, ..] => Some(("jpeg", data.to_vec())),
                [b'G', b'I', b'F', b'8', ..] => Some(("gif", data.to_vec())),
                [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => Some(("tiff", data.to_vec())),
                [b'B', b'M', ..] => Some(("bmp", data.to_vec())),
                _ => bitmap(data),
            };
        }
        let (bounds, size) = (crate::shape::rect(data.get(4..20)?)?, (i32_at(data, 20)?, i32_at(data, 24)?));
        let packed = data.get(34..)?;
        let mut out = match record.kind {
            0xF01B => placeable(bounds, size).to_vec(),
            // A PICT file starts with 512 bytes for the program that made it.
            0xF01C => vec![0; 512],
            _ => Vec::new(),
        };
        let start = out.len();
        if data[32] == 0 {
            let room = LARGEST.min(self.room);
            // What there is of a damaged one is better than nothing.
            let _ = flate2::read::ZlibDecoder::new(packed).take(room).read_to_end(&mut out);
            self.room -= (out.len() - start) as u64;
            if (out.len() - start) as u64 >= room {
                return None;
            }
        } else {
            self.room = self.room.checked_sub(packed.len() as u64)?;
            out.extend_from_slice(packed);
        }
        let extension = ["emf", "wmf", "pict"][record.kind as usize - 0xF01A];
        // A Windows metafile that kept its own header has no need of another.
        if extension == "wmf" && out[start..].starts_with(&[0xD7, 0xCD, 0xC6, 0x9A]) {
            out.drain(..start);
        }
        (out.len() > start + 16).then_some((extension, out))
    }
}

/// The picture an entry of the store is for (`OfficeArtFBSE`): in it, or in the pictures' stream.
fn entry<'a>(record: &Record<'a>, pictures: &'a [u8]) -> Option<Record<'a>> {
    if record.kind != kind::PICTURE {
        return (0xF018..=0xF117).contains(&record.kind).then_some(*record);
    }
    let name = *record.data.get(33)? as usize;
    let inside = record.data.get(36 + name..).filter(|d| d.len() > 8).and_then(|d| records(d).next());
    inside.or_else(|| Record::at(pictures, u32_at(record.data, 28)? as usize)).filter(|r| (0xF018..=0xF117).contains(&r.kind))
}

/// A bitmap as a file: its header, and one that says where its dots start.
pub fn bitmap(data: &[u8]) -> Option<(&'static str, Vec<u8>)> {
    let header = u32_at(data, 0)?;
    let entry = if header == 12 { 3 } else { 4 };
    if !matches!(header, 12 | 40 | 52 | 56 | 64 | 108 | 124) {
        return None;
    }
    let (depth, used) = if header == 12 { (u16_at(data, 10)?, 0) } else { (u16_at(data, 14)?, u32_at(data, 32)?) };
    let colors = match (used, depth) {
        (0, 1..=8) => 1 << depth,
        (n, _) => n.min(256),
    };
    // Bit masks follow the shortest header when the dots need them.
    let masks = if header == 40 && u32_at(data, 16)? == 3 { 12 } else { 0 };
    let dots = 14 + header + masks + colors * entry;
    let mut out = Vec::with_capacity(data.len() + 14);
    out.extend(b"BM");
    out.extend((data.len() as u32 + 14).to_le_bytes());
    out.extend([0; 4]);
    out.extend(dots.to_le_bytes());
    out.extend_from_slice(data);
    Some(("bmp", out))
}

/// The header a Windows metafile needs to be a file of its own: how large it is, and the box its
/// drawing is in. `size` is in DrawingML's units.
pub fn placeable(bounds: crate::shape::Rect, size: (i32, i32)) -> [u8; 22] {
    let mut sides = [bounds.left, bounds.top, bounds.right, bounds.bottom];
    // Its numbers are short ones.
    while sides.iter().any(|s| i16::try_from(*s).is_err()) {
        sides = sides.map(|s| s / 2);
    }
    let inches = (size.0 as f64 / 914_400.0).abs();
    let width = (sides[2] as f64 - sides[0] as f64).abs();
    let per_inch = if inches > 0.0 && width > 0.0 { (width / inches).round().clamp(1.0, 14400.0) as u16 } else { 96 };
    let mut words = [0u16; 11];
    (words[0], words[1]) = (0xCDD7, 0x9AC6);
    for (word, side) in words[3..7].iter_mut().zip(sides) {
        *word = side as i16 as u16;
    }
    words[7] = per_inch;
    words[10] = words[..10].iter().fold(0, |sum, w| sum ^ w);
    let mut out = [0; 22];
    for (at, word) in out.as_chunks_mut::<2>().0.iter_mut().zip(words) {
        *at = word.to_le_bytes();
    }
    out
}

/// The dots of a two-color pattern, eight rows of eight from the bottom up. A dot that's set is in
/// the back color.
pub fn dots(record: &Record) -> Option<u64> {
    let data = record.data.get(if record.instance & 1 == 1 { 33 } else { 17 }..)?;
    if record.kind != 0xF01F || u32_at(data, 0)? != 40 || (i32_at(data, 4)?, i32_at(data, 8)?) != (8, 8) || u16_at(data, 14)? != 1 {
        return None;
    }
    let rows = data.get(48..80)?;
    let set = rows.as_chunks::<4>().0.iter().fold(0u64, |all, row| all << 8 | row[0] as u64);
    // The first color of the two is usually white, for the front.
    let light = |at: usize| data[at] as u32 + data[at + 1] as u32 + data[at + 2] as u32;
    Some(if light(40) >= light(44) { set } else { !set })
}

/// The name of the pattern these dots are.
pub fn pattern_name(dots: u64) -> Option<&'static str> {
    const NAMES: [(u64, &str); 37] = [
        (0xfffffff7ffffff7f, "pct5"),
        (0xfff7ff7ffff7ff7f, "pct10"),
        (0xffddff77ffddff77, "pct20"),
        (0xdd77dd77dd77dd77, "pct25"),
        (0xee55bb55ee55bb55, "pct30"),
        (0xea55aa55ae55aa55, "pct40"),
        (0xaa55aa55aa55aa55, "pct50"),
        (0xaa44aa11aa44aa11, "pct60"),
        (0x2288228822882288, "pct70"),
        (0x0022008800220088, "pct75"),
        (0x0001001000010010, "pct80"),
        (0x8000000008000000, "pct90"),
        (0xeeddbb77eeddbb77, "ltDnDiag"),
        (0x77bbddee77bbddee, "ltUpDiag"),
        (0x66cc993366cc9933, "dkDnDiag"),
        (0x663399cc663399cc, "dkUpDiag"),
        (0x7cf8f1e3c78f1f3e, "wdDnDiag"),
        (0x3e1f8fc7e3f1f87c, "wdUpDiag"),
        (0x7777777777777777, "ltVert"),
        (0xffffff00ffffff00, "ltHorz"),
        (0xaaaaaaaaaaaaaaaa, "narVert"),
        (0xff00ff00ff00ff00, "narHorz"),
        (0x3333333333333333, "dkVert"),
        (0xffff0000ffff0000, "dkHorz"),
        (0xffffeeddbb77ffff, "dashDnDiag"),
        (0xffff77bbddeeffff, "dashUpDiag"),
        (0xfffffff0ffffff0f, "dashHorz"),
        (0xf7f7f7f77f7f7f7f, "dashVert"),
        (0xfbdffeeffdbff77f, "smConfetti"),
        (0x72f33f27e4fccf4e, "lgConfetti"),
        (0xe7dbbd7ee7dbbd7e, "zigZag"),
        (0x3fdae7ff3fdae7ff, "wave"),
        (0x7ebddbe7f7fbfdfe, "diagBrick"),
        (0xf7f7f7007f7f7f00, "horzBrick"),
        (0xaeddeb77baddab77, "weave"),
        (0x0f0f0f0faa55aa55, "plaid"),
        (0x7ffe7fffeff7efff, "divot"),
    ];
    NAMES.iter().find(|(d, _)| *d == dots).map(|(_, name)| *name)
}
