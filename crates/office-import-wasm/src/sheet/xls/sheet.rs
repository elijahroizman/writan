//! A sheet: its cells and their formulas, rows and columns, and how it's shown and printed.

use std::collections::HashMap;

use office_legacy::picture::Store;
use office_legacy::records::{u16_at, u32_at, Bytes};

use super::super::book::*;
use super::super::formula::From;
use super::biff::{id, is_start, utf16, Rec, Recs};
use super::{chart, drawing, rules, Globals};

/// A formula several cells have, and where.
#[derive(Clone, Copy)]
struct Shared<'a> {
    kind: u16,
    area: Area,
    tokens: &'a [u8],
    extra: &'a [u8],
    record: &'a [u8],
}

/// A formula's result, or that it's a text in the next record.
enum Outcome {
    Is(Value),
    Text,
}

struct Reader<'g, 'a> {
    globals: &'g Globals<'a>,
    /// By the cell that has it.
    shared: HashMap<(u32, u32), Vec<Shared<'a>>>,
    sheet: Sheet,
    /// Excel 2 keeps the format of the next cell in a record before it, where there are many.
    next_format: u16,
}

/// Reads the sheet that starts at `at`, the `n`th in the new file.
pub fn read<'a>(globals: &Globals<'a>, at: usize, n: usize, book: &mut Book, parts: &mut Parts, store: &mut Store) -> Sheet {
    let mut recs = Recs::new(globals.stream, at);
    let Some(start) = recs.next().filter(|r| is_start(r.id)) else { return Sheet::default() };
    if globals.version >= 5 && u16_at(start.data, 2) == Some(0x20) {
        return chart_sheet(globals, recs, book, parts);
    }
    let mut out = Reader {
        globals,
        shared: shared_formulas(globals, recs.clone()),
        sheet: Sheet { page: Page { margins: [0.75, 0.75, 1.0, 1.0, 0.5, 0.5], ..Page::default() }, ..Sheet::default() },
        next_format: 0,
    };
    let mut rules = rules::Rules::new(globals.filters.iter().find(|f| f.0 == n).map(|f| f.1));
    let mut drawn = drawing::Drawn::default();
    while let Some(rec) = recs.next() {
        if rec.id == id::EOF {
            break;
        }
        if is_start(rec.id) {
            // A chart, of the object before it.
            drawn.chart(rec.at);
            recs.skip_substream();
            continue;
        }
        if out.cell(rec, &mut recs, book).is_none() {
            calculation(rec, book);
            out.setting(rec, &mut recs);
            rules.record(globals, rec, &mut out.sheet, book);
            drawn.record(globals, rec, &mut recs, &mut out.sheet, parts);
        }
    }
    let mut sheet = out.sheet;
    rules.finish(&mut sheet);
    drawn.finish(globals, &mut sheet, book, parts, store);
    sheet
}

/// How formulas are worked out, which each sheet says for the whole workbook.
fn calculation(rec: Rec, book: &mut Book) {
    let n = u16_at(rec.data, 0).unwrap_or(0);
    match rec.id {
        id::CALC_MODE => book.manual = n == 0,
        id::ITERATION if n == 1 => _ = book.iterate.get_or_insert((100, 0.001)),
        id::CALC_COUNT => book.steps.0 = n as u32,
        id::DELTA => book.steps.1 = rec.data.first_chunk().map_or(0.001, |b| f64::from_le_bytes(*b)),
        _ => {}
    }
}

/// A sheet that's one chart.
fn chart_sheet(globals: &Globals, recs: Recs, book: &mut Book, parts: &mut Parts) -> Sheet {
    let mut sheet = Sheet { is_chart: true, ..Sheet::default() };
    let mut reader = Reader { globals, shared: HashMap::new(), sheet: Sheet::default(), next_format: 0 };
    let mut settings = recs.clone();
    while let Some(rec) = settings.next().filter(|r| r.id != id::EOF) {
        reader.setting(rec, &mut settings);
    }
    (sheet.page, sheet.tab) = (reader.sheet.page, reader.sheet.tab);
    sheet.view.zoom = reader.sheet.view.zoom;
    match chart::read(globals, recs, book) {
        Some(chart) => drawing::chart_sheet(&mut sheet, chart, parts),
        // An empty sheet in its place, for there's nothing to show.
        None => sheet.is_chart = false,
    }
    sheet
}

