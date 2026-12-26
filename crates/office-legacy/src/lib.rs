//! What Writan's converters share (`office-ppt-wasm` for `.ppt`, `office-import-wasm` for the rest).
//!
//! - [`records`] and [`shape`] read the drawings that old Word, Excel and PowerPoint files keep the
//!   same way ([MS-ODRAW]), and [`picture`] their pictures.
//! - [`geometry`], [`paint`] and [`color`] write those as DrawingML.
//! - [`package`] is the new Office file being written.

pub mod color;
pub mod geometry;
pub mod language;
pub mod package;
pub mod paint;
pub mod picture;
pub mod records;
pub mod shape;
pub mod xml;
