// Store strokes as PDF Ink annotations with an explicit appearance stream.
// Converting at commit time keeps them anchored through later page rotations.
use anyhow::{Result, ensure};
use lopdf::{Document, Object, ObjectId, Stream, dictionary};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tool {
    #[default]
    Select,
    Pen,
    Highlight,
    Check,
    Cross,
    Signature,
    Text,
    Initials,
    Date,
    Image,
}
impl Tool {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "Add text" => Self::Text,
            "Date" => Self::Date,
            "Image" => Self::Image,
            "Pointer" => Self::Select,
            "Pen" => Self::Pen,
            "Highlighter" => Self::Highlight,
            "Check" => Self::Check,
            "Cross" => Self::Cross,
            "Add signature" => Self::Signature,
            _ => return None,
        })
    }
    pub fn width(self) -> f32 {
        if self == Self::Highlight { 12. } else { 1.8 }
    }
}
#[derive(PartialEq)]
pub struct Ink {
    tool: Tool,
    paths: Vec<Vec<[f32; 2]>>,
}
impl Ink {
    pub fn new(tool: Tool, points: Vec<[f32; 2]>, matrix: [f64; 6]) -> Result<Self> {
        let Some(&[x, y]) = points.first() else {
            anyhow::bail!("Draw on the page")
        };
        let mut paths = match tool {
            Tool::Check => vec![vec![[x - 7., y], [x - 2., y + 5.], [x + 8., y - 7.]]],
            Tool::Cross => vec![
                vec![[x - 6., y - 6.], [x + 6., y + 6.]],
                vec![[x - 6., y + 6.], [x + 6., y - 6.]],
            ],
            _ => {
                ensure!(points.len() >= 2, "Drag to draw");
                vec![points]
            }
        };
        let [a, b, c, d, e, f] = matrix;
        let det = a * d - b * c;
        ensure!(det.abs() > 1e-8, "Invalid page transform");
        for p in paths.iter_mut().flatten() {
            let (x, y) = (f64::from(p[0]) - e, f64::from(p[1]) - f);
            *p = [
                ((d * x - c * y) / det) as f32,
                ((a * y - b * x) / det) as f32,
            ];
            ensure!(p.iter().all(|n| n.is_finite()), "Invalid point");
        }
        Ok(Self { tool, paths })
    }
    pub fn attach(&self, pdf: &mut Document, id: ObjectId) -> Result<()> {
        let highlight = self.tool == Tool::Highlight;
        let width = self.tool.width();
        let mut rect = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        let mut strokes = vec![];
        let color = if highlight {
            [1., 0.85, 0.]
        } else {
            [0.08, 0.19, 0.47]
        };
        let opacity = if highlight { 0.36 } else { 1. };
        let mut stream = format!(
            "q /GS gs {} {} {} RG {width} w 1 J 1 j\n",
            color[0], color[1], color[2]
        );
        for path in &self.paths {
            let mut stroke = vec![];
            for (i, &[x, y]) in path.iter().enumerate() {
                rect = [
                    rect[0].min(x - width),
                    rect[1].min(y - width),
                    rect[2].max(x + width),
                    rect[3].max(y + width),
                ];
                stroke.extend([Object::Real(x), Object::Real(y)]);
                writeln!(stream, "{x:.3} {y:.3} {}", if i == 0 { "m" } else { "l" })?;
            }
            stream.push_str("S\n");
            strokes.push(Object::Array(stroke));
        }
        stream.push('Q');
        let bounds = Object::Array(rect.into_iter().map(Object::Real).collect());
        let form=pdf.add_object(Stream::new(dictionary!{
            "Type"=>"XObject","Subtype"=>"Form","BBox"=>bounds.clone(),
            "Resources"=>dictionary!{"ExtGState"=>dictionary!{"GS"=>dictionary!{"Type"=>"ExtGState","CA"=>opacity}}}
        },stream.into_bytes()));
        let annotation=pdf.add_object(dictionary!{
            "Type"=>"Annot","Subtype"=>"Ink","Rect"=>bounds,"P"=>id,"F"=>4,
            "InkList"=>Object::Array(strokes),"C"=>Object::Array(color.into_iter().map(Object::Real).collect()),
            "BS"=>dictionary!{"W"=>width},"CA"=>opacity,"AP"=>dictionary!{"N"=>form}
        });
        append(pdf, id, annotation)
    }
}
fn append(pdf: &mut Document, id: ObjectId, annotation: ObjectId) -> Result<()> {
    let page = pdf.get_object(id)?.as_dict()?;
    let mut annots = if page.has(b"Annots") {
        page.get_deref(b"Annots", pdf)?.as_array()?.clone()
    } else {
        vec![]
    };
    annots.push(Object::Reference(annotation));
    pdf.get_object_mut(id)?
        .as_dict_mut()?
        .set("Annots", Object::Array(annots));
    Ok(())
}

