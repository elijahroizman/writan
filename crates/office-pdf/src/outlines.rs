//! The outlines of text, for WordArt: the slides engine bends them along its curves and draws them
//! as paths, on the screen and in PDFs alike.

use std::fmt::Write;

use serde::{Deserialize, Serialize};
use ttf_parser::OutlineBuilder;

use crate::fonts::{FontSpec, FontStore, Fonts};

/// The size the outlines are in, in pixels.
const EM: f64 = 1000.0;
/// How much text one request answers.
const MAX_CHARS: usize = 20_000;

#[derive(Debug, Deserialize)]
pub struct OutlineRequest {
    /// A CSS font. Its size doesn't matter.
    pub font: String,
    pub text: String,
    #[serde(default)]
    pub rtl: bool,
}

#[derive(Debug, Serialize)]
pub struct Outline {
    /// How wide the text is, at 1000 pixels to the em.
    pub width: f64,
    /// The letters: `G` and where the middle of the next one is, then its SVG path commands (`M`,
    /// `L`, `Q`, `C`, `Z`) with every number after a space. The baseline is at 0, with y down.
    pub d: String,
}

struct Pen<'a> {
    out: &'a mut String,
    scale: f64,
    x: f64,
    y: f64,
}

impl Pen<'_> {
    fn put(&mut self, letter: char, points: &[f32]) {
        self.out.push(letter);
        for p in points.as_chunks::<2>().0 {
            let (x, y) = (self.x + f64::from(p[0]) * self.scale, self.y - f64::from(p[1]) * self.scale);
            let _ = write!(self.out, " {x:.0} {y:.0}");
        }
    }
}

impl OutlineBuilder for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.put('M', &[x, y]);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.put('L', &[x, y]);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.put('Q', &[x1, y1, x, y]);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.put('C', &[x1, y1, x2, y2, x, y]);
    }
    fn close(&mut self) {
        self.out.push('Z');
    }
}

/// Each request's outline, shaped and in the fonts a PDF would embed for it, or `None` for text
/// with a letter none of the fonts has.
pub fn text_outlines(requests: &[OutlineRequest], fonts: &std::collections::HashMap<&str, &[u8]>) -> Vec<Option<Outline>> {
    let store = FontStore::new(fonts);
    let mut fonts = Fonts::new(&store);
    let mut left = MAX_CHARS;
    let mut one = |r: &OutlineRequest| {
        left = left.checked_sub(r.text.chars().count())?;
        let mut spec = FontSpec::parse(&r.font);
        spec.size = EM;
        let shaped = fonts.shape(&r.text, &spec, r.rtl.then_some(true), false, 0.0).ok().filter(|s| !s.missing)?;
        let mut d = String::new();
        fonts.outline(&shaped, &mut |middle, face, gid, [x, y], scale| {
            if let Some(middle) = middle {
                let _ = write!(d, "G {middle:.0}");
            }
            face.outline_glyph(gid, &mut Pen { out: &mut d, scale, x, y });
        });
        Some(Outline { width: shaped.width, d })
    };
    requests.iter().map(&mut one).collect()
}
