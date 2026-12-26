//! A sheet's rules: conditional formats, what may be typed in cells, and its filter.

use std::collections::HashMap;
use std::fmt::Write;

use office_legacy::records::{u16_at, u32_at, Bytes};

use super::super::book::*;
use super::super::formula::From;
use super::super::rule::{self, Stop, Wanted, COMPARISONS};
use super::super::write::{self, number};
use super::biff::{id, Rec};
use super::look::new_color;
use super::sheet::{area, rk};
use super::Globals;

/// Conditional formats of one place: the cell formulas count from, and its rules.
struct Place {
    at: (u32, u32),
    format: Conditional,
}

pub struct Rules {
    filter: Option<Filter>,
    /// The sheet says it has a filter: the area alone can be left from one that was removed.
    filtered: bool,
    places: Vec<Place>,
    /// Which place the rules that come next are for.
    open: usize,
    /// Places by their number, and how many rules there are.
    numbers: HashMap<u16, usize>,
    count: i32,
}

/// A list of areas, its count first.
fn areas(d: &[u8]) -> Vec<Area> {
    let count = u16_at(d, 0).unwrap_or(0) as usize;
    d.get(2..).unwrap_or(&[]).as_chunks::<8>().0.iter().take(count).filter_map(|a| area(a)).collect()
}

/// The upper left cell of all of them, which their formulas count from.
fn corner(list: &[Area]) -> (u32, u32) {
    (list.iter().map(|a| a.top).min().unwrap_or(0), list.iter().map(|a| a.left).min().unwrap_or(0))
}

impl Rules {
    pub fn new(filter: Option<Area>) -> Rules {
        let filter = filter.map(|area| Filter { area: Some(area), columns: Vec::new() });
        Rules { filter, filtered: false, places: Vec::new(), open: 0, numbers: HashMap::new(), count: 0 }
    }

    pub fn record(&mut self, globals: &Globals, rec: Rec, sheet: &mut Sheet, book: &mut Book) {
        let d = rec.data;
        match rec.id {
            id::CONDITIONAL => self.place(d),
            id::CONDITIONAL_12 => self.place(d.get(12..).unwrap_or(&[])),
            id::CONDITION => _ = self.old_rule(globals, d, book),
            id::CONDITION_12 => _ = self.new_rule(globals, d, book),
            id::CONDITION_EXT => _ = self.extend(d),
            id::VALIDATION => sheet.validations.extend(validation(globals, d)),
            id::FILTER_INFO => self.filtered = true,
            id::FILTER => {
                if let (Some(filter), Some(column)) = (&mut self.filter, column(globals, d)) {
                    filter.columns.push(column);
                }
            }
            _ => {}
        }
    }

    pub fn finish(self, sheet: &mut Sheet) {
        if self.filtered {
            sheet.filter = self.filter;
        }
        sheet.conditionals = self.places.into_iter().map(|p| p.format).collect();
    }

    fn place(&mut self, d: &[u8]) {
        let areas = areas(d.get(12..).unwrap_or(&[]));
        self.open = self.places.len();
        self.numbers.insert(u16_at(d, 2).unwrap_or(0) >> 1, self.open);
        self.places.push(Place { at: corner(&areas), format: Conditional { areas, rules: Vec::new() } });
    }

    fn add(&mut self, attrs: String, change: Option<String>, inner: String, stop: bool, priority: Option<u16>, book: &mut Book) {
        // Rules that don't say come in their order.
        self.count += 1;
        let next = self.count;
        let change = change.filter(|c| !c.is_empty()).map(|c| book.styles.changes.add(c));
        if let Some(place) = self.places.get_mut(self.open) {
            place.format.rules.push(Rule { attrs, change, stop, priority: priority.map_or(next, |p| p as i32), inner });
        }
    }

    /// The comparison or formula at the start of a rule.
    fn condition(&self, globals: &Globals, kind: u8, sign: u8, first: &[u8], second: &[u8]) -> Option<(String, String)> {
        let at = self.places.get(self.open)?.at;
        let read = |tokens: &[u8]| globals.formula(tokens, &[], at, From::Rule);
        let mut inner = format!("<formula>{}</formula>", write::formula(&read(first)?));
        if kind == 2 {
            return Some(("type=\"expression\"".into(), inner));
        }
        let name = COMPARISONS.get((sign as usize).checked_sub(1)?)?;
        if sign <= 2 {
            let _ = write!(inner, "<formula>{}</formula>", write::formula(&read(second)?));
        }
        Some((format!("type=\"cellIs\" operator=\"{name}\""), inner))
    }

