//! Excel (.xlsx): the workbook's sheets, their cells and merged ranges. The style sheet, number
//! formats, column widths, conditional formatting and defined names stay in the package
//! (and the sheets' origins) for the Excel layer. Charts are read into the model ([`chart`]).

pub mod chart;
mod chart_look;
mod chart_plots;
pub mod comments;
pub mod dates;
pub mod drawings;
pub mod frames;
pub mod header_pictures;
pub mod links;
mod names;
pub mod numfmt;
pub mod props;
mod read;
pub mod shapes;
mod write;

pub use props::{escape, read_color, read_run_props, unescape, INDEXED, THEME_INDEX};
pub use read::read;
pub use write::{color as write_color, is_saved_error, write, HELD};

pub(crate) fn generated_sheet_names(sheets: &[crate::model::Sheet]) -> crate::Result<Vec<String>> {
    write::sheet_names(sheets, true)
}
