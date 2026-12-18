// PDF annotations: the ones Writan adds, and moving, resizing and removing
// any annotation. Geometry is in display points: the page as shown, after
// its crop box and rotation, measured from its top-left corner, as on main.
// Each new annotation keeps the page transform from when it was made, so it
// stays where it was drawn through later page rotations. Every annotation
// Writan writes has its own appearance stream, so other readers show it as
// Writan does.
use anyhow::{Result, ensure};
use hayro::hayro_syntax::{
    Pdf,
    object::{Array, Name, Rect as PdfRect},
};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use std::fmt::Write;
use std::sync::Arc;

pub type Point = [f32; 2];
/// Left, top, right and bottom in display points.
pub type Rect = [f32; 4];

/// main's highlight colors, in its order.
pub const HIGHLIGHT_COLORS: [u32; 5] = [0xFFFF98, 0x53FFBC, 0x80EBFF, 0xFFCBE6, 0xFF4F5F];
/// main's ink and text colors.
pub const INK_COLORS: [u32; 5] = [0x000000, 0xE5484D, 0x2F6FED, 0x1F9D55, 0xF5A524];
/// Default widths, in points, of a placed signature and initials.
pub const SIGNATURE_WIDTH: f32 = 150.;
pub const INITIALS_WIDTH: f32 = 54.;
pub const MARK_SIZE: f32 = 14.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tool {
    #[default]
    Select,
    Highlight,
    Text,
    Draw,
    Image,
    Sign,
}
impl Tool {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "Pointer" | "Select" => Self::Select,
            "Highlighter" | "Highlight" => Self::Highlight,
            "Add text" | "Text" => Self::Text,
            "Pen" | "Draw" => Self::Draw,
            "Image" => Self::Image,
            "Sign" => Self::Sign,
            _ => return None,
        })
    }
}

/// What the Sign tool puts on the page.
#[derive(Clone, Debug, PartialEq)]
pub enum SignChoice {
    Saved(String),
    Date,
    Check,
    Cross,
}

fn rgb(color: u32) -> [f32; 3] {
    [16, 8, 0].map(|s| ((color >> s) & 0xff) as f32 / 255.)
}
fn color_ops(color: u32, op: &str) -> String {
    let [r, g, b] = rgb(color);
    format!("{r:.3} {g:.3} {b:.3} {op}")
}
fn color_array(color: u32) -> Object {
    Object::Array(rgb(color).into_iter().map(Object::Real).collect())
}

/// A picture placed on a page, already decoded once so replays don't decode
/// it again.
#[derive(PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// RGB, or the JPEG file when `jpeg` is set.
    pub data: Vec<u8>,
    pub alpha: Option<Vec<u8>>,
    pub jpeg: bool,
}
impl Picture {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let image = crate::picture::decode(bytes)?;
        let (width, height) = (image.width(), image.height());
        ensure!(width > 0 && height > 0, "This picture is empty");
        // A JPEG goes in as it is, which keeps it small.
        if bytes.starts_with(&[0xff, 0xd8, 0xff]) && matches!(image.color(), image::ColorType::Rgb8)
        {
            return Ok(Self {
                width,
                height,
                data: bytes.to_vec(),
                alpha: None,
                jpeg: true,
            });
        }
        let rgba = image.into_rgba8();
        let mut data = Vec::with_capacity(rgba.len() / 4 * 3);
        let mut alpha = Vec::with_capacity(rgba.len() / 4);
        for pixel in rgba.pixels() {
            data.extend_from_slice(&pixel.0[..3]);
            alpha.push(pixel.0[3]);
        }
        let alpha = alpha.iter().any(|a| *a != 255).then_some(alpha);
        Ok(Self {
            width,
            height,
            data,
            alpha,
            jpeg: false,
        })
    }
    fn add_to(&self, pdf: &mut Document) -> Result<ObjectId> {
        let image = |data: Vec<u8>, color: &str| {
            Stream::new(
                dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>self.width,"Height"=>self.height,"ColorSpace"=>color,"BitsPerComponent"=>8},
                data,
            )
        };
        let mut stream = image(self.data.clone(), "DeviceRGB");
        if self.jpeg {
            stream.dict.set("Filter", "DCTDecode");
        } else {
            stream.compress()?;
        }
        if let Some(alpha) = &self.alpha {
            let mut mask = image(alpha.clone(), "DeviceGray");
            mask.compress()?;
            stream.dict.set("SMask", pdf.add_object(mask));
        }
        Ok(pdf.add_object(stream))
    }
}

