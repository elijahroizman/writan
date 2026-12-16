// Store strokes as PDF Ink annotations with an explicit appearance stream.
// Converting at commit time keeps them anchored through later page rotations.
use anyhow::{Result, ensure};
use lopdf::{Document, Object, ObjectId, Stream, dictionary};
use std::fmt::Write;

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Tool {
    #[default]
    Select,
    Pen,
    Highlight,
    Check,
    Cross,
    Signature,
}
impl Tool {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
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
}
