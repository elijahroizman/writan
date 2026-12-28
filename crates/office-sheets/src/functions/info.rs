//! What cells, sheets and values are, rather than what's in them.

use super::args::Args;
use crate::eval::{self, Book, CellLook, R, V};
use crate::formula::Reference;
use office_core::model::{quote_sheet, CellRef};

pub(super) fn call(name: &str, a: &mut Args<'_, '_, '_>) -> Option<R> {
    let truth = |b: bool| Ok(V::Bool(b));
    Some(match name {
        "N" => each(a, |v| match v {
            V::Num(_) | V::Err(_) => v,
            V::Bool(b) => V::Num(f64::from(u8::from(b))),
            _ => V::Num(0.0),
        }),
        "T" => each(a, |v| match v {
            V::Text(_) | V::Err(_) => v,
            _ => V::Text("".into()),
        }),
        "ISEVEN" | "ISODD" => (|| {
            let v = a.value(0)?;
            if matches!(v, V::Bool(_)) {
                return Err("#VALUE!");
            }
            truth((eval::num(&v)?.trunc().rem_euclid(2.0) == 0.0) == (name == "ISEVEN"))
        })(),
        "ISREF" => {
            let is = a.is_reference(0) || !matches!(a.list[0], crate::formula::Expr::Name(..)) && a.references(0).is_ok();
            truth(is && a.references(0).is_ok())
        }
        "ISFORMULA" => (|| {
            let r = one(a, 0)?;
            let (sheet, r0, r1, c0, c1) = bounds(&r, a)?;
            let mut has = |row, col| V::Bool(a.cx.formula(sheet.as_deref(), row, col).is_some());
            Ok(eval::shaped((r0..=r1).map(|r| (c0..=c1).map(|c| has(r, c)).collect()).collect()))
        })(),
        "FORMULATEXT" => (|| {
            let r = one(a, 0)?;
            let (sheet, r0, r1, c0, c1) = bounds(&r, a)?;
            let mut text = |row, col| match a.cx.formula(sheet.as_deref(), row, col) {
                Some(_) if a.cx.hides_formula(sheet.as_deref(), row, col) => V::Err("#N/A"),
                Some(text) => V::Text(format!("={}", crate::formula::display_text(&text)).into()),
                None => V::Err("#N/A"),
            };
            Ok(eval::shaped((r0..=r1).map(|r| (c0..=c1).map(|c| text(r, c)).collect()).collect()))
        })(),
        "ERROR.TYPE" => {
            let e = match a.value(0) {
                Ok(V::Err(e)) | Err(e) => e,
                _ => return Some(Err("#N/A")),
            };
            // As Excel numbers them, which isn't the order they came in.
            const TYPES: [(&str, f64); 14] = [
                ("#NULL!", 1.0),
                ("#DIV/0!", 2.0),
                ("#VALUE!", 3.0),
                ("#REF!", 4.0),
                ("#NAME?", 5.0),
                ("#NUM!", 6.0),
                ("#N/A", 7.0),
                ("#GETTING_DATA", 8.0),
                ("#SPILL!", 9.0),
                ("#CONNECT!", 10.0),
                ("#BLOCKED!", 11.0),
                ("#UNKNOWN!", 12.0),
                ("#FIELD!", 13.0),
                ("#CALC!", 14.0),
            ];
            TYPES.iter().find(|t| t.0 == e).map(|t| V::Num(t.1)).ok_or("#N/A")
        }
        "TYPE" => {
            let arg = &a.list[0];
            let v = eval::in_arrays(a.cx, |cx| eval::eval_inner(arg, cx)).unwrap_or_else(V::Err);
            Ok(V::Num(match v {
                V::Num(_) | V::Empty => 1.0,
                V::Text(_) => 2.0,
                V::Bool(_) => 4.0,
                V::Err(_) => 16.0,
                V::Range(_) => 64.0,
                V::Lambda(_) => 128.0,
            }))
        }
        "SHEET" => (|| {
            let sheet = if !a.has(0) {
                None
            } else if a.is_reference(0) {
                one(a, 0)?.sheet
            } else {
                Some(a.text(0)?)
            };
            Ok(V::Num(a.cx.sheet_place(sheet.as_deref()).ok_or("#N/A")?.0 as f64 + 1.0))
        })(),
        "SHEETS" => (|| {
            if a.has(0) {
                // A reference to several sheets at once is one Writan can't read yet.
                one(a, 0)?;
                return Ok(V::Num(1.0));
            }
            Ok(V::Num(a.cx.sheet_place(None).ok_or("#N/A")?.1 as f64))
        })(),
        "AREAS" => a.references(0).map(|r| V::Num(r.len() as f64)),
        "ADDRESS" => address(a),
        "HYPERLINK" => (|| {
            let link = a.value(0)?;
            if a.has(1) {
                a.value(1)
            } else {
                Ok(link)
            }
        })(),
        "INFO" => (|| {
            let what = a.text(0)?.to_lowercase();
            Ok(match what.as_str() {
                "numfile" => V::Num(a.cx.sheet_place(None).ok_or("#N/A")?.1 as f64),
                "origin" => V::Text("$A:$A$1".into()),
                "recalc" => V::Text("Automatic".into()),
                "release" => V::Text("16.0".into()),
                // What Excel says of the computer it's on.
                "directory" | "osversion" | "system" => {
                    a.cx.unsupported();
                    return Err("#N/A");
                }
                _ => return Err("#VALUE!"),
            })
        })(),
        "CELL" => cell(a),
        "GETPIVOTDATA" => pivot(a),
        _ => return None,
    })
}

