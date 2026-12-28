//! What a pivot table's values come to: the records that count, summed up for each of its rows and
//! columns, and calculated fields.

use std::collections::HashMap;
use std::rc::Rc;

use office_core::model::Value as CellValue;

use super::cache::{Cache, Column, Item};
use super::def::{Def, Fun};
use crate::eval::{self, V};
use crate::formula::{self, Expr};

/// Values taken one at a time, enough for every way to summarize them.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tally {
    /// Records, whatever they hold.
    pub records: u32,
    filled: u32,
    numbers: u32,
    sum: f64,
    min: f64,
    max: f64,
    product: f64,
    mean: f64,
    spread: f64,
    error: Option<&'static str>,
}

/// What a cell of the table comes to: nothing, a number, or an error.
pub type Out = Option<Result<f64, &'static str>>;

impl Tally {
    pub fn add(&mut self, v: &Item) {
        self.records += 1;
        match v {
            Item::Blank => return,
            Item::Error(e) => {
                self.error.get_or_insert(match V::from_value(&CellValue::Error(e.clone())) {
                    V::Err(e) => e,
                    _ => "#VALUE!",
                });
            }
            _ => {}
        }
        self.filled += 1;
        let Some(n) = v.number() else { return };
        self.numbers += 1;
        self.sum += n;
        (self.min, self.max) = if self.numbers == 1 { (n, n) } else { (self.min.min(n), self.max.max(n)) };
        self.product = if self.numbers == 1 { n } else { self.product * n };
        let from_mean = n - self.mean;
        self.mean += from_mean / f64::from(self.numbers);
        self.spread += from_mean * (n - self.mean);
    }

    pub fn out(&self, fun: Fun) -> Out {
        if self.records == 0 {
            return None;
        }
        match fun {
            Fun::Count => return (self.filled > 0).then(|| Ok(f64::from(self.filled))),
            Fun::CountNums => return (self.filled > 0).then(|| Ok(f64::from(self.numbers))),
            _ => {}
        }
        if let Some(e) = self.error {
            return Some(Err(e));
        }
        if self.filled == 0 {
            return None;
        }
        let n = f64::from(self.numbers);
        let over = |by: f64| if by > 0.0 { Ok(self.spread / by) } else { Err("#DIV/0!") };
        Some(match fun {
            Fun::Average if self.numbers == 0 => Err("#DIV/0!"),
            Fun::Average => Ok(self.sum / n),
            Fun::Max => Ok(self.max),
            Fun::Min => Ok(self.min),
            Fun::Product => Ok(self.product),
            Fun::StdDev => over(n - 1.0).map(f64::sqrt),
            Fun::StdDevP => over(n).map(f64::sqrt),
            Fun::Var => over(n - 1.0),
            Fun::VarP => over(n),
            _ => Ok(self.sum),
        })
    }
}

/// A calculated field: its formula, with a name for the sum of each field it reads.
struct Calculated {
    expr: Expr,
    /// The columns it reads, by their place among [`Measures::columns`].
    reads: Vec<(String, usize)>,
}

/// What the table's values read from each record.
pub struct Measures {
    /// The cache's fields whose values are taken.
    pub columns: Vec<usize>,
    /// For each value: its column, or its calculation.
    values: Vec<Result<usize, Rc<Calculated>>>,
    /// For a column of groups, which each record is in.
    grouped: Vec<Option<Vec<u32>>>,
}

/// The longest chain of calculated fields that use others.
const MAX_DEPTH: usize = 16;

impl Measures {
    pub fn new(cache: &Cache, def: &Def) -> Measures {
        let mut out = Measures { columns: Vec::new(), values: Vec::new(), grouped: Vec::new() };
        for v in &def.values {
            let one = match cache.fields.get(v.field).and_then(|f| f.formula.as_deref()) {
                Some(formula) => {
                    let mut reads = Vec::new();
                    let text = out.expand(cache, formula, &mut reads, 0);
                    let expr = formula::parse(&text).unwrap_or_else(|_| Expr::Error("#NAME?".into()));
                    Err(Rc::new(Calculated { expr, reads }))
                }
                None => Ok(out.column(v.field)),
            };
            out.values.push(one);
        }
        let groups = |f: &usize| matches!(cache.fields[*f].column, Column::None);
        out.grouped = out.columns.iter().map(|f| groups(f).then(|| cache.places(*f))).collect();
        out
    }

