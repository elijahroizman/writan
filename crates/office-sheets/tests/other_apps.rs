//! LibreOffice reads what the Excel layer writes as Excel would: formats, formulas, widths.
//! Needs `soffice`, so it's ignored by default: `cargo test -p office-sheets -- --ignored`.

use std::process::Command;

use office_core::model::{Body, CellRef, Value};
use office_core::{Compiler, Document, Kind};
use office_sheets::*;
