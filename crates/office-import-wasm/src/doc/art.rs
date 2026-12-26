//! Pictures and shapes: in the line, where the text has a mark for them, and floating, in a drawing kept
//! apart that places them from the mark ([MS-DOC] 2.9.190, 2.9.253, [MS-ODRAW]).

use std::collections::HashMap;

use office_legacy::color::DEFAULT_SCHEME;
use office_legacy::geometry::{geometry, is_line, warp};
use office_legacy::package::Package;
use office_legacy::paint::{self, Pattern, Pictures};
use office_legacy::picture::{self, Store};
use office_legacy::records::{kind, records, u16_at, u32_at};
use office_legacy::shape::{prop, rect, turned, upright, Drawing as Shapes, Props, Shape as OldShape};

use super::file::{plc, File, Table};
use crate::word::model::*;

const EMU: i64 = 635;

/// Where a floating shape's text is among the text boxes: from this character to before that one.
type BoxText = (usize, usize);

/// What the document has drawn on it: in its text (0) and in its headers and footers (1).
pub struct Art<'a> {
    pub store: Store<'a>,
    pub package: Package,
    shapes: [HashMap<u32, OldShape<'a>>; 2],
    order: [HashMap<u32, u32>; 2],
    places: [HashMap<usize, &'a [u8]>; 2],
    boxes: [HashMap<u32, BoxText>; 2],
    /// The page's own color.
    pub background: Option<Ink>,
}

/// Shapes' pictures are named in their markup until it's written, since each part of the new file
/// numbers its pictures itself.
struct Fills<'s, 'a> {
    store: &'s mut Store<'a>,
    package: &'s mut Package,
}

impl Pictures for Fills<'_, '_> {
    fn picture(&mut self, props: &Props, id: u16) -> Option<String> {
        self.store.stored(self.package, props.get(id)?).map(|file| format!("media:{file}"))
    }

    fn pattern(&mut self, props: &Props, id: u16, front: [u8; 3], back: [u8; 3]) -> Option<Pattern> {
        let dots = picture::dots(&self.store.get(props.get(id)?)?)?;
        if let Some(name) = picture::pattern_name(dots) {
            return Some(Pattern::Preset(name));
        }
        self.store.pattern(self.package, dots, front, back).map(|file| Pattern::Picture(format!("media:{file}")))
    }
}

impl<'a> Art<'a> {
    pub fn read(file: &'a File, package: Package) -> Art<'a> {
        let data = file.table(Table::Drawings);
        let all = records(data).next().filter(|r| r.kind == kind::DRAWINGS);
        let list = all.and_then(|r| r.child(kind::PICTURES));
        let mut out = Art {
            // Pictures that aren't in the list itself are in the main stream.
            store: Store::read(list, &file.main),
            package,
            shapes: Default::default(),
            order: Default::default(),
            places: Default::default(),
            boxes: Default::default(),
            background: None,
        };
        let mut rest = all.map_or(&[][..], |r| data.get(8 + r.data.len()..).unwrap_or(&[]));
        // A byte before each drawing says whose it is.
        while let Some((&which, drawing)) = rest.split_first() {
            let Some(record) = records(drawing).next().filter(|r| r.kind == kind::SLIDE_DRAWING) else { break };
            let which = (which == 1) as usize;
            let drawing_of = Shapes::of(&record);
            if let Some(props) = drawing_of.background.filter(|p| which == 0 && p.flag(prop::FILL_FLAGS, 0x10) == Some(true)) {
                let color = props.get(prop::FILL_COLOR).and_then(|c| paint::color(&props, &DEFAULT_SCHEME, c, 0));
                out.background = color.map(|c| c.rgb(&DEFAULT_SCHEME)).filter(|c| *c != [255; 3]).map(|[r, g, b]| Ink::Rgb(r, g, b));
            }
            for (i, shape) in drawing_of.shapes.into_iter().enumerate() {
                out.order[which].insert(shape.id, i as u32 + 1);
                out.shapes[which].insert(shape.id, shape);
            }
            rest = drawing.get(8 + record.data.len()..).unwrap_or(&[]);
        }
        for (which, (places, boxes)) in
            [(Table::Shapes, Table::TextBoxes), (Table::HeaderShapes, Table::HeaderTextBoxes)].into_iter().enumerate()
        {
            let (at, entries) = plc(file.table(places), 26);
            out.places[which] = at.into_iter().zip(entries).collect();
            let (at, entries) = plc(file.table(boxes), 22);
            for (i, entry) in entries.iter().enumerate() {
                out.boxes[which].insert(u32_at(entry, 14).unwrap_or(0), (at[i], at[i + 1]));
            }
        }
        out
    }

    /// The picture in the line whose data is at `at`: its size and what it shows.
    pub fn inline(&mut self, data: &'a [u8], at: usize, text_width: i64) -> Option<Drawing> {
        let all = data.get(at..)?;
        let (len, head) = (u32_at(all, 0)? as usize, u16_at(all, 4)? as usize);
        let all = &all[..len.min(all.len())];
        let kind_of = u16_at(all, 6)?;
        let word = |at: usize| u16_at(all, at).unwrap_or(0);
        let side = |size: usize, scale: usize| {
            let scale = if word(scale) == 0 { 1000 } else { word(scale) as i64 };
            word(size) as i64 * scale / 1000 * EMU
        };
        let (mut width, height) = (side(28, 32), side(30, 34));
        let mut rest = all.get(head..)?;
        // One that's linked has the file's name first.
        if kind_of == 0x66 {
            rest = rest.get(1 + *rest.first()? as usize..)?;
        }
        let shape_record = records(rest).next().filter(|r| r.kind == kind::SHAPE);
        let shape = shape_record.and_then(|r| OldShape::read(&r));
        let after = shape_record.map_or(rest, |r| rest.get(8 + r.data.len()..).unwrap_or(&[]));
        let props = shape.as_ref().map(|s| s.props.clone()).unwrap_or_default();
        // A horizontal line across the page has a share of it for a width, in tenths of a percent.
        if props.flag(prop::SHAPE_FLAGS, 0x8) == Some(true) && width == 0 {
            width = text_width * props.get(prop::RULE_SHARE).unwrap_or(1000).min(1000) as i64 / 1000;
        }
        let file = if after.len() > 8 { self.store.inline(&mut self.package, after) } else { None };
        let content = match (file, shape) {
            (Some(file), shape) => {
                let mut picture = self.picture(file, &props, shape.map_or((false, false), |s| s.flipped()));
                // Older files crop it here instead.
                let crop = [36, 38, 40, 42].map(|at| word(at) as i16 as i64);
                let full = [word(28) as i64, word(30) as i64];
                if picture.crop == [0; 4] && full.iter().all(|f| *f > 0) {
                    picture.crop =
                        std::array::from_fn(|i| (crop[i] * 100_000 / (full[i % 2] + crop[i % 2] + crop[i % 2 + 2]).max(1)) as i32);
                }
                Shown::Picture(picture)
            }
            (None, Some(shape)) if shape.kind != 75 => self.shown(&shape, width, height, 0, &mut |_| None)?,
            _ => return None,
        };
        (width > 0 && height > 0).then(|| Drawing {
            width,
            height,
            anchor: None,
            name: props.text(prop::NAME).unwrap_or_default(),
            description: props.text(prop::DESCRIPTION).unwrap_or_default(),
            link: None,
            content,
        })
    }

    fn picture(&mut self, file: String, props: &Props, flip: (bool, bool)) -> Picture {
        let crop = [prop::CROP_LEFT, prop::CROP_TOP, prop::CROP_RIGHT, prop::CROP_BOTTOM]
            .map(|id| (props.fixed(id).unwrap_or(0.0) * 100_000.0).round().clamp(-1e6, 1e6) as i32);
        let mut line = String::new();
        // A picture has no line unless it says so.
        if props.flag(prop::LINE_FLAGS, 0x8) == Some(true) {
            let mut fills = Fills { store: &mut self.store, package: &mut self.package };
            paint::write_line(&mut line, "ln", props, &DEFAULT_SCHEME, &mut fills);
        }
        Picture { file, crop, rotation: 0.0, flip, line }
    }

    /// A shape `width` by `height`, with its text from `text`, which gets the shape's number.
    fn shown(
        &mut self,
        shape: &OldShape<'a>,
        width: i64,
        height: i64,
        depth: usize,
        text: &mut dyn FnMut(u32) -> Option<Vec<Block>>,
    ) -> Option<Shown> {
        let props = &shape.props;
        if let Some(group) = &shape.group {
            let b = group.bounds;
            let (w, h) = (b.width().max(1) as i64, b.height().max(1) as i64);
            let mut members = Vec::new();
            for s in group.shapes.iter().filter(|_| depth < 16) {
                let Some(r) = s.anchor.map(|r| upright(r, &s.props)) else { continue };
                let (mw, mh) = (r.width() as i64, r.height() as i64);
                let Some(content) = self.shown(s, mw * width / w, mh * height / h, depth + 1, text) else { continue };
                let name = s.props.text(prop::NAME).unwrap_or_else(|| format!("Shape {}", s.id));
                members.push(Member { x: r.left as i64, y: r.top as i64, width: mw, height: mh, name, content });
            }
            return (!members.is_empty()).then_some(Shown::Group { x: b.left as i64, y: b.top as i64, width: w, height: h, members });
        }
        if let Some(file) = props.get(prop::PICTURE).and_then(|n| self.store.stored(&mut self.package, n)) {
            let mut picture = self.picture(file, props, shape.flipped());
            picture.rotation = turned(shape, props);
            return Some(Shown::Picture(picture));
        }
        let mut out = Shape {
            rotation: turned(shape, props),
            flip: shape.flipped(),
            geometry: geometry(shape.kind, props, width as f64, height as f64),
            ..Shape::default()
        };
        paint::body_attrs(&mut out.body, props, true);
        out.body = out.body.trim().to_string();
        if let Some(words) = props.text(prop::ART_TEXT).filter(|_| (24..=31).contains(&shape.kind) || (136..=175).contains(&shape.kind)) {
            self.word_art(&mut out, shape, &words, height);
            return Some(Shown::Shape(out));
        }
        let mut fills = Fills { store: &mut self.store, package: &mut self.package };
        if !is_line(shape.kind) {
            paint::write_fill(&mut out.look, props, &DEFAULT_SCHEME, &mut fills);
        }
        paint::write_line(&mut out.look, "ln", props, &DEFAULT_SCHEME, &mut fills);
        paint::write_shadow(&mut out.look, props, &DEFAULT_SCHEME);
        // The shape grows with its text.
        if props.flag(prop::TEXT_FLAGS, 0x2) == Some(true) {
            out.body_inner.push_str("<a:spAutoFit/>");
        }
        out.text = text(shape.id);
        Some(Shown::Shape(out))
    }

    /// WordArt: letters as large as the shape, in its fill's color.
    fn word_art(&mut self, out: &mut Shape, shape: &OldShape, words: &str, height: i64) {
        let props = &shape.props;
        out.geometry = "<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>".into();
        out.look = "<a:noFill/><a:ln><a:noFill/></a:ln>".into();
        out.body = "wrap=\"none\" lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\" anchor=\"ctr\"".into();
        out.body_inner = format!("<a:prstTxWarp prst=\"{}\"><a:avLst/></a:prstTxWarp>", warp(shape.kind));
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

    /// The floating drawing marked at this character of the text (`which` 0) or of the headers (1).
    pub fn floating(&mut self, which: usize, at: usize, text: &mut dyn FnMut(BoxText) -> Option<Vec<Block>>) -> Option<Drawing> {
        let place = *self.places[which].get(&at)?;
        let id = u32_at(place, 0)?;
        // Taken out while its text is read, which could name it again.
        let shape = self.shapes[which].remove(&id)?;
        let boxes = std::mem::take(&mut self.boxes[which]);
        let out = self.placed(which, place, &shape, &mut |id| text(*boxes.get(&id)?));
        self.boxes[which] = boxes;
        self.shapes[which].insert(id, shape);
        out
    }

    fn placed(
        &mut self,
        which: usize,
        place: &[u8],
        shape: &OldShape<'a>,
        text: &mut dyn FnMut(u32) -> Option<Vec<Block>>,
    ) -> Option<Drawing> {
        let props = &shape.props;
        let r = upright(rect(place.get(4..20)?)?, props);
        let flags = u16_at(place, 20)?;
        let (width, height) = (r.width() as i64 * EMU, r.height() as i64 * EMU);
        let content = self.shown(shape, width, height, 0, text)?;
        let align = |id: u16, names: [&'static str; 5]| {
            props.get(id).and_then(|v| names.get((v as usize).checked_sub(1)?)).copied().map(Place::Align)
        };
        let from = |id: u16, bits: u16, names: [&'static str; 4], old: [&'static str; 4]| match props.get(id) {
            Some(v) => names[v as usize & 3],
            None => old[(flags >> bits & 3) as usize],
        };
        let side = ["bothSides", "left", "right", "largest"].get((flags >> 9 & 0xF) as usize).copied().unwrap_or("bothSides");
        let behind = props.flag(prop::SHAPE_FLAGS, 0x20).unwrap_or(flags & 0x4000 != 0);
        // A shape in the line is kept as if it floated, right where its mark is.
        let in_line = props.flag(prop::IN_LINE_FLAGS, 0x1) == Some(true);
        let gap = |id: u16, default: i64| props.int(id).map_or(default, |v| v as i64);
        Some(Drawing {
            width,
            height,
            anchor: (!in_line).then(|| Anchor {
                h_from: from(prop::PLACE_H_FROM, 1, ["margin", "page", "column", "character"], ["margin", "page", "column", "column"]),
                v_from: from(prop::PLACE_V_FROM, 3, ["margin", "page", "paragraph", "line"], ["margin", "page", "paragraph", "paragraph"]),
                h: align(prop::PLACE_H, ["left", "center", "right", "inside", "outside"]).unwrap_or(Place::At(r.left as i64 * EMU)),
                v: align(prop::PLACE_V, ["top", "center", "bottom", "inside", "outside"]).unwrap_or(Place::At(r.top as i64 * EMU)),
                wrap: match flags >> 5 & 0xF {
                    1 => Wrap::TopAndBottom,
                    3 => Wrap::None,
                    4 => Wrap::Tight(side),
                    5 => Wrap::Through(side),
                    _ => Wrap::Square(side),
                },
                behind,
                distance: [gap(prop::GAP_TOP, 0), gap(prop::GAP_BOTTOM, 0), gap(prop::GAP_LEFT, 114_300), gap(prop::GAP_RIGHT, 114_300)],
                order: self.order[which].get(&shape.id).copied().unwrap_or(1),
                in_cell: props.flag(prop::SHAPE_FLAGS, 0x8000).unwrap_or(true),
                overlap: props.flag(prop::SHAPE_FLAGS, 0x200).unwrap_or(true),
            }),
            name: props.text(prop::NAME).unwrap_or_default(),
            description: props.text(prop::DESCRIPTION).unwrap_or_default(),
            link: None,
            content,
        })
    }
}

/// A form field's data (`FFData`): whether a box is ticked, or the choice a list shows.
pub fn form_field(data: &[u8], at: usize) -> Option<String> {
    let all = data.get(at..)?;
    let field = all.get(u16_at(all, 4)? as usize..)?;
    let bits = u16_at(field, 4)?;
    let result = (bits >> 2 & 0x1F) as usize;
    let mut at = 10;
    let mut skip = || {
        let len = u16_at(field, at)? as usize;
        at += 4 + len * 2;
        Some(at)
    };
    let after = skip()?;
    // 25 means whatever it is before anyone changes it.
    let value = |after: usize| if result == 25 { u16_at(field, after).unwrap_or(0) as usize } else { result };
    match bits & 3 {
        1 => Some(if value(after) == 1 { "☒" } else { "☐" }.into()),
        2 => {
            let value = value(after);
            at = after + 2;
            let mut skip = || {
                let len = u16_at(field, at)? as usize;
                at += 4 + len * 2;
                Some(())
            };
            (0..5).try_for_each(|_| skip())?;
            super::file::strings(field.get(at..)?).get(value).map(|(s, _)| s.clone())
        }
        _ => None,
    }
}