    fn column(&mut self, field: usize) -> usize {
        self.columns.iter().position(|c| *c == field).unwrap_or_else(|| {
            self.columns.push(field);
            self.columns.len() - 1
        })
    }

    /// A calculated field's formula with each field it names as a name no formula has otherwise, and
    /// other calculated fields written out.
    fn expand(&mut self, cache: &Cache, src: &str, reads: &mut Vec<(String, usize)>, depth: usize) -> String {
        rewrite_fields(src, |name| {
            let i = cache.fields.iter().position(|f| f.name.trim().to_lowercase() == name.trim().to_lowercase())?;
            if let Some(inner) = cache.fields[i].formula.as_deref() {
                if depth >= MAX_DEPTH {
                    return Some("#REF!".into());
                }
                return Some(format!("({})", self.expand(cache, inner, reads, depth + 1)));
            }
            let column = self.column(i);
            let name = format!("_field{column}_");
            if !reads.iter().any(|(_, c)| *c == column) {
                reads.push((name.clone(), column));
            }
            Some(name)
        })
    }

    /// What the value at `value` comes to over `tallies`, one for each column.
    pub fn out(&self, value: usize, fun: Fun, tallies: Option<&[Tally]>) -> Out {
        match self.values.get(value)? {
            Ok(column) => tallies.and_then(|t| t.get(*column)).and_then(|t| t.out(fun)),
            // Always worked out from sums, also of nothing.
            Err(calculated) => {
                let mut book = eval::Values::default();
                for (name, column) in &calculated.reads {
                    let sum = tallies.and_then(|t| t.get(*column)).and_then(|t| t.out(Fun::Sum)).unwrap_or(Ok(0.0));
                    let expr = match sum {
                        Ok(n) => Expr::Number(n),
                        Err(e) => Expr::Error(e.into()),
                    };
                    book.names.insert(name.clone(), expr);
                }
                Some(match eval::eval(&calculated.expr, &mut book) {
                    V::Num(n) => Ok(n),
                    V::Bool(b) => Ok(f64::from(u8::from(b))),
                    V::Err(e) => Err(e),
                    V::Empty => Ok(0.0),
                    _ => Err("#VALUE!"),
                })
            }
        }
    }

    /// Takes a record's values into `tallies`.
    pub fn add(&self, cache: &Cache, record: usize, tallies: &mut [Tally]) {
        for ((t, field), groups) in tallies.iter_mut().zip(&self.columns).zip(&self.grouped) {
            match groups {
                Some(places) => t.add(places.get(record).and_then(|p| cache.listed(*field).get(*p as usize)).unwrap_or(&Item::Blank)),
                None => t.add(cache.value(*field, record)),
            }
        }
    }
}

/// What a calculated item works out: its formula, with a name for each of the field's items it reads.
pub struct ItemFormula {
    expr: Expr,
    /// Those names, with the places of the items in the cache's list.
    pub reads: Vec<(String, u32)>,
}

impl ItemFormula {
    pub fn new(src: &str, items: &[Item]) -> ItemFormula {
        let mut reads: Vec<(String, u32)> = Vec::new();
        let find = |name: &str| items.iter().position(|i| i.value().display().trim().to_lowercase() == name.trim().to_lowercase());
        // An item can come after its field's name: `Region[North]`.
        let text = rewrite_fields(&without_field(src), |name| {
            let at = find(name)? as u32;
            let own = format!("_item{at}_");
            if !reads.iter().any(|(_, i)| *i == at) {
                reads.push((own.clone(), at));
            }
            Some(own)
        });
        ItemFormula { expr: formula::parse(&text).unwrap_or_else(|_| Expr::Error("#NAME?".into())), reads }
    }