    fn old_rule(&mut self, globals: &Globals, d: &[u8], book: &mut Book) -> Option<()> {
        let (kind, sign) = (*d.first()?, *d.get(1)?);
        let lens = (u16_at(d, 2)? as usize, u16_at(d, 4)? as usize);
        let (change, len) = globals.looks.change(d.get(6..)?, book)?;
        let mut data = Bytes(&d[6 + len..]);
        let read = data.take(lens.0).zip(data.take(lens.1)).and_then(|(a, b)| self.condition(globals, kind, sign, a, b));
        // One that can't be read keeps its place, for what's said about it later.
        let (attrs, inner) = read.unwrap_or_default();
        self.add(attrs, Some(change), inner, true, None, book);
        Some(())
    }

    /// A rule only Excel 2007 and later has.
    fn new_rule(&mut self, globals: &Globals, d: &[u8], book: &mut Book) -> Option<()> {
        let mut data = Bytes(d.get(12..)?);
        let head = data.take(2)?;
        let lens = (data.u16()? as usize, data.u16()? as usize);
        let size = data.u32()? as usize;
        let change = if size == 0 {
            data.u16()?;
            None
        } else {
            globals.looks.change(data.take(size)?, book).map(|c| c.0)
        };
        let (first, second) = (data.take(lens.0)?, data.take(lens.1)?);
        let active = data.u16()? as usize;
        data.take(active)?;
        let stop = data.take(1)?[0] & 2 != 0;
        let (priority, menu) = (data.u16()?, data.u16()?);
        let size = data.take(1)?[0] as usize;
        let own = data.take(size)?;
        let (attrs, inner) = match head[0] {
            1 | 2 => match own_template(menu, own) {
                Some(attrs) => (attrs, String::new()),
                None => self.condition(globals, head[0], head[1], first, second)?,
            },
            5 => (rule::template(5, *data.0.get(3)? as u16, u16_at(data.0, 4)?)?, String::new()),
            kind => self.scale(globals, kind, &mut data)?,
        };
        self.add(attrs, change, inner, stop, Some(priority), book);
        Some(())
    }

    /// Colors, bars or icons by a cell's value.
    fn scale(&self, globals: &Globals, kind: u8, data: &mut Bytes) -> Option<(String, String)> {
        let at = self.places.get(self.open)?.at;
        let stop = |data: &mut Bytes| {
            let kind = data.take(1)?[0];
            let len = data.u16()? as usize;
            let tokens = data.take(len)?;
            let formula = if len > 0 { Some(globals.formula(tokens, &[], at, From::Rule)?) } else { None };
            let value = if len > 0 || matches!(kind, 2 | 3) { 0.0 } else { f64::from_le_bytes(data.take(8)?.try_into().ok()?) };
            Some(Stop { kind, value, formula, included: true })
        };
        let color = |data: &mut Bytes| {
            let (kind, value) = (data.u32()?, data.u32()?);
            let tint = f64::from_le_bytes(data.take(8)?.try_into().ok()?);
            new_color(kind as u16, (tint * 32767.0) as i16, value)
        };
        data.take(3)?;
        match kind {
            3 => {
                let count = data.take(3)?[0].min(3);
                let mut stops = Vec::new();
                for _ in 0..count {
                    stops.push(stop(data)?);
                    data.take(8)?;
                }
                let mut colors = Vec::new();
                for _ in 0..count {
                    data.take(8)?;
                    colors.push(color(data)?);
                }
                rule::scale(&stops, &colors)
            }
            4 => {
                let head = data.take(3)?;
                let color = color(data)?;
                rule::bar(&[stop(data)?, stop(data)?], (head[1], head[2]), color, head[0] & 2 != 0)
            }
            6 => {
                let head = data.take(3)?;
                let mut stops = Vec::new();
                for _ in 0..head[0].min(5) {
                    let mut s = stop(data)?;
                    s.included = data.take(5)?[0] != 0;
                    stops.push(s);
                }
                rule::icons(head[1] as usize, &stops, head[2] & 1 != 0, head[2] & 4 != 0)
            }
            _ => None,
        }
    }

