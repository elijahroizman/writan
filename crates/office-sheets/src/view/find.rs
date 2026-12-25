//! Find: the cells whose displayed text has a query, fast enough to run on every letter typed.

use std::collections::HashMap;

use office_core::model::{CellRef, Sheet, SheetCell, SheetRow, Value};
use office_engine::text::Needle;

use super::SheetsView;
use crate::numfmt::Reader;

/// The cells Find found, and what for.
#[derive(Default)]
pub struct Found {
    pub query: String,
    /// In reading order, on every sheet: (sheet, cell).
    pub cells: Vec<(usize, CellRef)>,
    needle: Needle,
    /// The workbook they were found in ([`SheetsView::revision`]).
    revision: u64,
}

impl SheetsView {
    /// Cells showing `query` (any case), in reading order, on every sheet: (sheet, cell).
    pub fn find(&self, query: &str) -> Vec<(usize, CellRef)> {
        let mut found = Found::default();
        self.find_again(&mut found, query);
        found.cells
    }

    /// [`Self::find`] for a query being typed: when it only got longer and the workbook is as it
    /// was, looks through the cells found before.
    pub fn find_again(&self, found: &mut Found, query: &str) {
        let needle = Needle::new(query);
        let mut looker = Looker::new(self, &needle);
        let sheets = self.sheets();
        if found.revision == self.revision && needle.narrows(&found.needle) {
            let mut cursor = Cursor::default();
            found.cells.retain(|&(si, at)| cursor.cell(sheets, si, at).is_some_and(|c| looker.shows(c)));
        } else {
            found.cells = Vec::new();
            if !needle.is_empty() {
                for (si, s) in sheets.iter().enumerate() {
                    for r in &s.rows {
                        looker.look(si, r, &mut found.cells);
                    }
                }
            }
        }
        found.cells.shrink_to_fit();
        found.query = query.to_string();
        found.needle = needle;
        found.revision = self.revision;
    }
}

/// Reads cells that come in reading order.
#[derive(Default)]
struct Cursor {
    sheet: usize,
    /// Where the last cell's row was in the sheet's, and where in the row the next can be.
    row: usize,
    cell: usize,
}

impl Cursor {
    fn cell<'a>(&mut self, sheets: &'a [Sheet], sheet: usize, at: CellRef) -> Option<&'a SheetCell> {
        if sheet != self.sheet {
            *self = Cursor { sheet, ..Default::default() };
        }
        let rows = &sheets.get(sheet)?.rows;
        if rows.get(self.row)?.index != at.row {
            self.cell = 0;
            self.row += 1;
            // Most often, it's the next one.
            if rows.get(self.row)?.index != at.row {
                self.row += rows[self.row..].partition_point(|r| r.index < at.row);
            }
        }
        let cells = &rows.get(self.row)?.cells;
        self.cell += cells.get(self.cell..)?.iter().position(|c| c.col >= at.col)?;
        let cell = &cells[self.cell];
        (rows[self.row].index == at.row && cell.col == at.col).then_some(cell)
    }
}

/// How many of the numbers it looked at a [`Looker`] remembers.
const REMEMBERED: usize = 4096;

/// Looks for a query in what cells show.
struct Looker<'a> {
    view: &'a SheetsView,
    needle: &'a Needle,
    system: crate::dates::DateSystem,
    readers: Vec<Reader<'a>>,
    by_code: HashMap<&'a str, u32>,
    /// Each style's reader, from 1, or 0 before it's needed.
    of_style: Vec<u32>,
    text: String,
    /// Numbers with a format that takes long to work out, such as a date's, by a hash of both:
    /// the reader, the number and whether it shows the query. The same dates tend to come again.
    seen: Vec<(u32, u64, bool)>,
}