    /// Why it can't be worked out, for the item in place `own`.
    pub fn problem(&self, own: Option<u32>) -> Option<String> {
        fn unknown(e: &Expr, reads: &[(String, u32)]) -> Option<String> {
            let any = |list: &[Expr]| list.iter().find_map(|e| unknown(e, reads));
            match e {
                Expr::Name(None, n) if reads.iter().any(|r| r.0 == *n) => None,
                Expr::Name(_, n) => Some(format!("There’s no item called {n}")),
                Expr::Ref(_) | Expr::Table(_) => Some("A calculated item can only use the field’s items, not cells".into()),
                Expr::Error(_) => Some("Writan can’t read that formula".into()),
                Expr::Neg(a) | Expr::Percent(a) => unknown(a, reads),
                Expr::Binary(_, a, b) => unknown(a, reads).or_else(|| unknown(b, reads)),
                Expr::Call(_, args) => any(args),
                _ => None,
            }
        }
        if self.reads.iter().any(|r| Some(r.1) == own) {
            return Some("An item can’t use itself".into());
        }
        unknown(&self.expr, &self.reads)
    }

    /// Works it out from what each item comes to.
    pub fn out(&self, of: impl Fn(u32) -> f64) -> Result<f64, &'static str> {
        let mut book = eval::Values::default();
        for (name, item) in &self.reads {
            book.names.insert(name.clone(), Expr::Number(of(*item)));
        }
        match eval::eval(&self.expr, &mut book) {
            V::Num(n) => Ok(n),
            V::Bool(b) => Ok(f64::from(u8::from(b))),
            V::Err(e) => Err(e),
            V::Empty => Ok(0.0),
            _ => Err("#VALUE!"),
        }
    }
}

/// A calculated item's formula with only the item where it says `Field[Item]`.
fn without_field(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut rest = src;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find(']').map(|i| open + i) else { break };
        let before = &rest[..open];
        // The field's name right before it, in apostrophes or not.
        let start = match before.strip_suffix('\'') {
            Some(b) => b.rfind('\'').unwrap_or(0),
            None => before
                .rfind(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.')))
                .map_or(0, |i| i + before[i..].chars().next().map_or(1, char::len_utf8)),
        };
        out.push_str(&before[..start]);
        out.push_str(&format!("'{}'", rest[open + 1..close].trim_matches('\'').replace('\'', "''")));
        rest = &rest[close + 1..];
    }
    out + rest
}

/// Gives each field a formula names to `f`, which says what goes there instead: a name on its own, or
/// one in apostrophes. Text and functions' names stay.
pub fn rewrite_fields(src: &str, mut f: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(src.len());
    let mut rest = src;
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '\\' | '?');
    while let Some(c) = rest.chars().next() {
        let len = if c == '"' {
            rest[1..].find('"').map_or(rest.len(), |i| i + 2)
        } else if c == '\'' {
            // Two apostrophes are one in the name.
            let mut end = 1;
            loop {
                match rest[end..].find('\'') {
                    Some(i) if rest[end + i + 1..].starts_with('\'') => end += i + 2,
                    Some(i) => break end + i + 1,
                    None => break rest.len(),
                }
            }
        } else if c.is_alphabetic() || c == '_' {
            rest.find(|c| !word(c)).unwrap_or(rest.len())
        } else if c.is_ascii_digit() {
            rest.find(|c: char| !word(c)).unwrap_or(rest.len())
        } else {
            c.len_utf8()
        };
        let part = &rest[..len];
        let after = rest[len..].trim_start();
        let name = match c {
            '\'' => Some(part.trim_matches('\'').replace("''", "'")),
            _ if (c.is_alphabetic() || c == '_') && !after.starts_with('(') => Some(part.to_string()),
            _ => None,
        };
        match name.and_then(|n| f(&n)) {
            Some(with) => out.push_str(&with),
            None => out.push_str(part),
        }
        rest = &rest[len..];
    }
    out
}

/// One tally for each column the values read, by row and column of the table.
pub type Grid = HashMap<(u32, u32), Box<[Tally]>, office_engine::FxBuildHasher>;