    /// What newer versions of Excel add about a rule ([MS-XLS] 2.4.44).
    fn extend(&mut self, d: &[u8]) -> Option<()> {
        let number = u16_at(d, 16)?;
        self.open = *self.numbers.get(&number)?;
        if u32_at(d, 12)? != 0 {
            // It's all in the record that follows.
            return None;
        }
        let mut data = Bytes(d.get(18..)?);
        let n = data.u16()? as usize;
        let menu = data.take(2)?[1] as u16;
        let priority = data.u16()?;
        let flags = data.take(2)?;
        let rule = self.places[self.open].format.rules.get_mut(n)?;
        (rule.priority, rule.stop) = (priority as i32, flags[0] & 2 != 0);
        if flags[0] & 1 == 0 {
            rule.attrs.clear();
        }
        if flags[1] != 0 {
            let size = data.u32()? as usize;
            data.take(if size == 0 { 2 } else { size })?;
        }
        let size = data.take(1)?[0] as usize;
        if let Some(attrs) = own_template(menu, data.take(size)?).filter(|_| !rule.attrs.is_empty()) {
            (rule.attrs, rule.inner) = (attrs, String::new());
        }
        Some(())
    }
}

/// A rule from one of Excel's menus, where a new file has a kind for it.
fn own_template(menu: u16, own: &[u8]) -> Option<String> {
    match menu {
        5 => rule::template(5, *own.first()? as u16, u16_at(own, 1)?),
        _ => rule::template(menu, 0, u16_at(own, 0)?),
    }
}

fn validation(globals: &Globals, d: &[u8]) -> Option<Validation> {
    let mut data = Bytes(d);
    let flags = data.u32()?;
    let mut text = || globals.letters.counted(&mut data, false).map(|t| t.trim_matches('\0').to_string());
    let [prompt_title, error_title, prompt, error] = [text()?, text()?, text()?, text()?];
    let mut tokens = || {
        let len = data.u16()? as usize;
        data.u16()?;
        data.take(len)
    };
    let (first, second) = (tokens()?, tokens()?);
    let areas = areas(data.0);
    let at = corner(&areas);
    let read = |tokens: &[u8]| {
        let formula = globals.formula(tokens, &[], at, From::Rule).unwrap_or_default();
        // The items of a list that's typed in.
        if flags & 0x80 != 0 {
            formula.replace('\0', ",")
        } else {
            formula
        }
    };
    Some(Validation {
        kind: (flags & 15) as u8,
        severity: (flags >> 4 & 7) as u8,
        blank: flags & 0x100 != 0,
        no_arrow: flags & 0x200 != 0,
        prompts: flags & 1 << 18 != 0,
        alerts: flags & 1 << 19 != 0,
        operator: (flags >> 20 & 15).min(7) as u8,
        prompt: [prompt_title, prompt],
        error: [error_title, error],
        formulas: [read(first), read(second)],
        areas,
    })
}

/// A column's filter: which one it is, and what it shows.
fn column(globals: &Globals, d: &[u8]) -> Option<(u32, String)> {
    let mut data = Bytes(d);
    let (n, flags) = (data.u16()? as u32, data.u16()?);
    let tests = [data.take(10)?, data.take(10)?];
    if flags & 0x10 != 0 {
        return Some((n, rule::top_filter(flags & 0x20 != 0, flags & 0x40 != 0, (flags >> 7) as f64)));
    }
    let mut list = Vec::new();
    for t in tests {
        let value = |v: f64| {
            let mut out = String::new();
            number(&mut out, v);
            Wanted::Text(out)
        };
        let wanted = match t[0] {
            2 => value(rk(u32_at(t, 2)?)),
            4 => value(f64::from_le_bytes(t[2..].try_into().ok()?)),
            6 => Wanted::Text(globals.letters.text(&mut data, t[6] as usize)?),
            8 if t[3] == 0 => Wanted::Text(if t[2] != 0 { "TRUE" } else { "FALSE" }.into()),
            8 => Wanted::Text(error(t[2]).into()),
            0xC => Wanted::Blank,
            0xE => Wanted::NotBlank,
            _ => continue,
        };
        list.push((t[1], wanted));
    }
    (!list.is_empty()).then(|| (n, rule::custom_filter(&list, flags & 3 == 0)))
}