// A placed mark owns its appearance. Replaying the edit must not read an
// image from disk again, or change the date when the file is saved.
#[derive(PartialEq)]
pub enum Mark {
    Text(String),
    Image(Vec<u8>),
}
#[derive(PartialEq)]
pub struct Placement {
    pub mark: Mark,
    pub at: [f32; 2],
    pub matrix: [f64; 6],
    pub width: f32,
}
impl Placement {
    pub fn attach(&self, pdf: &mut Document, id: ObjectId) -> Result<()> {
        let (w, h, resources, content) = match &self.mark {
            Mark::Text(s) => {
                ensure!(
                    !s.trim().is_empty() && s.chars().count() <= 256,
                    "Enter up to 256 characters"
                );
                let hex = crate::forms::latin_hex(s)?;
                let font = dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"};
                let resources = dictionary! {"Font"=>dictionary!{"Helv"=>font}};
                let width = 13. * s.chars().count() as f32 + 4.;
                (
                    width,
                    18.,
                    resources,
                    format!("BT /Helv 13 Tf 0.06 0.1 0.22 rg 1 4 Td <{hex}> Tj ET"),
                )
            }
            Mark::Image(bytes) => {
                let img = crate::picture::decode(bytes)?.into_rgba8();
                let (w, h) = img.dimensions();
                let image = |data: Vec<u8>, color: &str| {
                    Stream::new(
                        dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>w,"Height"=>h,"ColorSpace"=>color,"BitsPerComponent"=>8},
                        data,
                    )
                };
                let mut rgb = Vec::with_capacity(img.len() / 4 * 3);
                let mut mask = Vec::with_capacity(img.len() / 4);
                for pixel in img.pixels() {
                    rgb.extend_from_slice(&pixel.0[..3]);
                    mask.push(pixel.0[3]);
                }
                let mut stream = image(rgb, "DeviceRGB");
                if mask.iter().any(|v| *v != 255) {
                    stream
                        .dict
                        .set("SMask", pdf.add_object(image(mask, "DeviceGray")));
                }
                let resources =
                    dictionary! {"XObject"=>dictionary!{"Picture"=>pdf.add_object(stream)}};
                let width = if self.width >= 8. {
                    self.width
                } else {
                    (w as f32).min(144.)
                };
                let height = width * h as f32 / w as f32;
                ensure!(height > 0. && height < 14400., "Invalid image size");
                (
                    width,
                    height,
                    resources,
                    format!("{width} 0 0 {height} 0 0 cm /Picture Do"),
                )
            }
        };
        // Map the lower left and basis vectors back through the page crop,
        // rotation and user-unit scale. The mark stays upright on screen.
        let [a, b, c, d, e, f] = self.matrix;
        let det = a * d - b * c;
        ensure!(det.abs() > 1e-8, "Invalid page transform");
        let [x, y] = self.at;
        let point = |x: f32, y: f32| {
            let (x, y) = (x as f64 - e, y as f64 - f);
            [
                ((d * x - c * y) / det) as f32,
                ((a * y - b * x) / det) as f32,
            ]
        };
        let [tx, ty] = point(x, y + h);
        let [x2, y2] = point(x + w, y);
        let bounds = [tx.min(x2), ty.min(y2), tx.max(x2), ty.max(y2)];
        ensure!(
            bounds.iter().all(|v| v.is_finite()),
            "Invalid annotation bounds"
        );
        let rect = Object::Array(bounds.into_iter().map(Object::Real).collect());
        let [a, b, c, d] = [d / det, -b / det, c / det, -a / det];
        let stream = format!("q {a:.8} {b:.8} {c:.8} {d:.8} {tx} {ty} cm {content} Q");
        let form=pdf.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Form","BBox"=>rect.clone(),"Resources"=>resources},stream.into_bytes()));
        let mut annot = dictionary! {"Type"=>"Annot","Subtype"=>"Stamp","Rect"=>rect,"P"=>id,"F"=>4,"AP"=>dictionary!{"N"=>form}};
        if let Mark::Text(text) = &self.mark {
            annot.set("Subtype", "FreeText");
            annot.set("Contents", lopdf::text_string(text));
            annot.set("DA", Object::string_literal("/Helv 13 Tf 0 g"));
        }
        let annotation = pdf.add_object(annot);
        append(pdf, id, annotation)
    }
}