impl<'a> Looker<'a> {
    fn new(view: &'a SheetsView, needle: &'a Needle) -> Looker<'a> {
        let excel = crate::excel(&view.doc);
        Looker {
            view,
            needle,
            system: excel.map(|x| x.date_system).unwrap_or_default(),
            readers: Vec::new(),
            by_code: HashMap::new(),
            of_style: vec![0; excel.map_or(0, |x| x.styles.len()) + 1],
            text: String::new(),
            seen: Vec::new(),
        }
    }

    /// Which reader shows a style's values.
    fn reader(&mut self, style: u32) -> u32 {
        // Every style past the end is the default one.
        let style = (style as usize).min(self.of_style.len() - 1);
        if self.of_style[style] == 0 {
            let code = crate::excel(&self.view.doc).map_or("General", |x| x.styles.format_code(style as u32));
            let next = self.readers.len() as u32 + 1;
            self.of_style[style] = *self.by_code.entry(code).or_insert(next);
            if self.of_style[style] == next {
                self.readers.push(Reader::new(code, self.system));
            }
        }
        self.of_style[style] - 1
    }

    /// Adds the row's cells that show the query. A call for each row, not one loop over them all:
    /// a browser that swaps in faster code for what runs often can do it only between calls, and
    /// the first letter would be found with the slow code.
    #[inline(never)]
    fn look(&mut self, sheet: usize, row: &SheetRow, out: &mut Vec<(usize, CellRef)>) {
        out.extend(row.cells.iter().filter(|c| self.shows(c)).map(|c| (sheet, CellRef::new(row.index, c.col))));
    }

    /// Whether what the cell shows has the query.
    fn shows(&mut self, cell: &SheetCell) -> bool {
        if cell.value.is_empty() {
            return false;
        }
        let at = self.reader(cell.style.unwrap_or(0));
        let reader = &self.readers[at as usize];
        if let Some(text) = reader.quick(&cell.value, &mut self.text) {
            return self.needle.is_in(text);
        }
        let Value::Number(n) = cell.value else { return self.needle.is_in(&reader.show(&cell.value)) };
        let bits = n.to_bits();
        if self.seen.is_empty() {
            self.seen = vec![(u32::MAX, 0, false); REMEMBERED];
        }
        let hash = (bits ^ u64::from(at)).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - REMEMBERED.ilog2());
        let slot = &mut self.seen[hash as usize];
        if (slot.0, slot.1) != (at, bits) {
            *slot = (at, bits, self.needle.is_in(&reader.show(&cell.value)));
        }
        slot.2
    }
}

#[cfg(test)]
mod tests {
    use office_core::model::{Kind, Range, Run};
    use office_engine::collab::TestRoom;
    use office_engine::text::find_ci;

    use super::super::{FormatPatch, SortKey};
    use super::*;

    /// Every cell's text, worked out and searched on its own.
    fn reference(v: &SheetsView, query: &str) -> Vec<(usize, CellRef)> {
        let mut out = Vec::new();
        for (si, s) in v.sheets().iter().enumerate() {
            for r in &s.rows {
                for c in &r.cells {
                    let at = CellRef::new(r.index, c.col);
                    if !find_ci(&crate::display(&v.doc, si, at), query).is_empty() {
                        out.push((si, at));
                    }
                }
            }
        }
        out
    }

