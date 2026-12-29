//! Which formulas are dynamic arrays, as Excel tells them apart.
//!
//! Every formula typed today works on whole ranges, and spills. A file says so only of those where
//! it makes a difference, as an array formula with a mark of its own (`cm`). A formula without it
//! is from before, and where a range stands for one value it takes the cell in its own row or
//! column. Excel shows an `@` there. So a formula's text means the same wherever it goes only with
//! those marks in it: [`explicit`] puts them in one that's read, and [`settle`] takes them out of
//! one that's written, if it can do without being an array.

use super::{call_end, edited, file_text, lex, plain_name, Tok, Tokens};
use crate::functions::{self, Function};

/// What the workbook says of a name: whether it's more than one cell, a function, or neither.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Named {
    One,
    Many,
}

type Names<'a> = &'a dyn Fn(&str) -> Named;

/// A call or a pair of brackets, and what's in it.
struct Frame {
    /// The function, `None` for brackets and for one Excel doesn't have.
    function: Option<&'static Function>,
    call: bool,
    parent: usize,
    /// Which argument of the parent's it's in.
    place: usize,
    /// The argument being read, and which have had an operator in them.
    arg: usize,
    operators: Vec<usize>,
    /// An AGGREGATE from LARGE on, whose fourth argument is which to take.
    takes: bool,
}

/// Each token's frame and argument.
struct Layout {
    frames: Vec<Frame>,
    of: Vec<(usize, usize)>,
}