/// The shared and array formulas and tables. Each follows the first cell that has it, and others that
/// come before can use it too.
fn shared_formulas<'a>(globals: &Globals<'a>, recs: Recs<'a>) -> HashMap<(u32, u32), Vec<Shared<'a>>> {
    let mut out: HashMap<_, Vec<Shared>> = HashMap::new();
    let mut last = None;
    for rec in recs {
        match rec.id {
            id::EOF => break,
            id::FORMULA | 0x206 | 0x406 => last = u16_at(rec.data, 0).zip(u16_at(rec.data, 2)),
            id::SHARED_FORMULA | id::ARRAY | id::TABLE => {
                let mut read = || {
                    let mut data = Bytes(rec.data);
                    let (top, bottom) = (data.u16()?, data.u16()?);
                    let across = data.take(2)?;
                    let area = Area::new(top as u32, across[0] as u32, bottom as u32, across[1] as u32)?;
                    let (tokens, extra) = if rec.id == id::TABLE {
                        (&[][..], &[][..])
                    } else {
                        data.take(match (rec.id, globals.version) {
                            (id::ARRAY, 5..) => 6,
                            _ => 2,
                        })?;
                        let len = data.u16()? as usize;
                        (data.take(len)?, data.0)
                    };
                    let shared = Shared { kind: rec.id, area, tokens, extra, record: rec.data };
                    let (row, col) = last?;
                    let place = (row as u32, col as u32);
                    let corner = (area.top, area.left);
                    let mut add = |place| {
                        // One is usual, and a damaged file could have any number.
                        let list = out.entry(place).or_default();
                        if list.len() < 16 {
                            list.push(shared);
                        }
                    };
                    if corner != place {
                        add(corner);
                    }
                    add(place);
                    Some(())
                };
                read();
            }
            _ => {}
        }
    }
    out
}

/// A number in four bytes ([MS-XLS] 2.5.217).
pub fn rk(v: u32) -> f64 {
    let n = if v & 2 != 0 { ((v as i32) >> 2) as f64 } else { f64::from_bits(((v & !3) as u64) << 32) };
    if v & 1 != 0 {
        n / 100.0
    } else {
        n
    }
}