    struct Random(u32);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (self.0 >> 16) as usize % n
        }
        fn pick<T: Copy>(&mut self, from: &[T]) -> T {
            from[self.below(from.len())]
        }
    }

    #[rustfmt::skip]
    const TYPED: &[&str] = &[
        "1", "12", "-12.5", "1234567.891", "0.005", "0", "2026-01-12", "1/12/2026 13:12", "12%", "$1,212.12", "TRUE", "Total 12", "total",
        "İstanbul", "i\u{307}stanbul", "ISTANBUL", "ΟΔΟΣ", "οδος", "Straße", "STRASSE ẞ", "\u{212A}elvin", "中文字", "👍 ok", "é", "e\u{301}",
        "=A1&\"1\"", "=A1+1", "=1/0", "=SUM(A1:C3)", "",
    ];
    #[rustfmt::skip]
    const FORMATS: &[&str] = &[
        "General", "0", "0.00", "#,##0", "#,##0.00", "\"$\"#,##0.00", "0%", "0.0%", "yyyy-mm-dd", "d-mmm-yy", "dddd, mmmm d, yyyy", "h:mm AM/PM",
        "0.00E+00", "# ?/?", "@", "\"no. \"@", "0;-0;\"zero\";\"[\"@\"]\"", "_(\"$\"* #,##0.00_);_(\"$\"* \\(#,##0.00\\);_(\"$\"* \"-\"??_);_(@_)",
        "[Red]0.0;[Blue]-0.0", "[>10]\"big \"0;0", "00000", "#.##", "#,##0,", "", ";;;",
    ];
    #[rustfmt::skip]
    const LETTERS: &[&str] = &[
        "1", "2", "0", ".", ",", "-", "$", "%", "t", "T", "o", "a", "i", "I", "İ", "\u{307}", "s", "ς", "Σ", "ß", "k", "\u{212A}", "中", "👍", "e",
        "\u{301}", " ", "J",
    ];

    fn change(v: &mut SheetsView, r: &mut Random) {
        let sheet = r.below(v.sheets().len());
        let at = CellRef::new(r.below(7) as u32, r.below(4) as u32);
        let range = Range { start: at, end: CellRef::new(at.row + r.below(3) as u32, at.col + r.below(3) as u32) };
        match r.below(16) {
            0..=4 => v.set_input(sheet, at, r.pick(TYPED)),
            5..=7 => v.format(sheet, range, &FormatPatch { number_format: Some(r.pick(FORMATS).into()), ..Default::default() }),
            8 => drop(v.undo()),
            9 => drop(v.redo()),
            10 => v.shift_rows(sheet, at.row, [1, -1][r.below(2)]),
            11 => v.shift_cols(sheet, at.col, [1, -1][r.below(2)]),
            12 if v.sheets().len() < 3 => v.add_sheet(),
            12 => v.delete_sheet(sheet),
            13 => v.hide_sheet(sheet, r.below(2) == 0),
            14 => drop(v.sort(
                sheet,
                Range { start: CellRef::new(0, 0), end: CellRef::new(6, 3) },
                &[SortKey { col: 0, desc: r.below(2) == 0 }],
                Some(false),
            )),
            _ => {
                let to = r.below(v.sheets().len());
                v.move_sheet(sheet, to);
            }
        }
    }

    /// Types, deletes, pastes over or repeats a query, or starts another once it's long.
    fn edit(query: &mut String, r: &mut Random) {
        if query.chars().count() > 3 {
            query.clear();
        }
        let mut chars: Vec<char> = query.chars().collect();
        match r.below(10) {
            0..=2 => query.push_str(r.pick(&LETTERS[..5])),
            3..=4 => query.push_str(r.pick(LETTERS)),
            5 => {
                let i = r.below(chars.len() + 1);
                chars.splice(i..i, r.pick(LETTERS).chars());
                *query = chars.into_iter().collect();
            }
            6 => drop(query.pop()),
            7 => {
                if !chars.is_empty() {
                    chars.remove(0);
                }
                *query = chars.into_iter().collect();
            }
            8 => *query = r.pick(TYPED).to_string(),
            _ => {}
        }
    }

    #[test]
    fn finds_what_a_search_of_every_cell_does_whatever_is_typed_and_changed() {
        let rounds = std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(150);
        let blank = SheetsView::blank(Kind::Sheets).save().unwrap();
        let mut r = Random(7);
        let (mut some, mut narrowed) = (0, 0);
        for round in 0..rounds {
            let mut room = TestRoom::from_views((0..2).map(|_| SheetsView::open(&blank, "Book.xlsx").unwrap()).collect::<Vec<_>>());
            for _ in 0..25 {
                change(&mut room.views[0], &mut r);
            }
            room.sync();
            let mut typing = [(Found::default(), String::new()), (Found::default(), String::new())];
            for step in 0..40 {
                if r.below(3) == 0 {
                    let who = r.below(2);
                    change(&mut room.views[who], &mut r);
                    if r.below(2) == 0 {
                        room.sync();
                    }
                }
                for (v, (found, query)) in room.views.iter().zip(&mut typing) {
                    if r.below(12) == 0 {
                        // An agent's find clears the list.
                        v.find_again(found, "");
                    }
                    edit(query, &mut r);
                    narrowed +=
                        usize::from(found.revision == v.revision && !found.cells.is_empty() && Needle::new(query).narrows(&found.needle));
                    v.find_again(found, query);
                    let expected = reference(v, query);
                    assert_eq!(found.cells, expected, "round {round}, step {step}, {query:?}");
                    assert_eq!(v.find(query), expected);
                    some += usize::from(!expected.is_empty());
                }
            }
        }
        assert!(some > rounds * 3 && narrowed > rounds, "{some} with matches, {narrowed} narrowed");
    }

    #[test]
    fn a_longer_query_can_match_where_the_shorter_did_not() {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, CellRef::new(0, 0), "İ");
        let mut found = Found::default();
        v.find_again(&mut found, "i");
        assert_eq!(found.cells, []);
        v.find_again(&mut found, "i\u{307}");
        assert_eq!(found.cells, [(0, CellRef::new(0, 0))]);
    }

    #[test]
    fn finds_text_with_formats_of_its_own_and_in_hidden_rows() {
        let mut v = SheetsView::blank(Kind::Sheets);
        let run = |text: &str| Run { text: text.into(), ..Default::default() };
        v.sheets_mut()[0].set(CellRef::new(2, 1), Value::Rich(vec![run("half and "), run("HALF")].into()));
        v.set_input(0, CellRef::new(3, 0), "and h");
        v.set_row_height(0, 2, Some(0.0));
        assert_eq!(v.find("AND H"), [(0, CellRef::new(2, 1)), (0, CellRef::new(3, 0))]);
    }
}