#[derive(Clone, PartialEq)]
pub enum Kind {
    /// Freehand strokes in one annotation.
    Ink {
        strokes: Vec<Vec<Point>>,
        color: u32,
        width: f32,
    },
    /// One box per line of highlighted text.
    Highlight {
        boxes: Vec<Rect>,
        color: u32,
    },
    /// Typed text. Lines break at newlines.
    Text {
        text: String,
        rect: Rect,
        size: f32,
        color: u32,
    },
    Picture {
        rect: Rect,
        picture: Arc<Picture>,
    },
    /// A drawn check mark or cross.
    Mark {
        rect: Rect,
        check: bool,
        color: u32,
    },
}

/// An annotation to add, with the page transform from when it was made.
#[derive(Clone, PartialEq)]
pub struct New {
    pub kind: Kind,
    pub matrix: [f64; 6],
    /// The annotation's unique name and date, fixed when it is made so that
    /// replaying the edit list gives the same file.
    pub name: String,
    pub date: String,
}

/// Maps display points to PDF user space for one page.
#[derive(Clone, Copy)]
struct Space([f64; 6]);
impl Space {
    fn new(matrix: [f64; 6]) -> Result<Self> {
        let [a, b, c, d, e, f] = matrix;
        let det = a * d - b * c;
        ensure!(
            det.abs() > 1e-12 && matrix.iter().all(|v| v.is_finite()),
            "Invalid page transform"
        );
        // The inverse of the page's user-to-display transform.
        Ok(Self([
            d / det,
            -b / det,
            -c / det,
            a / det,
            (c * f - d * e) / det,
            (b * e - a * f) / det,
        ]))
    }
    fn point(&self, [x, y]: Point) -> [f32; 2] {
        let [a, b, c, d, e, f] = self.0;
        let (x, y) = (x as f64, y as f64);
        [(a * x + c * y + e) as f32, (b * x + d * y + f) as f32]
    }
    fn rect(&self, [l, t, r, b]: Rect) -> Rect {
        let corners = [[l, t], [r, t], [l, b], [r, b]].map(|p| self.point(p));
        bounds(corners.iter().copied())
    }
    fn cm(&self) -> String {
        let [a, b, c, d, e, f] = self.0;
        format!("{a:.6} {b:.6} {c:.6} {d:.6} {e:.4} {f:.4} cm")
    }
}
fn bounds(points: impl Iterator<Item = Point>) -> Rect {
    points.fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |r, [x, y]| {
        [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)]
    })
}
fn rect_object(r: Rect) -> Object {
    Object::Array(r.into_iter().map(Object::Real).collect())
}
fn finite(r: Rect) -> Result<Rect> {
    ensure!(
        r.iter().all(|v| v.is_finite()) && r[0] <= r[2] && r[1] <= r[3],
        "Invalid annotation bounds"
    );
    Ok(r)
}

