//! A Word document on its way from another format: [`model`] is what the readers of `.doc`, `.rtf` and
//! `.odt` make, and [`write`] turns it into a `.docx`.

pub mod model;
pub mod write;
