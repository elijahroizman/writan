//! Pivot tables: summing a list up by the values in its columns.
//!
//! A table's definition and its cache are parts of their own. What someone sees is cells like any
//! others, worked out here from both, which every change writes again.

pub mod arrange;
pub mod ask;
pub mod cache;
pub mod def;
pub mod edit;
mod filter;
pub mod group;
pub mod look;
mod make;
pub mod open;
mod show;
pub(super) use show::StyleView;
mod slice;
mod source;
pub mod tally;
mod words;
mod write;

#[cfg(test)]
mod excel_tests;
#[cfg(test)]
mod tests;