impl Kind {
    /// The area the annotation covers on the page as shown.
    pub fn bounds(&self) -> Rect {
        match self {
            Self::Ink { strokes, width, .. } => {
                let half = width / 2.;
                let r = bounds(strokes.iter().flatten().copied());
                [r[0] - half, r[1] - half, r[2] + half, r[3] + half]
            }
            Self::Highlight { boxes, .. } => bounds(
                boxes
                    .iter()
                    .flat_map(|b| [[b[0], b[1]], [b[2], b[3]]])
                    .collect::<Vec<_>>()
                    .into_iter(),
            ),
            Self::Text { rect, .. } | Self::Picture { rect, .. } | Self::Mark { rect, .. } => *rect,
        }
    }
    // The appearance, drawn in display points, and its resources.
    fn appearance(&self, pdf: &mut Document) -> Result<(String, Dictionary)> {
        let mut ops = String::new();
        let mut resources = Dictionary::new();
        match self {
            Self::Ink {
                strokes,
                color,
                width,
            } => {
                writeln!(ops, "{} {width} w 1 J 1 j", color_ops(*color, "RG"))?;
                for stroke in strokes {
                    for (i, [x, y]) in stroke.iter().enumerate() {
                        writeln!(ops, "{x:.2} {y:.2} {}", if i == 0 { "m" } else { "l" })?;
                    }
                    if stroke.len() == 1 {
                        let [x, y] = stroke[0];
                        writeln!(ops, "{:.2} {y:.2} l", x + 0.01)?;
                    }
                    ops.push_str("S\n");
                }
            }
            Self::Highlight { boxes, color } => {
                resources.set(
                    "ExtGState",
                    dictionary! {"GS"=>dictionary!{"Type"=>"ExtGState","BM"=>"Multiply","CA"=>1,"ca"=>1}},
                );
                writeln!(ops, "/GS gs {}", color_ops(*color, "rg"))?;
                for [l, t, r, b] in boxes {
                    writeln!(ops, "{l:.2} {t:.2} {:.2} {:.2} re", r - l, b - t)?;
                }
                ops.push_str("f\n");
            }
            Self::Text {
                text,
                rect,
                size,
                color,
            } => {
                resources.set("Font", dictionary! {"Helv"=>helvetica()});
                write!(ops, "BT /Helv {size} Tf {} ", color_ops(*color, "rg"))?;
                for (i, line) in text.lines().enumerate() {
                    let hex = crate::forms::latin_hex(line)?;
                    let baseline = rect[1] + 2. + size * (0.9 + 1.2 * i as f32);
                    writeln!(
                        ops,
                        "1 0 0 -1 {:.2} {baseline:.2} Tm <{hex}> Tj",
                        rect[0] + 2.
                    )?;
                }
                ops.push_str("ET\n");
            }
            Self::Picture { rect, picture } => {
                let image = picture.add_to(pdf)?;
                resources.set("XObject", dictionary! {"Im"=>image});
                let [l, t, r, b] = *rect;
                writeln!(ops, "{:.3} 0 0 {:.3} {l:.3} {b:.3} cm /Im Do", r - l, t - b)?;
            }
            Self::Mark { rect, check, color } => {
                let [l, t, r, b] = *rect;
                let (w, h) = (r - l, b - t);
                let at = |x: f32, y: f32| format!("{:.2} {:.2}", l + x * w, t + y * h);
                write!(
                    ops,
                    "{} {:.2} w 1 J 1 j ",
                    color_ops(*color, "RG"),
                    w * 0.14
                )?;
                if *check {
                    write!(
                        ops,
                        "{} m {} l {} l S",
                        at(0.12, 0.55),
                        at(0.4, 0.82),
                        at(0.9, 0.18)
                    )?;
                } else {
                    write!(ops, "{} m {} l S ", at(0.15, 0.15), at(0.85, 0.85))?;
                    write!(ops, "{} m {} l S", at(0.85, 0.15), at(0.15, 0.85))?;
                }
            }
        }
        Ok((ops, resources))
    }
}
fn helvetica() -> Dictionary {
    dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"}
}

impl New {
    pub fn attach(&self, pdf: &mut Document, page: ObjectId) -> Result<()> {
        let space = Space::new(self.matrix)?;
        let shown = finite(self.kind.bounds())?;
        let rect = finite(space.rect(shown))?;
        let (ops, resources) = self.kind.appearance(pdf)?;
        let form = pdf.add_object(Stream::new(
            dictionary! {"Type"=>"XObject","Subtype"=>"Form","BBox"=>rect_object(rect),"Resources"=>resources},
            format!("q {}\n{ops}\nQ", space.cm()).into_bytes(),
        ));
        let mut annot = dictionary! {
            "Type"=>"Annot","Rect"=>rect_object(rect),"P"=>page,"F"=>4,
            "NM"=>lopdf::text_string(&self.name),"M"=>Object::string_literal(self.date.as_str()),
            "AP"=>dictionary!{"N"=>form}
        };
        match &self.kind {
            Kind::Ink {
                strokes,
                color,
                width,
            } => {
                let list = strokes
                    .iter()
                    .map(|s| {
                        Object::Array(
                            s.iter()
                                .flat_map(|p| space.point(*p))
                                .map(Object::Real)
                                .collect(),
                        )
                    })
                    .collect();
                annot.set("Subtype", "Ink");
                annot.set("InkList", Object::Array(list));
                annot.set("C", color_array(*color));
                annot.set("BS", dictionary! {"W"=>*width});
                annot.set("CA", 1);
            }
            Kind::Highlight { boxes, color } => {
                let mut quads = vec![];
                for &[l, t, r, b] in boxes {
                    for p in [[l, t], [r, t], [l, b], [r, b]] {
                        quads.extend(space.point(p).map(Object::Real));
                    }
                }
                annot.set("Subtype", "Highlight");
                annot.set("QuadPoints", Object::Array(quads));
                annot.set("C", color_array(*color));
                annot.set("CA", 1);
            }
            Kind::Text {
                text, size, color, ..
            } => {
                annot.set("Subtype", "FreeText");
                annot.set("Contents", lopdf::text_string(text));
                annot.set(
                    "DA",
                    Object::string_literal(format!("/Helv {size} Tf {}", color_ops(*color, "rg"))),
                );
                annot.set("DR", dictionary! {"Font"=>dictionary!{"Helv"=>helvetica()}});
                annot.set("BS", dictionary! {"W"=>0});
            }
            Kind::Picture { .. } => {
                annot.set("Subtype", "Stamp");
                annot.set("Name", "Writan");
            }
            Kind::Mark { color, .. } => {
                annot.set("Subtype", "Stamp");
                annot.set("Name", "Writan");
                annot.set("C", color_array(*color));
            }
        }
        let id = pdf.add_object(annot);
        let mut annots = annots(pdf, page)?;
        annots.push(Object::Reference(id));
        pdf.get_object_mut(page)?
            .as_dict_mut()?
            .set("Annots", Object::Array(annots));
        Ok(())
    }
}