impl<'a> Reader<'_, 'a> {
    /// Reads a record with cells in it. `None` for any other.
    fn cell(&mut self, rec: Rec<'a>, recs: &mut Recs<'a>, book: &mut Book) -> Option<()> {
        let version = self.globals.version;
        let mut data = Bytes(rec.data);
        let known = matches!(
            rec.id,
            id::BLANK
                ..=id::BOOL_OR_ERROR
                    | id::RK
                    | id::LABEL_SHARED
                    | id::RICH_LABEL
                    | id::MULTI_RK
                    | id::MULTI_BLANK
                    | id::FORMULA
                    | 0x206
                    | 0x406
        ) || (version == 2 && (1..=5).contains(&rec.id));
        if !known {
            return None;
        }
        let mut read = || {
            let (row, col) = (data.u16()? as u32, data.u16()? as u32);
            let mut format = if version == 2 {
                let look = data.take(3)?;
                match look[0] & 0x3F {
                    0x3F => self.next_format,
                    n => n as u16,
                }
            } else {
                data.u16()?
            };
            let looks = &self.globals.looks;
            let mut cell = Cell { col, style: looks.place(format), ..Cell::default() };
            match rec.id {
                0x02 if version == 2 => cell.value = Value::Number(data.u16()? as f64),
                id::BLANK | 0x01 => {}
                id::NUMBER | 0x03 => cell.value = Value::Number(f64::from_le_bytes(data.take(8)?.try_into().ok()?)),
                id::RK => cell.value = Value::Number(rk(data.u32()?)),
                id::BOOL_OR_ERROR | 0x05 => {
                    let v = data.take(2)?;
                    cell.value = if v[1] == 0 { Value::Bool(v[0] != 0) } else { Value::Error(error(v[0])) };
                }
                id::LABEL_SHARED => {
                    let n = data.u32()?;
                    cell.value = if (n as usize) < book.texts.list.len() { Value::Shared(n) } else { Value::Empty };
                }
                id::LABEL | id::RICH_LABEL | 0x04 => {
                    let text = self.globals.letters.counted(&mut data, version == 2)?;
                    let runs: Vec<(u16, u16)> = match (rec.id, version) {
                        (id::RICH_LABEL, 8) => {
                            data.u16()?;
                            std::iter::from_fn(|| Some((data.u16()?, data.u16()?))).collect()
                        }
                        (id::RICH_LABEL, _) => {
                            data.take(1)?;
                            data.0.as_chunks::<2>().0.iter().map(|r| (r[0] as u16, r[1] as u16)).collect()
                        }
                        _ => Vec::new(),
                    };
                    cell.value = Value::Shared(book.texts.add(looks.rich(&text, &runs)));
                }
                id::MULTI_RK => {
                    // The last two bytes are the last column.
                    let mut col = col;
                    loop {
                        let value = Value::Number(rk(data.u32()?));
                        self.sheet.put(row, Cell { col, style: self.globals.looks.place(format), value, formula: None });
                        if data.0.len() < 8 {
                            return Some(());
                        }
                        format = data.u16()?;
                        col += 1;
                    }
                }
                id::MULTI_BLANK => {
                    let mut col = col;
                    loop {
                        self.sheet.put(row, Cell { col, style: self.globals.looks.place(format), ..Cell::default() });
                        if data.0.len() < 4 {
                            return Some(());
                        }
                        format = data.u16()?;
                        col += 1;
                    }
                }
                _ => {
                    let value = data.take(8)?;
                    let mut result = result(value);
                    let len = match version {
                        2 => data.take(2)?[1] as usize,
                        3 | 4 => {
                            data.u16()?;
                            data.u16()? as usize
                        }
                        _ => {
                            // Programs that can't work a formula out say so, and that it's 0.
                            if data.take(6)?[0] & 2 != 0 && matches!(result, Outcome::Is(Value::Number(0.0))) {
                                result = Outcome::Is(Value::Empty);
                            }
                            data.u16()? as usize
                        }
                    };
                    let tokens = data.take(len);
                    while matches!(recs.peek()?.id, id::SHARED_FORMULA | id::ARRAY | id::TABLE | 0x21 | 0x36 | 0x37) {
                        recs.next();
                    }
                    cell.value = match result {
                        Outcome::Is(value) => value,
                        Outcome::Text => match recs.next_if(id::STRING).or_else(|| recs.next_if(0x07)) {
                            Some(text) if version == 8 => {
                                let text = recs.pieces(text).rich().map(|t| t.0).unwrap_or_default();
                                Value::Text(text.into())
                            }
                            Some(text) => Value::Text(self.globals.letters.counted(&mut Bytes(text.data), version == 2)?.into()),
                            None => Value::Text("".into()),
                        },
                    };
                    cell.formula = tokens.and_then(|t| self.formula(t, data.0, (row, col))).map(Box::new);
                    // What's left of a formula that can't be kept is an ordinary value.
                    if let (None, Value::Text(text)) = (&cell.formula, &cell.value) {
                        cell.value = Value::Shared(book.texts.add(Text::plain(text.to_string())));
                    }
                }
            }
            self.sheet.put(row, cell);
            Some(())
        };
        read();
        Some(())
    }

    fn formula(&self, tokens: &[u8], extra: &[u8], at: (u32, u32)) -> Option<Formula> {
        let globals = self.globals;
        // A formula that's kept with another cell.
        if let Some(1 | 2) = tokens.first() {
            let place = if globals.version == 2 {
                (u16_at(tokens, 1)? as u32, *tokens.get(3)? as u32)
            } else {
                (u16_at(tokens, 1)? as u32, u16_at(tokens, 3)? as u32)
            };
            let shared = self.shared.get(&place)?.iter().find(|s| s.area.has(at.0, at.1))?;
            let first = (shared.area.top, shared.area.left) == at;
            return match shared.kind {
                id::SHARED_FORMULA => globals.formula(shared.tokens, shared.extra, at, From::Cell).map(Formula::Cell),
                // The others only have their values.
                _ if !first => None,
                id::ARRAY => Some(Formula::Array(globals.formula(shared.tokens, shared.extra, at, From::Cell)?, shared.area)),
                _ => {
                    let d = shared.record;
                    let flags = u16_at(d, 6)?;
                    let input = |at: usize, gone: u16| {
                        let (row, col) = (u16_at(d, at)?, u16_at(d, at + 2)?);
                        (flags & gone == 0 && col < 256).then_some(Area::cell(row as u32, col as u32))
                    };
                    Some(Formula::Table {
                        area: shared.area,
                        two: flags & 8 != 0,
                        row: flags & 4 != 0,
                        inputs: [input(8, 0x10), input(12, 0x20)],
                    })
                }
            };
        }
        globals.formula(tokens, extra, at, From::Cell).map(Formula::Cell)
    }

    fn setting(&mut self, rec: Rec<'a>, recs: &mut Recs<'a>) {
        let version = self.globals.version;
        let looks = &self.globals.looks;
        let s = &mut self.sheet;
        let d = rec.data;
        let mut data = Bytes(d);
        let short = |at: usize| u16_at(d, at).unwrap_or(0);
        let on = short(0) == 1;
        let real = |at: usize| d.get(at..at + 8).map(|b| f64::from_le_bytes(b.try_into().unwrap_or_default())).filter(|v| v.is_finite());
        match rec.id {
            0x44 if version == 2 => self.next_format = short(0),
            id::ROW | 0x08 if d.len() >= 13 => {
                let row = s.row(short(0) as u32);
                let height = short(6);
                row.height = (height & 0x8000 == 0).then_some((height & 0x7FFF) as u32);
                if version >= 3 {
                    let flags = u32_at(d, 12).unwrap_or(0);
                    row.level = (flags & 7) as u8;
                    row.collapsed = flags & 0x10 != 0;
                    row.hidden = flags & 0x20 != 0;
                    row.set = flags & 0x40 != 0;
                    row.style = (flags & 0x80 != 0).then(|| looks.place((flags >> 16 & 0xFFF) as u16));
                } else {
                    row.set = true;
                }
            }
            id::DEFAULT_ROW_HEIGHT => {
                (s.default_height, s.default_set, s.default_hidden) = (Some(short(2) as u32), short(0) & 1 != 0, short(0) & 2 != 0);
            }
            0x25 => s.default_height = Some((short(0) & 0x7FFF) as u32),
            id::DEFAULT_COL_WIDTH => s.base_width = Some(short(0) as u32),
            id::STANDARD_WIDTH => s.default_width = Some(short(0) as f64 / 256.0),
            id::COL_INFO => {
                let flags = short(8);
                let hidden = flags & 1 != 0;
                // Hidden to the old sheet's last column means all that's left.
                let last = if short(2) >= 255 {
                    if hidden {
                        COLS - 1
                    } else {
                        255
                    }
                } else {
                    short(2) as u32
                };
                s.cols.push(Col {
                    first: short(0) as u32,
                    last,
                    width: Some(short(4) as f64 / 256.0),
                    style: looks.place(short(6)),
                    hidden,
                    level: (flags >> 8 & 7) as u8,
                    collapsed: flags & 0x1000 != 0,
                });
            }
            id::COL_WIDTH if version == 2 && d.len() >= 4 => s.cols.push(Col {
                first: d[0] as u32,
                last: d[1] as u32,
                width: Some(short(2) as f64 / 256.0),
                style: 0,
                hidden: false,
                level: 0,
                collapsed: false,
            }),
            id::SHEET_OPTIONS => {
                let flags = short(0);
                (s.summary_above, s.summary_left) = (flags & 0x40 == 0, flags & 0x80 == 0);
                if flags & 0x100 != 0 {
                    s.page.fit.get_or_insert((1, 1));
                } else {
                    s.page.fit = None;
                }
            }
            id::WINDOW_2 | 0x23E if version == 2 => {
                let flag = |at: usize| d.get(at) == Some(&1);
                let v = &mut s.view;
                (v.formulas, v.gridlines, v.headings, v.zeros) = (flag(0), flag(1), flag(2), flag(4));
                (v.top, v.left) = (short(5) as u32, short(7) as u32);
                if flag(3) {
                    v.pane.get_or_insert(Pane { x: 0.0, y: 0.0, top: 0, left: 0, frozen: true, active: 3 }).frozen = true;
                }
            }
            0x23E => {
                let flags = short(0);
                let has = |bit: u16| flags & 1 << bit != 0;
                let v = &mut s.view;
                (v.formulas, v.gridlines, v.headings, v.zeros) = (has(0), has(1), has(2), has(4));
                (v.right_to_left, v.outline, v.page_breaks) = (has(6), has(7), has(11));
                (v.top, v.left) = (short(2) as u32, short(4) as u32);
                if !has(5) && version == 8 {
                    v.grid_color = Some(short(6) as u8);
                }
                if version == 8 && d.len() >= 14 {
                    let zoom = if v.page_breaks { short(10) } else { short(12) };
                    v.zoom = if zoom == 0 && v.page_breaks { 60 } else { zoom };
                }
                if has(3) {
                    v.pane = Some(Pane { x: 0.0, y: 0.0, top: 0, left: 0, frozen: true, active: 3 });
                }
            }
            id::ZOOM if short(2) != 0 => s.view.zoom = (short(0) as u32 * 100 / short(2) as u32).min(400) as u16,
            id::PANE => {
                let frozen = s.view.pane.as_ref().is_some_and(|p| p.frozen);
                s.view.pane = Some(Pane {
                    x: short(0) as f64,
                    y: short(2) as f64,
                    top: short(4) as u32,
                    left: short(6) as u32,
                    frozen,
                    active: d.get(8).copied().unwrap_or(3) & 3,
                });
            }
            id::SELECTION => {
                let areas = d.get(9..).unwrap_or(&[]).as_chunks::<6>().0.iter().filter_map(|r| {
                    let row = |at: usize| u16::from_le_bytes([r[at], r[at + 1]]) as u32;
                    Area::new(row(0), r[4] as u32, row(2), r[5] as u32)
                });
                let cursor = Area::cell(u16_at(d, 1).unwrap_or(0) as u32, u16_at(d, 3).unwrap_or(0).min(255) as u32);
                s.view.selections.push((d.first().copied().unwrap_or(3) & 3, cursor, areas.collect()));
            }
            id::LEFT_MARGIN..=id::BOTTOM_MARGIN => {
                if let Some(v) = real(0) {
                    s.page.margins[(rec.id - id::LEFT_MARGIN) as usize] = v;
                }
            }
            id::PAGE_SETUP if d.len() >= 12 => {
                let flags = short(10);
                let p = &mut s.page;
                p.across_first = flags & 1 != 0;
                if flags & 4 == 0 {
                    (p.paper, p.scale) = (Some(short(0)), short(2));
                    if flags & 0x40 == 0 {
                        p.landscape = Some(flags & 2 == 0);
                    }
                }
                (p.gray, p.draft) = (flags & 8 != 0, flags & 16 != 0);
                p.notes = if flags & 0x20 == 0 { 0 } else { 1 + (flags >> 9 & 1) as u8 };
                p.first = (flags & 0x80 != 0).then_some(short(4));
                if let Some(fit) = &mut p.fit {
                    *fit = (short(6), short(8));
                }
                for (at, n) in [(16, 4), (24, 5)] {
                    if let Some(v) = real(at) {
                        p.margins[n] = v;
                    }
                }
            }
            id::CENTER_ACROSS => s.page.center.0 = on,
            id::CENTER_DOWN => s.page.center.1 = on,
            id::PRINT_HEADINGS => s.page.headings = on,
            id::PRINT_GRIDLINES => s.page.gridlines = on,
            id::HEADER | id::FOOTER => {
                let text = if version == 8 { recs.pieces(rec).rich().map(|t| t.0) } else { self.globals.letters.counted(&mut data, true) };
                s.page.odd[(rec.id - id::HEADER) as usize] = no_pictures(&text.unwrap_or_default());
            }
            // The first page's and even pages', if they have their own.
            id::HEADER_FOOTER if d.len() >= 38 => {
                let flags = short(28);
                data.0 = &d[30..];
                let lens: Vec<usize> = (0..4).map_while(|_| data.u16()).map(|n| n as usize).collect();
                let mut texts = lens.iter().map(|n| {
                    let text = if *n == 0 { None } else { data.u16().and_then(|_| self.globals.letters.text(&mut data, *n)) };
                    no_pictures(&text.unwrap_or_default())
                });
                let mut two = || [texts.next().unwrap_or_default(), texts.next().unwrap_or_default()];
                let (even, start) = (two(), two());
                s.page.even = (flags & 1 != 0).then_some(even);
                s.page.start = (flags & 2 != 0).then_some(start);
            }
            id::ROW_BREAKS | id::COL_BREAKS => {
                let list = if rec.id == id::ROW_BREAKS { &mut s.row_breaks } else { &mut s.col_breaks };
                let most = if rec.id == id::ROW_BREAKS { COLS - 1 } else { ROWS - 1 };
                let each = if version == 8 { 6 } else { 2 };
                list.extend(d.get(2..).unwrap_or(&[]).chunks_exact(each).map(|b| (u16_at(b, 0).unwrap_or(0) as u32, 0, most)));
            }
            id::MERGED => {
                for m in d.get(2..).unwrap_or(&[]).as_chunks::<8>().0 {
                    if let Some(area) = area(m) {
                        s.merge(area);
                    }
                }
            }
            id::PROTECT if on => _ = s.protection.get_or_insert_default(),
            id::PASSWORD | id::PROTECT_OBJECTS | id::PROTECT_SCENARIOS => {
                if let Some(p) = &mut s.protection {
                    match rec.id {
                        id::PASSWORD => p.password = short(0),
                        id::PROTECT_OBJECTS => p.objects = on,
                        _ => p.scenarios = on,
                    }
                }
            }
            id::FEATURE if short(12) == 2 && u32_at(d, 15) == Some(u32::MAX) => {
                let (Some(p), Some(allowed)) = (&mut s.protection, u32_at(d, 19)) else { return };
                p.attrs = allowed_attrs(allowed);
            }
            id::SHEET_EXT => {
                let color = u32_at(d, 16).map(|c| c & 0x7F).filter(|c| (8..64).contains(c)).and_then(|c| looks.color(c as u16));
                // The exact color, in files from newer versions.
                let exact = (u32_at(d, 12) == Some(40))
                    .then(|| {
                        Some(super::look::new_color(
                            short(24),
                            (f64::from_bits(u64::from_le_bytes(d.get(32..40)?.try_into().ok()?)) * 32767.0) as i16,
                            u32_at(d, 28)?,
                        )?)
                    })
                    .flatten();
                s.tab = exact.filter(|c| !matches!(c, Color::Indexed(_))).or(color);
            }
            id::HYPERLINK => {
                if let Some(link) = link(d) {
                    s.links.push(link);
                }
            }
            id::HYPERLINK_TIP => {
                let tip = utf16(d.get(10..).unwrap_or(&[]));
                if let (Some(area), Some(link)) = (d.get(2..10).and_then(area), s.links.last_mut()) {
                    if link.area == area {
                        link.tip = Some(tip.trim_end_matches('\0').to_string());
                    }
                }
            }
            _ => {}
        }
    }
}