impl Layout {
    fn new(tokens: &Tokens) -> Layout {
        let outside = Frame { function: None, call: false, parent: 0, place: 0, arg: 0, operators: Vec::new(), takes: false };
        let mut out = Layout { frames: vec![outside], of: Vec::with_capacity(tokens.len()) };
        let mut open = vec![0];
        for (i, (tok, _)) in tokens.iter().enumerate() {
            let at = *open.last().unwrap_or(&0);
            out.of.push((at, out.frames[at].arg));
            match tok {
                Tok::Open => {
                    let (function, call) = match i.checked_sub(1).map(|j| &tokens[j].0) {
                        Some(Tok::Ident(name)) => (functions::find(plain_name(&name.to_ascii_uppercase())), true),
                        // `LAMBDA(…)(…)`, `[1]!Convert(…)`
                        Some(Tok::Close | Tok::SheetName(..)) => (None, true),
                        _ => (None, false),
                    };
                    open.push(out.frames.len());
                    let takes = function.is_some_and(|f| f.name == "AGGREGATE") && {
                        let args = arguments(tokens, i);
                        args.len() == 4 && matches!(&tokens[args[0].clone()], [(Tok::Number(kind), _)] if *kind >= 14.0)
                    };
                    out.frames.push(Frame { function, call, parent: at, place: out.frames[at].arg, arg: 0, operators: Vec::new(), takes });
                }
                Tok::Close if open.len() > 1 => {
                    open.pop();
                }
                Tok::Comma => out.frames[at].arg += 1,
                Tok::Op(_) => {
                    let arg = out.frames[at].arg;
                    out.frames[at].operators.push(arg);
                    // An operator in brackets is one in the argument they're in.
                    let mut at = at;
                    while !out.frames[at].call && at != 0 {
                        let place = out.frames[at].place;
                        at = out.frames[at].parent;
                        out.frames[at].operators.push(place);
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn param(&self, frame: usize, arg: usize) -> u8 {
        let frame = &self.frames[frame];
        if frame.takes && arg == 3 {
            return b's';
        }
        frame.function.map_or(b'n', |f| f.param(arg))
    }

    /// Whether everything here works on whole arrays even in a formula from before.
    fn forced(&self, (mut frame, mut arg): (usize, usize)) -> bool {
        while frame != 0 {
            if self.param(frame, arg) == b'A' {
                return true;
            }
            (frame, arg) = (self.frames[frame].parent, self.frames[frame].place);
        }
        false
    }

    /// Whether a range here stands for one value.
    fn single(&self, at: (usize, usize)) -> bool {
        if self.forced(at) {
            return false;
        }
        let (mut frame, mut arg) = at;
        loop {
            if frame == 0 {
                return true;
            }
            match self.param(frame, arg) {
                b's' => return true,
                b'a' => return self.frames[frame].operators.contains(&arg),
                b'r' | b'l' => return false,
                _ if self.frames[frame].operators.contains(&arg) => return true,
                _ => {}
            }
            (frame, arg) = (self.frames[frame].parent, self.frames[frame].place);
        }
    }
}

/// Whether a token on its own is more than one cell.
fn is_many(tok: &Tok, names: Names<'_>) -> bool {
    match tok {
        Tok::Ref(r) => r.end.is_some_and(|end| end != r.start || end.row.is_none() || end.col.is_none()),
        Tok::Table(r) => {
            use super::TableRows::{Headers, ThisRow, Totals};
            let one_row = matches!(r.rows.as_slice(), [ThisRow | Headers | Totals]);
            !(one_row && r.first_column.is_some() && r.last_column.is_none())
        }
        Tok::Ident(name) => names(name) == Named::Many,
        // Of a name in another workbook only a table's columns say what they are.
        Tok::SheetName(on, name) if on.starts_with('[') => name.ends_with(']'),
        Tok::SheetName(_, name) => names(name) == Named::Many,
        _ => false,
    }
}

/// The tokens of each argument of the call whose bracket opens at `open`.
fn arguments(tokens: &Tokens, open: usize) -> Vec<std::ops::Range<usize>> {
    let end = call_end(tokens, open).unwrap_or(tokens.len());
    let (mut out, mut depth, mut start) = (Vec::new(), 0usize, open + 1);
    for (i, (tok, _)) in tokens.iter().enumerate().take(end).skip(open + 1) {
        match tok {
            Tok::Open | Tok::OpenBrace => depth += 1,
            Tok::Close | Tok::CloseBrace => depth = depth.saturating_sub(1),
            Tok::Comma if depth == 0 => {
                out.push(start..i);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(start..end);
    out
}

/// Whether an argument can be more than one cell, itself or by what it calls (`OFFSET(A1,0,0,3)`).
fn is_wide(tokens: &Tokens, arg: std::ops::Range<usize>, names: Names<'_>) -> bool {
    if tokens[arg.clone()].iter().any(|(t, _)| is_many(t, names)) {
        return true;
    }
    // `{1,2;3,4}`: a row of it is more than one value too.
    let has = |tok: &Tok| tokens[arg.clone()].iter().any(|(t, _)| t == tok);
    if has(&Tok::OpenBrace) && has(&Tok::Comma) && has(&Tok::Semi) {
        return true;
    }
    let mut i = arg.start;
    while i < arg.end {
        let Some((Tok::Ident(name), _)) = tokens.get(i).filter(|_| tokens.get(i + 1).is_some_and(|t| t.0 == Tok::Open)) else {
            i += 1;
            continue;
        };
        let upper = name.to_ascii_uppercase();
        let name = plain_name(&upper);
        let many = match name {
            "IF" | "IFS" | "SWITCH" | "CHOOSE" | "IFERROR" | "IFNA" => {
                arguments(tokens, i + 1).into_iter().any(|arg| is_wide(tokens, arg, names))
            }
            "LET" => true,
            _ => functions::find(name).is_some_and(|f| f.gives_array()) || call_is_many(name, tokens, i + 1, names),
        };
        if many {
            return true;
        }
        // What's in its arguments was for it.
        i = call_end(tokens, i + 1).map_or(arg.end, |end| end + 1);
    }
    false
}

/// Whether a call where one value is wanted can come to more, for functions that don't always.
fn call_is_many(name: &str, tokens: &Tokens, open: usize, names: Names<'_>) -> bool {
    let args = arguments(tokens, open);
    let arg = |i: usize| args.get(i).map(|r| &tokens[r.clone()]);
    // A place that can't be 0 or left out, either of which is all of them.
    let one = |i: usize| match arg(i) {
        Some([(Tok::Number(n), _)]) => *n >= 1.0,
        Some([(Tok::Ident(name), _), (Tok::Open, _), .., (Tok::Close, _)]) => {
            let upper = name.to_ascii_uppercase();
            let end = args.get(i).and_then(|r| call_end(tokens, r.start + 1).map(|end| end + 1 == r.end));
            matches!(plain_name(&upper), "MATCH" | "XMATCH" | "ROW" | "ROWS" | "COLUMN" | "COLUMNS") && end == Some(true)
        }
        _ => false,
    };
    let lines = |i: usize| match arg(i) {
        Some([(Tok::Ref(r), _)]) => {
            let end = r.end.unwrap_or(r.start);
            Some((r.start.col == end.col, r.start.row == end.row))
        }
        _ => None,
    };
    let wide = |i: usize| args.get(i).is_some_and(|r| is_wide(tokens, r.clone(), names));
    let array_in = |t: &[(Tok, std::ops::Range<usize>)]| t.iter().any(|(t, _)| matches!(t, Tok::OpenBrace));
    match name {
        "INDEX" => !one(1) || if args.len() > 2 { !one(2) } else { wide(0) && lines(0).is_none_or(|(col, row)| !col && !row) },
        "OFFSET" => args.len() > 3 || wide(0),
        // Its width, and whether that's the usual one.
        "CELL" => matches!(arg(0), Some([(Tok::Text(what), _)]) if what.eq_ignore_ascii_case("width")),
        "N" | "T" => arg(0).is_some_and(array_in),
        // Which to take, if it turns out to be from LARGE on.
        "AGGREGATE" => {
            let known = matches!(arg(0), Some([(Tok::Number(_), _)]));
            !known && args.len() == 4 && (wide(3) || arg(3).is_some_and(array_in))
        }
        "INDIRECT" => !matches!(arg(0), Some([(Tok::Text(t), _)]) if !t.contains(':')),
        "ROW" | "COLUMN" | "ISFORMULA" | "FORMULATEXT" => wide(0),
        // One column looked in and one returned, or one row of each.
        "XLOOKUP" => match (lines(1), lines(2)) {
            (Some((col, row)), Some((back_col, back_row))) => !(col && back_col || row && back_row),
            _ => wide(2),
        },
        _ => false,
    }
}

/// Whether a formula has to be an array to come to what it says, and the ranges in it that
/// stand for one value. Those in SINGLE don't count.
fn read(tokens: &Tokens, names: Names<'_>) -> (bool, Vec<std::ops::Range<usize>>) {
    let layout = Layout::new(tokens);
    let mut array = false;
    let mut spots = Vec::new();
    for (i, (tok, span)) in tokens.iter().enumerate() {
        let at = layout.of[i];
        let called = tokens.get(i + 1).is_some_and(|t| t.0 == Tok::Open);
        let in_single = layout.frames[at.0].function.is_some_and(|f| f.name == "SINGLE");
        match tok {
            Tok::Ident(name) if called => {
                let upper = name.to_ascii_uppercase();
                let name = plain_name(&upper);
                // What stands for one value in a formula from before: Excel shows an `@` there too.
                let mut one = |many: bool| {
                    let end = call_end(tokens, i + 1);
                    let joined = |j: Option<usize>| j.and_then(|j| tokens.get(j)).is_some_and(|t| t.0 == Tok::Colon);
                    if let Some(end) = end.filter(|end| many && !joined(i.checked_sub(1)) && !joined(Some(end + 1))) {
                        spots.push(span.start..tokens[end].1.end);
                    }
                    many
                };
                array |= match functions::find(name) {
                    Some(f) if f.name == "SINGLE" => !layout.single(at),
                    // What they come to can be anything.
                    Some(f) if matches!(f.name, "LET" | "LAMBDA" | "REDUCE") => true,
                    // Excel saves the newer ones as arrays wherever they are.
                    Some(f) if f.gives_array() => f.prefix().is_some() || one(layout.single(at) && !in_single),
                    Some(f) if f.name == "AGGREGATE" => !in_single && call_is_many(f.name, tokens, i + 1, names),
                    // These give only their first in a formula that isn't an array, whatever they're in.
                    Some(f) if matches!(f.name, "ROW" | "COLUMN" | "ISFORMULA" | "FORMULATEXT") => {
                        one(!layout.forced(at) && !in_single && call_is_many(f.name, tokens, i + 1, names))
                    }
                    Some(f) => one(layout.single(at) && !in_single && call_is_many(f.name, tokens, i + 1, names)),
                    None => names(name) == Named::Many,
                };
            }
            // Its members are apart by commas or semicolons.
            Tok::OpenBrace => {
                let end = tokens[i..].iter().position(|t| t.0 == Tok::CloseBrace).map_or(tokens.len(), |n| i + n);
                array |= tokens[i..end].iter().any(|t| matches!(t.0, Tok::Comma | Tok::Semi)) && layout.single(at);
            }
            Tok::Hash | Tok::At | Tok::Trimmed(..) => array = true,
            // `A1:INDEX(…)`
            Tok::Colon => array |= layout.single(at) && !in_single,
            tok if !called && !in_single && is_many(tok, names) && layout.single(at) => {
                // One end of a range that's worked out isn't the range.
                let joined = |j: Option<usize>| j.and_then(|j| tokens.get(j)).is_some_and(|t| t.0 == Tok::Colon);
                if !joined(i.checked_sub(1)) && !joined(Some(i + 1)) {
                    spots.push(span.clone());
                }
                array = true;
            }
            _ => {}
        }
    }
    (array, spots)
}

/// Whether a formula is only numbers, single cells and sums of them (`E2*F2+1`), as most in a list
/// are: it's no array, whatever the workbook's names. `false` for one that would take reading.
fn only_cells(src: &str) -> bool {
    let b = src.as_bytes();
    let mut i = 0;
    let run = |i: &mut usize, is: fn(&u8) -> bool| {
        let start = *i;
        while b.get(*i).is_some_and(is) {
            *i += 1;
        }
        *i - start
    };
    while i < b.len() {
        match b[i] {
            b'+' | b'-' | b'*' | b'/' | b'^' | b'&' | b'=' | b'<' | b'>' | b'%' | b' ' | b'(' | b')' | b'.' => i += 1,
            // Not one with a letter after it (`1E5`, `2:3`).
            b'0'..=b'9' => {
                run(&mut i, u8::is_ascii_digit);
                if b.get(i).is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, b'_' | b'$')) {
                    return false;
                }
            }
            b'$' | b'A'..=b'Z' | b'a'..=b'z' => {
                i += usize::from(b[i] == b'$');
                // Columns past ZZ and rows past 999,999 may be names, and `LOG10(` is a function.
                let letters = run(&mut i, u8::is_ascii_alphabetic);
                i += usize::from(b.get(i) == Some(&b'$'));
                let first = b.get(i).copied();
                let digits = run(&mut i, u8::is_ascii_digit);
                let ends = b.get(i).is_none_or(|c| !c.is_ascii_alphanumeric() && !matches!(c, b'_' | b'.' | b'(' | b'$' | b'\\'));
                if !(1..=2).contains(&letters) || !(1..=6).contains(&digits) || first == Some(b'0') || !ends {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

/// The text of a formula that isn't an array with SINGLE around each range that stands for one
/// value, as it would have to be typed to come to the same.
pub(crate) fn explicit(src: &str, names: Names<'_>) -> String {
    if only_cells(src) {
        return src.to_string();
    }
    let Ok(tokens) = lex(src) else { return src.to_string() };
    let (_, spots) = read(&tokens, names);
    if spots.is_empty() {
        return src.to_string();
    }
    let around = |s: std::ops::Range<usize>| [(s.start..s.start, "_xlfn.SINGLE(".to_string()), (s.end..s.end, ")".to_string())];
    edited(src, spots.into_iter().flat_map(around).collect())
}

/// A typed formula as the workbook keeps it, and whether it's a dynamic array.
pub(crate) fn settle(src: String, names: Names<'_>) -> (String, bool) {
    if only_cells(&src) {
        return (src, false);
    }
    let text = file_text(&src);
    let Ok(tokens) = lex(&text) else { return (src, false) };
    let (array, _) = read(&tokens, names);
    if array {
        return (text, true);
    }
    // Without it, a range takes one value by itself.
    let mut edits = Vec::new();
    for (i, (tok, span)) in tokens.iter().enumerate() {
        let Tok::Ident(name) = tok else { continue };
        if plain_name(&name.to_ascii_uppercase()) != "SINGLE" || tokens.get(i + 1).is_none_or(|t| t.0 != Tok::Open) {
            continue;
        }
        if let Some(close) = call_end(&tokens, i + 1) {
            edits.push((span.start..tokens[i + 1].1.end, String::new()));
            edits.push((tokens[close].1.clone(), String::new()));
        }
    }
    if edits.is_empty() {
        // Its newer functions get their markers when it's saved.
        return (src, false);
    }
    (edited(&text, edits), false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(name: &str) -> Named {
        if matches!(name, "Sales" | "MYFN") {
            Named::Many
        } else {
            Named::One
        }
    }

    #[test]
    fn formulas_of_single_cells_arent_read() {
        for plain in ["E2*F2", "$A$1+B$2/(C3-1.5)", "a1&b2 >= 3%", "ZZ999999"] {
            assert!(only_cells(plain), "{plain}");
        }
        for other in
            ["A1:A3", "Sales*2", "Q1Sales", "LOG10(A1)", "A1#", "@A1", "AB1.x", "A0", "XFE1", "{1,2}", "S!A1", "1:3", "A1_", "A1é", "T[a]"]
        {
            assert!(!only_cells(other), "{other}");
        }
    }

    #[test]
    fn formulas_that_work_on_ranges_are_arrays() {
        for plain in [
            "SUM(A1:A3)",
            "A1+B1",
            "SUMPRODUCT(LEN(A1:A3)*(B1:B3>1))",
            "INDEX(A1:A9,3)",
            "INDEX(A1:C9,3,2)",
            "INDEX(A1:A9,MATCH(1,B1:B9,0))",
            "VLOOKUP(A1,B1:D9,2,0)",
            "XLOOKUP(A1,B1:B9,C1:C9)",
            "SUMIFS(A:A,B:B,C1)",
            "IF(A1>0,SUM(B1:B3),0)",
            "INDIRECT(\"A1\")",
            "SUM(OFFSET(A1,0,0,3,1))",
            "SUM(Sales)",
            "COUNT({1,2,3})",
            "Table1[@Qty]*2",
            "ROW(A5)",
            "INDEX(LINEST(A1:A9,B1:B9),1,2)",
            "LOOKUP(2,1/(A1:A9<>\"\"),B1:B9)",
        ] {
            assert_eq!(settle(plain.to_string(), &names), (plain.to_string(), false), "{plain}");
            assert_eq!(explicit(plain, &names), plain);
        }
        for (typed, stored) in [
            ("A1:A3", "A1:A3"),
            ("A1:A3*2", "A1:A3*2"),
            ("SUM(A1:A3*2)", "SUM(A1:A3*2)"),
            ("SUM((A1:A3)*2)", "SUM((A1:A3)*2)"),
            ("LEN(A1:A3)", "LEN(A1:A3)"),
            ("IF(A1:A3>1,1,0)", "IF(A1:A3>1,1,0)"),
            ("IF(B1,A1:A3,0)", "IF(B1,A1:A3,0)"),
            ("Sales", "Sales"),
            ("MYFN(1)", "MYFN(1)"),
            ("{1,2}", "{1,2}"),
            ("INDEX(A1:C9,2,0)", "INDEX(A1:C9,2,0)"),
            ("INDEX(A1:C9,D1,2)", "INDEX(A1:C9,D1,2)"),
            ("SUM(Sheet1!A1:B1#)", "SUM(Sheet1!A1:_xlfn.ANCHORARRAY(Sheet1!B1))"),
            ("SUM('v1.0'!A1:.B5)", "SUM(_xlfn._TRO_TRAILING('v1.0'!A1:B5))"),
            ("SUM(Café#)", "SUM(_xlfn.ANCHORARRAY(Café))"),
            ("TRANSPOSE(A1:A3)", "TRANSPOSE(A1:A3)"),
            ("ROW(A1:A3)", "ROW(A1:A3)"),
            ("COUNTIF(A1:A3,B1:B3)", "COUNTIF(A1:A3,B1:B3)"),
            ("XLOOKUP(A1,B1:B9,C1:E9)", "_xlfn.XLOOKUP(A1,B1:B9,C1:E9)"),
            ("SUM(FILTER(A1:A3,B1:B3>1))", "SUM(_xlfn._xlws.FILTER(A1:A3,B1:B3>1))"),
            ("SUM(B1#)", "SUM(_xlfn.ANCHORARRAY(B1))"),
            ("SUM(A:.A)", "SUM(_xlfn._TRO_TRAILING(A:A))"),
            ("SUM(@A1:A3)", "SUM(_xlfn.SINGLE(A1:A3))"),
            ("LET(x,A1,x+1)", "_xlfn.LET(_xlpm.x,A1,_xlpm.x+1)"),
        ] {
            assert_eq!(settle(typed.to_string(), &names), (stored.to_string(), true), "{typed}");
        }
    }

    #[test]
    fn a_formula_from_before_shows_where_it_takes_one_value() {
        for (stored, shown) in [
            ("A1:A3*2", "@A1:A3*2"),
            ("LEN(A1:A3)&Sales", "LEN(@A1:A3)&@Sales"),
            ("SUM(A1:A3*B1:B3)", "SUM(@A1:A3*@B1:B3)"),
            ("VLOOKUP(A:A,D:E,2,0)", "VLOOKUP(@A:A,D:E,2,0)"),
        ] {
            let text = explicit(stored, &names);
            assert_eq!(super::super::display_text(&text), shown);
            assert_eq!(settle(shown.to_string(), &names), (stored.to_string(), false), "typed again, it's the same formula");
        }
    }
}