// A page's annotations. References to objects a damaged file lost are
// left out, so readers that stop at the first one see the rest.
fn annots(pdf: &Document, page: ObjectId) -> Result<Vec<Object>> {
    let page = pdf.get_dictionary(page)?;
    let mut list = if page.has(b"Annots") {
        page.get_deref(b"Annots", pdf)?.as_array()?.clone()
    } else {
        vec![]
    };
    list.retain(|o| {
        o.as_reference().is_err()
            || o.as_reference()
                .is_ok_and(|id| pdf.objects.contains_key(&id))
    });
    Ok(list)
}

/// Which annotation on a page: its object when it has one, otherwise its
/// place in the page's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AnnotRef {
    pub id: Option<(u32, u16)>,
    pub index: usize,
}
fn find(pdf: &Document, page: ObjectId, target: AnnotRef) -> Result<(usize, Vec<Object>)> {
    let list = annots(pdf, page)?;
    let at = match target.id {
        Some((n, g)) => list
            .iter()
            .position(|o| o.as_reference().is_ok_and(|r| r == (n, g))),
        None => (target.index < list.len()).then_some(target.index),
    };
    let at = at.ok_or_else(|| anyhow::anyhow!("This annotation is gone"))?;
    Ok((at, list))
}

/// Moves or resizes an annotation: `from` becomes `to`, in display points.
#[derive(Clone, PartialEq)]
pub struct Transform {
    pub target: AnnotRef,
    pub from: Rect,
    pub to: Rect,
    pub matrix: [f64; 6],
}
impl Transform {
    pub fn apply(&self, pdf: &mut Document, page: ObjectId) -> Result<()> {
        let (at, list) = find(pdf, page, self.target)?;
        let space = Space::new(self.matrix)?;
        let [fl, ft, fr, fb] = finite(self.from)?;
        let to = finite(self.to)?;
        ensure!(
            fr - fl > 0.01 && fb - ft > 0.01,
            "Invalid annotation bounds"
        );
        let (sx, sy) = ((to[2] - to[0]) / (fr - fl), (to[3] - to[1]) / (fb - ft));
        // In user space: back to display points, move there, and back again.
        let [a, b, c, d, e, f] = self.matrix;
        let map = |x: f32, y: f32| {
            let (x, y) = (x as f64, y as f64);
            let shown = [(a * x + c * y + e) as f32, (b * x + d * y + f) as f32];
            space.point([to[0] + (shown[0] - fl) * sx, to[1] + (shown[1] - ft) * sy])
        };
        let id = list[at].as_reference().ok();
        let mut annot = match id {
            Some(id) => pdf.get_dictionary(id)?.clone(),
            None => list[at].as_dict()?.clone(),
        };
        let number = |o: &Object| o.as_float();
        let points = |o: &Object| -> Result<Object> {
            let values = o
                .as_array()?
                .iter()
                .map(number)
                .collect::<lopdf::Result<Vec<_>>>()?;
            ensure!(values.len() % 2 == 0, "Invalid annotation points");
            Ok(Object::Array(
                values
                    .chunks(2)
                    .flat_map(|p| map(p[0], p[1]))
                    .map(Object::Real)
                    .collect(),
            ))
        };
        let user = space.rect(to);
        annot.set("Rect", rect_object(user));
        for key in [b"QuadPoints".as_slice(), b"Vertices", b"L", b"CL"] {
            if let Ok(value) = annot.get(key) {
                let value = pdf.dereference(value)?.1.clone();
                annot.set(key, points(&value)?);
            }
        }
        if let Ok(list) = annot.get(b"InkList") {
            let list = pdf.dereference(list)?.1.as_array()?.clone();
            let strokes = list
                .iter()
                .map(|s| points(pdf.dereference(s)?.1))
                .collect::<Result<Vec<_>>>()?;
            annot.set("InkList", Object::Array(strokes));
        }
        match id {
            Some(id) => *pdf.get_object_mut(id)? = Object::Dictionary(annot),
            None => {
                let mut list = list;
                list[at] = Object::Dictionary(annot);
                pdf.get_object_mut(page)?
                    .as_dict_mut()?
                    .set("Annots", Object::Array(list));
            }
        }
        Ok(())
    }
}