/// An area in eight bytes: its rows, then its columns.
pub fn area(d: &[u8]) -> Option<Area> {
    let at = |n: usize| u16_at(d, n * 2).map(|v| v as u32);
    Area::new(at(0)?, at(2)?, at(1)?, at(3)?).filter(|a| a.left < 256)
}

/// What a protected sheet lets people do, as the new file says it. These bits are what's allowed.
pub fn allowed_attrs(allowed: u32) -> String {
    const NAMES: [&str; 13] = [
        "formatCells",
        "formatColumns",
        "formatRows",
        "insertColumns",
        "insertRows",
        "insertHyperlinks",
        "deleteColumns",
        "deleteRows",
        "selectLockedCells",
        "sort",
        "autoFilter",
        "pivotTables",
        "selectUnlockedCells",
    ];
    let mut out = String::new();
    for (n, name) in NAMES.iter().enumerate() {
        let locked = allowed & 4 << n == 0;
        // Selecting is allowed unless it says not, and the rest the other way round.
        if locked == matches!(n, 8 | 12) {
            out.push_str(&format!(" {name}=\"{}\"", locked as u8));
        }
    }
    out
}

/// A header without the mark for a picture, which has nothing to show.
fn no_pictures(text: &str) -> String {
    text.replace("&G", "")
}