/// `f` of an argument: of its first cell if it's a range, and of every value if it's an array.
fn each(a: &mut Args<'_, '_, '_>, f: impl Fn(V) -> V) -> R {
    let arg = &a.list[0];
    if a.is_reference(0) {
        let r = a.references(0)?.into_iter().next().ok_or("#VALUE!")?;
        eval::external(&r, a.cx)?;
        let (sheet, row, _, col, _) = eval::full_bounds(&r);
        return Ok(f(a.cx.cell(sheet, row, col)));
    }
    Ok(match eval::eval_inner(arg, a.cx)? {
        V::Range(rows) => eval::shaped(rows.into_iter().map(|row| row.into_iter().map(&f).collect()).collect()),
        v => f(v),
    })
}

fn one(a: &mut Args<'_, '_, '_>, i: usize) -> Result<Reference, &'static str> {
    let r = a.references(i)?.into_iter().next().ok_or("#VALUE!")?;
    eval::external(&r, a.cx)?;
    Ok(r)
}

/// A reference's sheet and its rows and columns, a whole column's as far as the sheet is used.
type Cells = (Option<String>, u32, u32, u32, u32);

fn bounds(r: &Reference, a: &mut Args<'_, '_, '_>) -> Result<Cells, &'static str> {
    let whole = Reference { end: Some(r.end.unwrap_or(r.start)), ..r.clone() };
    let (sheet, r0, r1, c0, c1) = eval::ref_bounds(&whole, a.cx)?;
    Ok((sheet.map(str::to_string), r0, r1, c0, c1))
}

fn address(a: &mut Args<'_, '_, '_>) -> R {
    let (row, col, kind, a1) = (a.num(0)?.trunc(), a.num(1)?.trunc(), a.num_or(2, 1.0)?.trunc(), a.truth_or(3, true)?);
    let (fixed_row, fixed_col) = (kind == 1.0 || kind == 2.0, kind == 1.0 || kind == 3.0);
    // In R1C1 one that isn't fixed is how far away it is, up or left when it's less than 0.
    let there = |n: f64, most: u32, fixed: bool| {
        let most = f64::from(most);
        if a1 || fixed {
            (1.0..=most).contains(&n)
        } else {
            n.abs() < most
        }
    };
    if !there(row, crate::MAX_ROWS, fixed_row) || !there(col, crate::MAX_COLS, fixed_col) || !(1.0..=4.0).contains(&kind) {
        return Err("#VALUE!");
    }
    let cell = if a1 {
        let mark = |fixed| if fixed { "$" } else { "" };
        format!("{}{}{}{row}", mark(fixed_col), CellRef::column_name(col as u32 - 1), mark(fixed_row))
    } else {
        let part = |letter: char, n: f64, fixed: bool| match n {
            n if fixed => format!("{letter}{n}"),
            0.0 => letter.to_string(),
            n => format!("{letter}[{n}]"),
        };
        format!("{}{}", part('R', row, fixed_row), part('C', col, fixed_col))
    };
    let sheet = if a.has(4) { a.text(4)? } else { String::new() };
    if sheet.is_empty() {
        return Ok(V::Text(cell.into()));
    }
    Ok(V::Text(format!("{}!{cell}", quote_sheet(&sheet)).into()))
}

fn cell(a: &mut Args<'_, '_, '_>) -> R {
    let what = a.text(0)?.to_lowercase();
    let r = if a.has(1) { Some(one(a, 1)?) } else { None };
    let (sheet, row, col) = match &r {
        Some(r) => {
            let (_, row, _, col, _) = eval::full_bounds(r);
            (r.sheet.clone(), row, col)
        }
        // The cell changed last, or the formula's own as far as this knows.
        None => {
            let (row, col) = a.cx.here().ok_or("#VALUE!")?;
            (None, row, col)
        }
    };
    let look = |a: &mut Args<'_, '_, '_>| -> CellLook { a.cx.cell_look(sheet.as_deref(), row, col).unwrap_or_default() };
    let text = |s: &str| Ok(V::Text(s.into()));
    let yes = |b: bool| Ok(V::Num(f64::from(u8::from(b))));
    match what.as_str() {
        "address" => {
            let at = format!("${}${}", CellRef::column_name(col), row + 1);
            Ok(V::Text(sheet.as_ref().map_or(at.clone(), |s| format!("{}!{at}", quote_sheet(s))).into()))
        }
        "col" => Ok(V::Num(f64::from(col) + 1.0)),
        "row" => Ok(V::Num(f64::from(row) + 1.0)),
        "contents" => Ok(match a.cx.cell(sheet.as_deref(), row, col) {
            V::Empty => V::Num(0.0),
            v => v,
        }),
        "type" => text(match a.cx.cell(sheet.as_deref(), row, col) {
            V::Empty => "b",
            V::Text(_) => "l",
            _ => "v",
        }),
        "color" => yes(negative_part(&look(a).format).is_some_and(|p| p.contains('['))),
        "parentheses" => yes(look(a).format.split(';').next().is_some_and(|p| p.contains('('))),
        "protect" => yes(look(a).locked),
        "width" => {
            let look = look(a);
            Ok(V::Range(vec![vec![V::Num(look.width.round()), V::Bool(look.usual_width)]]))
        }
        "prefix" => {
            let is_text = matches!(a.cx.cell(sheet.as_deref(), row, col), V::Text(_));
            text(match look(a).align.as_deref() {
                _ if !is_text => "",
                Some("right") => "\"",
                Some("center") => "^",
                Some("fill") => "\\",
                _ => "'",
            })
        }
        "format" => Ok(V::Text(format_code(&look(a).format).into())),
        // Where the workbook is saved, which only the app knows.
        "filename" => {
            a.cx.unsupported();
            text("")
        }
        _ => Err("#VALUE!"),
    }
}

fn negative_part(format: &str) -> Option<&str> {
    format.split(';').nth(1)
}

/// CELL's code for a number format: `F2`, `,0-`, `D1`.
fn format_code(format: &str) -> String {
    let first = format.split(';').next().unwrap_or_default();
    // What's in quotes or brackets isn't part of the number.
    let (mut plain, mut quoted, mut bracket) = (String::new(), false, false);
    for c in first.to_lowercase().chars() {
        match c {
            '"' => quoted = !quoted,
            '[' if !quoted => bracket = true,
            ']' if !quoted => bracket = false,
            c if !quoted && !bracket => plain.push(c),
            '$' | '€' | '£' | '¥' => plain.push(c),
            _ => {}
        }
    }
    let mut code = if format.eq_ignore_ascii_case("general") || format == "@" || plain.is_empty() {
        "G".to_string()
    } else if crate::numfmt::is_date_format(format) {
        let (day, month, year) = (plain.contains('d'), plain.contains("mmm"), plain.contains('y'));
        let time = plain.contains('h');
        let twelve = plain.contains("am/pm") || plain.contains("a/p");
        let seconds = plain.contains('s');
        match (month, day, year, time) {
            (true, true, true, _) => "D1",
            (true, true, false, _) => "D2",
            (true, false, _, _) => "D3",
            (false, true, true, _) => "D4",
            (false, true, false, _) => "D5",
            _ if twelve && seconds => "D6",
            _ if twelve => "D7",
            _ if seconds => "D8",
            _ => "D9",
        }
        .to_string()
    } else {
        let decimals = plain.split_once('.').map_or(0, |(_, d)| d.chars().take_while(|c| matches!(c, '0' | '#' | '?')).count());
        let letter = if plain.contains("e+") || plain.contains("e-") {
            "S"
        } else if plain.contains('%') {
            "P"
        } else if ['$', '€', '£', '¥'].iter().any(|c| plain.contains(*c)) {
            "C"
        } else if plain.contains(',') {
            ","
        } else {
            "F"
        };
        format!("{letter}{decimals}")
    };
    if negative_part(format).is_some_and(|p| p.contains('[')) {
        code.push('-');
    }
    if first.contains('(') {
        code.push_str("()");
    }
    code
}

fn pivot(a: &mut Args<'_, '_, '_>) -> R {
    if !a.len().is_multiple_of(2) {
        return Err("#REF!");
    }
    let field = a.text(0)?;
    let r = one(a, 1)?;
    let (row, col) = (r.start.row.unwrap_or(0), r.start.col.unwrap_or(0));
    let mut items = Vec::new();
    for i in (2..a.len()).step_by(2) {
        items.push((a.text(i)?, a.value(i + 1)?));
    }
    let shown = a.cx.pivot(r.sheet.as_deref(), (row, col), &field, &items)?;
    let values = shown.into_iter().map(|(row, col)| a.cx.cell(r.sheet.as_deref(), row, col));
    values.into_iter().find(|v| !matches!(v, V::Empty)).ok_or("#REF!")
}