/// Removes an annotation and its pop-up note from a page.
pub fn remove(pdf: &mut Document, page: ObjectId, target: AnnotRef) -> Result<()> {
    let (at, mut list) = find(pdf, page, target)?;
    let annot = pdf.dereference(&list[at])?.1.as_dict()?.clone();
    ensure!(
        annot.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Widget"),
        "Form fields can't be removed"
    );
    list.remove(at);
    if let Ok(popup) = annot.get(b"Popup").and_then(Object::as_reference) {
        list.retain(|o| o.as_reference().ok() != Some(popup));
    }
    pdf.get_object_mut(page)?
        .as_dict_mut()?
        .set("Annots", Object::Array(list));
    Ok(())
}

/// How an annotation on the page responds to the pointer tool, as on main.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grip {
    /// Ink, stamps, text boxes, shapes and notes: drag to move.
    Movable { resizable: bool, keep_ratio: bool },
    /// Text markup: click to select, Delete to remove.
    Markup,
    /// Lines and polygons: selectable only.
    Fixed,
}

/// An annotation already on a page, as the pointer tool sees it.
#[derive(Clone, Debug)]
pub struct Existing {
    pub target: AnnotRef,
    pub grip: Grip,
    pub rect: Rect,
    /// Markup: one box per quadrilateral.
    pub boxes: Vec<Rect>,
}
impl Existing {
    pub fn hit(&self, [x, y]: Point) -> bool {
        let inside = |r: &Rect| x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3];
        if self.grip == Grip::Markup && !self.boxes.is_empty() {
            self.boxes.iter().any(inside)
        } else {
            inside(&self.rect)
        }
    }
}

/// The annotations on a page that the pointer tool can pick, topmost last.
pub fn existing(pdf: &Pdf, index: usize) -> Vec<Existing> {
    let Some(page) = pdf.pages().get(index) else {
        return vec![];
    };
    let Some(list) = page.raw().get::<Array>(b"Annots") else {
        return vec![];
    };
    let [a, b, c, d, e, f] = page.initial_transform(true).as_coeffs();
    let shown = |x: f64, y: f64| [(a * x + c * y + e) as f32, (b * x + d * y + f) as f32];
    let mut found = vec![];
    for (index, annot) in list
        .iter::<hayro::hayro_syntax::object::Object>()
        .enumerate()
        .take(2000)
    {
        let hayro::hayro_syntax::object::Object::Dict(annot) = annot else {
            continue;
        };
        let Some(kind) = annot.get::<Name>(b"Subtype") else {
            continue;
        };
        let grip = match kind.as_str() {
            "Ink" | "Stamp" => Grip::Movable {
                resizable: true,
                keep_ratio: true,
            },
            "FreeText" | "Square" | "Circle" => Grip::Movable {
                resizable: true,
                keep_ratio: false,
            },
            "Text" => Grip::Movable {
                resizable: false,
                keep_ratio: false,
            },
            "Highlight" | "Underline" | "StrikeOut" | "Squiggly" => Grip::Markup,
            "Line" | "Polygon" | "PolyLine" | "Caret" => Grip::Fixed,
            _ => continue,
        };
        // Hidden or locked marks stay put.
        let flags = annot.get::<u32>(b"F").unwrap_or(0);
        if flags & (2 | 32 | 128) != 0 {
            continue;
        }
        let Some(PdfRect { x0, y0, x1, y1 }) = annot.get::<PdfRect>(b"Rect") else {
            continue;
        };
        let rect = bounds([shown(x0, y0), shown(x1, y1)].into_iter());
        if !rect.iter().all(|v| v.is_finite()) {
            continue;
        }
        let mut boxes = vec![];
        if grip == Grip::Markup
            && let Some(quads) = annot.get::<Array>(b"QuadPoints")
        {
            let values = quads.iter::<f64>().take(8 * 500).collect::<Vec<_>>();
            for q in values.as_chunks::<8>().0 {
                boxes.push(bounds(
                    q.chunks(2)
                        .map(|p| shown(p[0], p[1]))
                        .collect::<Vec<_>>()
                        .into_iter(),
                ));
            }
        }
        found.push(Existing {
            target: AnnotRef {
                id: annot
                    .obj_id()
                    .map(|i| (i.obj_number, i.gen_number.clamp(0, u16::MAX as i32) as u16)),
                index,
            },
            grip,
            rect,
            boxes,
        });
    }
    found
}