fn result(d: &[u8]) -> Outcome {
    Outcome::Is(match d {
        [0, .., 0xFF, 0xFF] => return Outcome::Text,
        [1, _, v, .., 0xFF, 0xFF] => Value::Bool(*v != 0),
        [2, _, v, .., 0xFF, 0xFF] => Value::Error(error(*v)),
        [_, .., 0xFF, 0xFF] => Value::Text("".into()),
        _ => Value::Number(f64::from_le_bytes(d.try_into().unwrap_or_default())),
    })
}

/// A hyperlink ([MS-OSHARED] 2.3.7.1).
fn link(d: &[u8]) -> Option<Link> {
    let area = area(d)?;
    let mut data = Bytes(d.get(28..)?);
    let flags = data.u32()?;
    let has = |bit: u32| flags & bit != 0;
    let text = |data: &mut Bytes| {
        let n = data.u32()? as usize;
        Some(utf16(data.take(n.checked_mul(2)?)?).split('\0').next().unwrap_or("").to_string())
    };
    if has(0x10) {
        text(&mut data)?;
    }
    if has(0x80) {
        text(&mut data)?;
    }
    let mut address = None;
    if has(1) && has(0x100) {
        address = text(&mut data);
    } else if has(1) {
        match u32_at(data.take(16)?, 0)? {
            0x79EA_C9E0 => {
                let n = data.u32()? as usize;
                address = Some(utf16(data.take(n)?).split('\0').next().unwrap_or("").to_string());
            }
            0x0000_0303 => {
                let up = data.u16()?;
                let n = data.u32()? as usize;
                let short = data.take(n)?;
                data.take(24)?;
                let size = data.u32()? as usize;
                let mut path: String = short.iter().take_while(|b| **b != 0).map(|b| *b as char).collect();
                if size > 0 {
                    let mut more = Bytes(data.take(size)?);
                    let n = more.u32()? as usize;
                    more.u16()?;
                    path = utf16(more.take(n)?);
                }
                let path = path.trim_end_matches('\0');
                address = Some(if path.contains(':') || path.starts_with("\\\\") {
                    format!("file:///{path}")
                } else {
                    "../".repeat(up.min(64) as usize) + &path.replace('\\', "/")
                });
            }
            _ => return None,
        }
    }
    let place = if has(8) { text(&mut data) } else { None };
    Some(Link { area, address, place, tip: None })
}
