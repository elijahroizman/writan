//! Word (.docx): the body's paragraphs and tables. Styles, numbering, sections, headers and
//! footers, notes, comments and tracked changes stay in the package (and in raw nodes) for the
//! Word layer.

mod cells;
pub mod controls;
mod props;
mod read;
mod slots;
mod write;

pub use cells::{cell_mark, cell_width, goes_on, tcs, Tc, CELL_MARKS, SET_ASIDE};
pub use props::{
    name_theme_color, patch_para_props, patch_run_props, read_para_props, read_run_props, read_shading, theme_color, toggle, val,
    write_color, write_shading, PPR, RPR,
};
pub use read::{read, read_blocks_in, read_blocks_to_show, read_inlines_in};
pub use write::{compat, declare_para_ids, default_styles, object_in, object_in_mut, plain_table, write, write_blocks};