/// The new size of a box dragged by its bottom-right corner, kept on the page.
pub fn resize(from: Rect, page: (f32, f32), dx: f32, dy: f32, keep_ratio: bool) -> Option<Rect> {
    let (w, h) = (from[2] - from[0], from[3] - from[1]);
    if w <= 0. || h <= 0. {
        return None;
    }
    let max_w = page.0 - from[0];
    let max_h = page.1 - from[1];
    let (mut nw, mut nh) = (
        (w + dx).clamp(4., max_w.max(4.)),
        (h + dy).clamp(4., max_h.max(4.)),
    );
    if keep_ratio {
        let scale = (nw / w)
            .max(nh / h)
            .min(max_w / w)
            .min(max_h / h)
            .max(4. / w.min(h));
        nw = w * scale;
        nh = h * scale;
    }
    Some([from[0], from[1], from[0] + nw, from[1] + nh])
}

/// A box moved by a drag, kept on the page.
pub fn moved(from: Rect, page: (f32, f32), dx: f32, dy: f32) -> Rect {
    let clamp = |v: f32, lo: f32, hi: f32| v.min(hi.max(lo)).max(lo);
    let dx = clamp(dx, -from[0], page.0 - from[2]);
    let dy = clamp(dy, -from[1], page.1 - from[3]);
    [from[0] + dx, from[1] + dy, from[2] + dx, from[3] + dy]
}

/// A `D:` date for annotations, in UTC.
pub fn pdf_date() -> String {
    let now = time::OffsetDateTime::now_utc();
    format!(
        "D:{:04}{:02}{:02}{:02}{:02}{:02}Z",
        now.year(),
        now.month() as u8,
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    )
}

/// A name no other annotation Writan made has.
pub fn unique_name() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    format!("writan-{nanos:x}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn space_inverts_the_page_transform() -> Result<()> {
        // A 200 x 100 page turned right: user (x, y) shows at (100 - y, x).
        let matrix = [0., 1., 1., 0., 0., 0.];
        let flip = [0., 1., -1., 0., 100., 0.];
        for m in [matrix, flip, [1., 0., 0., -1., 0., 792.]] {
            let space = Space::new(m)?;
            let [a, b, c, d, e, f] = m;
            for p in [[3., 4.], [50., 20.]] {
                let [x, y] = space.point(p);
                let back = [
                    (a * x as f64 + c * y as f64 + e) as f32,
                    (b * x as f64 + d * y as f64 + f) as f32,
                ];
                assert!((back[0] - p[0]).abs() < 1e-3 && (back[1] - p[1]).abs() < 1e-3);
            }
        }
        Ok(())
    }
    #[test]
    fn resize_keeps_ratio_and_stays_on_the_page() {
        let r = resize([10., 10., 30., 20.], (100., 100.), 20., 0., true).unwrap();
        assert_eq!(r, [10., 10., 50., 30.]);
        let r = resize([10., 10., 30., 20.], (40., 100.), 200., 0., true).unwrap();
        assert!((r[2] - 40.).abs() < 1e-4 && (r[3] - 25.).abs() < 1e-4);
        assert_eq!(
            moved([10., 10., 30., 20.], (100., 100.), -50., 500.),
            [0., 90., 20., 100.]
        );
    }
}
