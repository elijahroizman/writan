//! A Word document on its way from another format: [`model`] is what the readers of `.doc`, `.rtf` and
//! `.odt` make, and [`write`] turns it into a `.docx`. The rest is what more than one of them needs.

pub mod art;
pub mod diff;
pub mod fields;
pub mod grid;
pub mod model;
pub mod write;

#[cfg(test)]
mod tests;
