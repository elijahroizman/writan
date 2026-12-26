//! Colors: a place in the deck's color scheme, or red, green and blue.

use std::fmt::Write;

/// A slide's eight colors: background, text, shadow, title, fill, and three accents, the last two
/// for links and links already followed ([MS-PPT] 2.12.2).
pub type Scheme = [[u8; 3]; 8];

/// PowerPoint's own scheme for a file without one.
pub const DEFAULT_SCHEME: Scheme =
    [[255; 3], [0; 3], [128; 3], [0; 3], [0xBB, 0xE0, 0xE3], [0x33, 0x33, 0x99], [0, 0x99, 0x99], [0x99, 0xCC, 0]];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Color {
    Scheme(u8),
    Rgb([u8; 3]),
}

pub fn read_scheme(data: &[u8]) -> Option<Scheme> {
    let mut out = [[0; 3]; 8];
    for (color, bytes) in out.iter_mut().zip(data.get(..32)?.as_chunks::<4>().0) {
        *color = [bytes[0], bytes[1], bytes[2]];
    }
    Some(out)
}

impl Color {
    /// A color in text (`ColorIndexStruct`).
    pub fn of_text(value: u32) -> Option<Color> {
        let [r, g, b, index] = value.to_le_bytes();
        match index {
            0..=7 => Some(Color::Scheme(index)),
            0xFE => Some(Color::Rgb([r, g, b])),
            _ => None,
        }
    }

    pub fn rgb(self, scheme: &Scheme) -> [u8; 3] {
        match self {
            Color::Scheme(i) => scheme[i as usize & 7],
            Color::Rgb(rgb) => rgb,
        }
    }

    /// The color, `opacity` of it out of 65,536.
    pub fn write(self, out: &mut String, opacity: Option<u32>) {
        let tag = match self {
            Color::Scheme(i) => {
                let name = ["bg1", "tx1", "bg2", "tx2", "accent1", "accent2", "hlink", "folHlink"][i as usize & 7];
                let _ = write!(out, "<a:schemeClr val=\"{name}\"");
                "schemeClr"
            }
            Color::Rgb([r, g, b]) => {
                let _ = write!(out, "<a:srgbClr val=\"{r:02X}{g:02X}{b:02X}\"");
                "srgbClr"
            }
        };
        match opacity.filter(|&o| o < 0x1_0000) {
            Some(o) => _ = write!(out, "><a:alpha val=\"{}\"/></a:{tag}>", o as u64 * 100_000 / 0x1_0000),
            None => out.push_str("/>"),
        }
    }

    pub fn write_fill(self, out: &mut String) {
        out.push_str("<a:solidFill>");
        self.write(out, None);
        out.push_str("</a:solidFill>");
    }

    /// The color `share` of the way to `other`.
    pub fn mix(self, other: Color, share: f64, scheme: &Scheme) -> Color {
        let (a, b) = (self.rgb(scheme), other.rgb(scheme));
        Color::Rgb(std::array::from_fn(|i| (a[i] as f64 + (b[i] as f64 - a[i] as f64) * share).round() as u8))
    }
}
