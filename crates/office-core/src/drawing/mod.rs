//! DrawingML, the part of Office Open XML that Word, PowerPoint and Excel share: themes,
//! colors, and the shape properties of drawing objects.

pub mod alt;
pub mod color;
pub mod look;
pub mod shape;
pub mod split_pie;
pub mod theme;

pub use alt::AltText;
pub use color::{preset_color, said, say, Color, ColorBase, Rgb, Rgba};
pub use shape::{Fill, Line, ShapeProps, Xfrm};
pub use theme::{FontScheme, FontSet, Theme};
