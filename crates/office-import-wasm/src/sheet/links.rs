//! What formulas refer to outside their own sheet, by number: other sheets, other workbooks, names and
//! tables. Excel's binary formats keep these the same way.

use std::cell::Cell;

use encoding_rs::Encoding;

use super::formula::{self, prefix, Prefix, Refs, Sheets};

/// Where a reference outside its sheet leads ([MS-XLS] 2.4.271).
#[derive(Debug)]
pub enum File {
    This,
    AddIns(Vec<String>),
    /// Another workbook: its number among them, its sheets, and its names with the sheet that has them.
    Other(usize, Vec<String>, Vec<(String, Option<usize>)>),
    /// A live link to another program, which a new file can't have.
    Live,
}

/// A table, as formulas name it: its columns in order.
pub struct Table {
    pub id: u32,
    pub name: String,
    pub columns: Vec<String>,
}

/// What formulas refer to by number.
pub struct Links {
    /// How text in tokens is written, in files that aren't Unicode.
    pub page: &'static Encoding,
    /// This workbook's sheets by their place in the file.
    pub sheets: Vec<Option<String>>,
    pub files: Vec<File>,
    /// `ExternSheet`: a file, and its first and last sheet.
    pub places: Vec<(u32, i32, i32)>,
    pub names: Vec<Option<String>>,
    /// The sheet that has each name, if it isn't the whole workbook's, and the one being read.
    pub owners: Vec<Option<usize>>,
    pub current: Cell<Option<usize>>,
    /// Excel 5's: each one's sheet in this workbook if that's what it is, and the names it has.
    pub old: Vec<(Option<String>, Vec<String>)>,
    pub tables: Vec<Table>,
}

impl Refs for Links {
    fn name(&self, n: u32) -> Option<String> {
        let at = n.checked_sub(1)? as usize;
        let name = self.names.get(at)?.clone()?;
        let owner = self.owners.get(at).copied().flatten().filter(|o| Some(*o) != self.current.get());
        // Another sheet's own.
        Some(owner.and_then(|o| self.sheets.get(o)?.as_deref()).map(|s| prefix(None, s, None)).unwrap_or_default() + &name)
    }

    fn outside_name(&self, sheets: Sheets, n: u32) -> Option<String> {
        let at = n.checked_sub(1)? as usize;
        let n = match sheets {
            Sheets::Listed(n) => n as usize,
            Sheets::Old(file, ..) => {
                return if file < 0 { self.name(n) } else { formula::function(self.old.get((file as usize).checked_sub(1)?)?.1.get(at)?) };
            }
        };
        let (file, first, _) = *self.places.get(n)?;
        match self.files.get(file as usize)? {
            // A name of this workbook's, with or without the sheet that has it.
            File::This => match usize::try_from(first).ok().and_then(|n| self.sheets.get(n)?.as_deref()) {
                Some(sheet) => Some(prefix(None, sheet, None) + &self.names.get(at)?.clone()?),
                None => self.name(at as u32 + 1),
            },
            File::AddIns(names) => names.get(at).cloned(),
            File::Other(n, sheets, names) => {
                let (name, sheet) = names.get(at)?;
                Some(match sheet.and_then(|s| sheets.get(s)) {
                    Some(s) => prefix(Some(*n), s, None) + name,
                    None => format!("[{n}]!{name}"),
                })
            }
            File::Live => None,
        }
    }

    fn sheets(&self, sheets: Sheets) -> Option<Prefix> {
        let of = |n: u16| self.sheets.get(n as usize)?.as_deref();
        let (file, first, last) = match sheets {
            Sheets::Listed(n) => *self.places.get(n as usize)?,
            Sheets::Old(file, first, last) if file < 0 => {
                return Some(match first {
                    0xFFFF => Prefix::Gone,
                    _ => Prefix::Is(prefix(None, of(first)?, Some(of(last)?))),
                });
            }
            Sheets::Old(file, ..) => {
                let own = self.old.get(usize::try_from(file).ok()?.checked_sub(1)?)?.0.as_deref()?;
                return Some(Prefix::Is(prefix(None, own, None)));
            }
        };
        let (Ok(first), Ok(last)) = (u16::try_from(first), u16::try_from(last)) else { return Some(Prefix::Gone) };
        match self.files.get(file as usize)? {
            File::This => Some(Prefix::Is(prefix(None, of(first)?, Some(of(last)?)))),
            File::Other(n, sheets, _) => Some(Prefix::Is(prefix(Some(*n), sheets.get(first as usize)?, Some(sheets.get(last as usize)?)))),
            _ => None,
        }
    }

    fn table(&self, list: u32, columns: Option<(u16, u16)>, rows: u8) -> Option<String> {
        let table = self.tables.iter().find(|t| t.id == list)?;
        let rows: &[&str] = match rows {
            0 | 4 => &[],
            1 => &["[#All]"],
            2 => &["[#Headers]"],
            6 => &["[#Headers]", "[#Data]"],
            8 => &["[#Totals]"],
            0xC => &["[#Data]", "[#Totals]"],
            0x10 => &["[#This Row]"],
            _ => return None,
        };
        let column = |n: u16| {
            let mut out = String::from("[");
            for c in table.columns.get(n as usize)?.chars() {
                if matches!(c, '[' | ']' | '#' | '\'') {
                    out.push('\'');
                }
                out.push(c);
            }
            Some(out + "]")
        };
        let columns = match columns {
            None => String::new(),
            Some((a, b)) if a == b => column(a)?,
            Some((a, b)) => format!("{}:{}", column(a)?, column(b)?),
        };
        Some(match (rows, columns.as_str()) {
            ([], "") => format!("{}[]", table.name),
            ([one], "") => format!("{}{one}", table.name),
            ([], c) if !c.contains("]:[") => format!("{}{c}", table.name),
            _ => {
                let all: Vec<&str> = rows.iter().copied().chain(Some(&columns[..]).filter(|c| !c.is_empty())).collect();
                format!("{}[{}]", table.name, all.join(","))
            }
        })
    }

    fn text(&self, bytes: &[u8]) -> String {
        self.page.decode_without_bom_handling(bytes).0.into_owned()
    }
}
