//! Property-based tests for `office-sheets` covering EVERY historical spreadsheet bug fix
//! and core mathematical/stateful invariants.
//!
//! Run more cases with `PROPTEST_CASES=2000 cargo test -p office-sheets --test properties`.

use std::collections::HashSet;

use office_core::model::{Body, CellRef, Document, Kind, Range, Value};
use office_core::Compiler;
use office_sheets::dates::{date, from_serial, to_serial, DateSystem};
use office_sheets::eval::{self, Values, V};
use office_sheets::formula::{self, close_brackets, display_text, file_text};
use office_sheets::numfmt;
use office_sheets::view::SheetsView;
use office_sheets::{recalculate_with_report, Sheets, MAX_COLS, MAX_ROWS};
use proptest::prelude::*;

fn arb_numfmt_code() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("General".to_string()),
        Just("@".to_string()),
        Just("0.00%".to_string()),
        Just("0.00%%%%%".to_string()),
        Just("0.00E+00".to_string()),
        Just("##0.0E+0".to_string()),
        Just("###0.00E+00".to_string()),
        Just("# ?/?".to_string()),
        Just("# ??/??".to_string()),
        Just("?/10".to_string()),
        Just("m/d/yyyy".to_string()),
        Just("mm:ss.0".to_string()),
        Just("mm:ss.00".to_string()),
        Just("[h]:mm:ss".to_string()),
        Just("0;-0;\"zero\";\"[\"@\"]\"".to_string()),
        Just("[>NaN]0;[<=0]\"low\";0.00".to_string()),
        Just("[Red]#,##0.00;\"neg:\"@".to_string()),
        "[0#?.,%E+\\-;@\"\\[\\]ymdhs/\\\\_* ]{0,24}",
    ]
}

fn arb_extreme_f64() -> impl Strategy<Value = f64> {
    prop_oneof![
        Just(0.0),
        Just(-0.0),
        Just(1.0),
        Just(-1.0),
        Just(0.999999999999),
        Just(1e-320),
        Just(-1e-320),
        Just(f64::MIN_POSITIVE),
        Just(f64::MAX),
        Just(f64::MIN),
        Just(1e307),
        Just(-1e307),
        Just(1e308),
        Just(2_958_465.999_999_999_5),
        Just(2_957_003.999_999_999_5),
        Just(f64::NAN),
        Just(f64::INFINITY),
        Just(f64::NEG_INFINITY),
        -1e15f64..1e15f64,
        prop::num::f64::ANY,
    ]
}

fn assert_sheets_view_invariants(view: &SheetsView) {
    let sheets = view.sheets();
    assert!(!sheets.is_empty(), "workbook must have at least one sheet");
    let mut seen_names = HashSet::new();
    for s in sheets {
        // Sheet name validity (matches xlsx/write.rs::sheet_names)
        assert!(!s.name.is_empty(), "empty sheet name");
        assert!(!s.name.eq_ignore_ascii_case("History"), "forbidden sheet name History");
        assert!(seen_names.insert(s.name.to_lowercase()), "duplicate sheet name {:?}", s.name);

        // Strictly sorted rows & cells within Excel grid bounds
        assert!(s.rows.windows(2).all(|w| w[0].index < w[1].index), "rows not strictly sorted");
        for row in &s.rows {
            assert!(row.index < MAX_ROWS, "row index {} >= MAX_ROWS", row.index);
            assert!(row.cells.windows(2).all(|w| w[0].col < w[1].col), "cells not strictly sorted");
            for cell in &row.cells {
                assert!(cell.col < MAX_COLS, "col {} >= MAX_COLS", cell.col);
                if let Value::Number(n) = cell.value {
                    assert!(n.is_finite(), "non-finite number {n} stored at ({}, {})", row.index, cell.col);
                }
            }
        }

        // Merges: normalized, non-degenerate, in-bounds, pairwise disjoint!
        for (i, m) in s.merges.iter().enumerate() {
            assert!(m.start.row <= m.end.row && m.start.col <= m.end.col, "unnormalized merge {m}");
            assert!(m.start != m.end, "degenerate single-cell merge {m}");
            assert!(m.end.row < MAX_ROWS && m.end.col < MAX_COLS, "out-of-bounds merge {m}");
            for other in &s.merges[i + 1..] {
                let overlap = m.start.row <= other.end.row
                    && other.start.row <= m.end.row
                    && m.start.col <= other.end.col
                    && other.start.col <= m.end.col;
                assert!(!overlap, "overlapping merges {m} and {other}");
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    // ---- Dates: bijection, year <= 9999 bound, monotonicity, DATE() overflow safety ----

    #[test]
    fn dates_from_serial_always_valid_year_and_roundtrips(
        serial in arb_extreme_f64(),
        is_1904 in any::<bool>(),
    ) {
        let sys = if is_1904 { DateSystem::From1904 } else { DateSystem::From1900 };
        if let Some(dt) = from_serial(serial, sys) {
            prop_assert!((1900..=9999).contains(&dt.year), "year out of range: {:?} for {} ({:?})", dt, serial, sys);
            prop_assert!((1..=12).contains(&dt.month));
            prop_assert!(dt.hour < 24 && dt.minute < 60 && dt.second < 60 && dt.milli < 1000);
            let back = to_serial(dt, sys);
            prop_assert!((back - serial).abs() <= 1e-6, "roundtrip mismatch: {} -> {:?} -> {}", serial, dt, back);
        }
    }

    #[test]
    fn dates_1900_and_1904_cross_system_preserve_calendar_date(
        days in 1462u32..2_957_000,
    ) {
        // Commit a4dbd9b0: converting a date from 1900 to 1904 and back preserves the exact DateTime.
        let dt1900 = from_serial(f64::from(days), DateSystem::From1900).unwrap();
        let s1904 = to_serial(dt1900, DateSystem::From1904);
        let dt1904 = from_serial(s1904, DateSystem::From1904).unwrap();
        prop_assert_eq!(dt1904, dt1900);
        prop_assert_eq!(to_serial(dt1904, DateSystem::From1900), f64::from(days));
    }

    #[test]
    fn dates_excel_date_function_never_panics(
        y in any::<i64>(),
        m in any::<i64>(),
        d in any::<i64>(),
        is_1904 in any::<bool>(),
    ) {
        let sys = if is_1904 { DateSystem::From1904 } else { DateSystem::From1900 };
        let res = date(y, m, d, sys);
        prop_assert!(res.is_nan() || from_serial(res, sys).is_some(), "invalid serial {}", res);
    }

    // ---- Numfmt: zero-panic on arbitrary floats & codes, Text `@` on numbers (998b642b) ----

    #[test]
    fn numfmt_never_panics_on_any_float_and_code(
        n in arb_extreme_f64(),
        code in arb_numfmt_code(),
        is_1904 in any::<bool>(),
    ) {
        let sys = if is_1904 { DateSystem::From1904 } else { DateSystem::From1900 };
        let out = numfmt::format(&Value::Number(n), &code, sys);
        prop_assert!(!out.text.contains("NaN"), "NaN leaked into display: {:?} for {} with {:?}", out.text, n, code);
    }

    #[test]
    fn numfmt_text_at_format_always_shows_finite_numbers(n in -1e15f64..1e15f64) {
        // Commit 998b642b: Text format `@` on any finite number must never render blank.
        let out = numfmt::format(&Value::Number(n), "@", DateSystem::From1900);
        prop_assert!(!out.text.is_empty());
        prop_assert_eq!(out.text, numfmt::general(n));
    }

    // ---- Formula parser, shift, close_brackets, file_text/display_text ----

    #[test]
    fn formula_functions_never_panic_on_arbitrary_utf8(src in "\\PC{0,80}") {
        let _ = formula::parse(&src);
        let _ = formula::shift(&src, 3, -2);
        let _ = close_brackets(&src);
        let _ = file_text(&src);
        let _ = display_text(&src);
    }

    #[test]
    fn formula_shift_always_produces_parseable_formula_even_off_grid(
        row in 0u32..50,
        col in 0u32..50,
        row_abs in any::<bool>(),
        col_abs in any::<bool>(),
        sheet in prop_oneof![Just(None), Just(Some("Sheet1")), Just(Some("My Sheet")), Just(Some("Q1"))],
        dr in -60i64..60,
        dc in -60i64..60,
    ) {
        let col_str = CellRef::column_name(col);
        let r_part = format!("{}{}{}{}", if col_abs { "$" } else { "" }, col_str, if row_abs { "$" } else { "" }, row + 1);
        let src = match sheet {
            None => format!("SUM({r_part},1)"),
            Some(s) if s.contains(' ') => format!("SUM('{s}'!{r_part},1)"),
            Some(s) => format!("SUM({s}!{r_part},1)"),
        };
        let shifted = formula::shift(&src, dr, dc).unwrap();
        // Crucial round-trip invariant (Counterexample #4): shifted formula MUST always parse!
        prop_assert!(formula::parse(&shifted).is_ok(), "shift({:?}, {}, {}) = {:?} failed to parse", src, dr, dc, shifted);
    }

    #[test]
    fn formula_shift_composition_and_absolute_invariance(
        row in 100u32..500,
        col in 100u32..500,
        dr1 in -40i64..40,
        dc1 in -40i64..40,
        dr2 in -40i64..40,
        dc2 in -40i64..40,
    ) {
        let c = CellRef::new(row, col);
        let rel = format!("{c}");
        let abs = format!("${}${}", CellRef::column_name(col), row + 1);
        let src = format!("{rel}+{abs}");
        let s1 = formula::shift(&src, dr1, dc1).unwrap();
        let s2 = formula::shift(&s1, dr2, dc2).unwrap();
        let direct = formula::shift(&src, dr1 + dr2, dc1 + dc2).unwrap();
        prop_assert_eq!(&s2, &direct);
        // Absolute coordinate never changes.
        let expected_suffix = format!("+{abs}");
        prop_assert!(direct.ends_with(&expected_suffix));
    }

    #[test]
    fn future_function_markers_are_idempotent_and_roundtrip(
        func in prop_oneof![
            Just("XLOOKUP"), Just("XMATCH"), Just("IFS"), Just("SWITCH"),
            Just("MAXIFS"), Just("MINIFS"), Just("STDEV.S"), Just("CONCAT"),
            Just("TEXTJOIN"), Just("IFNA"), Just("XOR"), Just("NUMBERVALUE"),
        ],
        arg in "[A-Z]{1,2}[1-9][0-9]?",
    ) {
        // Commit 83b7ee29: _xlfn. rewriting is idempotent and round-trips through display_text.
        let src = format!(r#"{func}({arg},"{func}(")"#);
        let stored = file_text(&src);
        prop_assert_eq!(file_text(&stored), stored.clone());
        prop_assert_eq!(display_text(&stored), src);
    }

    #[test]
    fn close_brackets_closes_unbalanced_open_parens(
        depth in 0usize..12,
        inner in "[A-Z0-9+,]{0,10}",
    ) {
        // Commit b0da4041: open brackets close cleanly on Enter.
        let src = format!("{}A1,{inner}", "SUM(".repeat(depth));
        let closed = close_brackets(&src);
        let opens = closed.bytes().filter(|&b| b == b'(').count();
        let closes = closed.bytes().filter(|&b| b == b')').count();
        prop_assert_eq!(opens, closes);
    }

    // ---- Sparse exact lookup vs dense oracle (commits c2c01487, 92b25adb, 1f8f353f) ----

    #[test]
    fn sparse_exact_lookup_matches_dense_scan_including_blanks(
        // Each slot: 0 = untouched (no row/cell), 1 = stored empty cell (formatted blank), 2..=6 = number 0..=4
        slots in prop::collection::vec(0u8..7, 1..=20),
        horizontal in any::<bool>(),
        query_kind in 0u8..7,
    ) {
        let mut doc = Document::new(Kind::Sheets);
        let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
        for (i, &slot) in slots.iter().enumerate() {
            let at = if horizontal { CellRef::new(0, i as u32) } else { CellRef::new(i as u32, 0) };
            match slot {
                0 => {} // untouched blank
                1 => {
                    // Stored blank (formatted cell with Value::Empty)
                    sheets[0].cell_mut(at).style = Some(1);
                }
                v => {
                    sheets[0].set(at, Value::Number(f64::from(v - 2)));
                }
            }
        }
        let range = if horizontal {
            format!("A1:{}1", CellRef::column_name((slots.len() - 1) as u32))
        } else {
            format!("A1:A{}", slots.len())
        };
        // Query cell at Z1 (outside range)
        let query_cell = CellRef::new(0, 25);
        match query_kind {
            0 | 1 => {} // empty query
            v => sheets[0].set(query_cell, Value::Number(f64::from(v - 2))),
        }
        let target_cell = CellRef::new(1, 25);
        sheets[0].cell_mut(target_cell).formula = Some(Box::new(format!("MATCH(Z1,{range},0)")));
        office_sheets::recalculate(&mut doc, None);

        let expected = slots.iter().position(|&s| {
            if query_kind <= 1 {
                s <= 1
            } else {
                s == query_kind
            }
        });
        let Body::Workbook { sheets } = &doc.body else { unreachable!() };
        let got = sheets[0].value(target_cell);
        match expected {
            Some(idx) => prop_assert_eq!(got, &Value::Number((idx + 1) as f64)),
            None => prop_assert_eq!(got, &Value::Error("#N/A".into())),
        }
    }

    // ---- Circular reference detection soundness & completeness (commit bdbf2d12) ----

    #[test]
    fn circular_reference_detection_matches_graph_cycles(
        // 6 cells A1..A6; each either constant 1, or references 1 or 2 other cells in 0..6
        edges in prop::collection::vec(prop::collection::vec(0usize..6, 0..=2), 6..=6),
    ) {
        let mut doc = Document::new(Kind::Sheets);
        let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
        for (i, deps) in edges.iter().enumerate() {
            let at = CellRef::new(i as u32, 0);
            if deps.is_empty() {
                sheets[0].set(at, Value::Number(1.0));
            } else {
                let expr = deps.iter().map(|&d| format!("A{}", d + 1)).collect::<Vec<_>>().join("+");
                sheets[0].cell_mut(at).formula = Some(Box::new(expr));
            }
        }
        let report = recalculate_with_report(&mut doc, None);
        let reported: HashSet<usize> = report.circular.iter().map(|(_, c)| c.row as usize).collect();

        // Ground truth: node i is in a directed cycle iff i can reach i in >= 1 steps.
        let mut expected = HashSet::new();
        for start in 0..6 {
            let mut visited = HashSet::new();
            let mut stack: Vec<usize> = edges[start].clone();
            while let Some(u) = stack.pop() {
                if u == start {
                    expected.insert(start);
                    break;
                }
                if visited.insert(u) {
                    stack.extend(&edges[u]);
                }
            }
        }
        prop_assert_eq!(reported, expected.clone());
        let Body::Workbook { sheets } = &doc.body else { unreachable!() };
        for i in expected {
            prop_assert_eq!(sheets[0].value(CellRef::new(i as u32, 0)), &Value::Number(0.0));
        }
    }

    // ---- Stateful SheetsView model-based property test (merges, shifts, renames, undo/redo, save!) ----

    #[test]
    fn sheets_view_stateful_invariants_and_undo_save_roundtrip(
        ops in prop::collection::vec(
            prop_oneof![
                // Set cell input (numbers, edge numbers, formulas, text)
                (0u32..8, 0u32..6, prop_oneof![
                    Just("42".to_string()),
                    Just("1e999".to_string()),
                    Just("(-5)".to_string()),
                    Just("1,234.5,6".to_string()),
                    Just("=SUM(A1:B2)".to_string()),
                    Just("=A1+1".to_string()),
                    Just("2026-01-31".to_string()),
                    Just("hello".to_string()),
                    Just("".to_string()),
                ]).prop_map(|(r, c, v)| (0u8, r, c, 0i64, v)),
                // Toggle merge
                (0u32..6, 0u32..4, 1u32..3, 1u32..3).prop_map(|(r, c, dr, dc)| (1u8, r, c, ((dr << 8) | dc) as i64, String::new())),
                // Shift rows (insert or delete)
                (0u32..8, -3i64..=3).prop_filter("non-zero shift", |(_, n)| *n != 0).prop_map(|(at, n)| (2u8, at, 0, n, String::new())),
                // Shift cols (insert or delete)
                (0u32..6, -2i64..=2).prop_filter("non-zero shift", |(_, n)| *n != 0).prop_map(|(at, n)| (3u8, 0, at, n, String::new())),
                // Add sheet
                Just((4u8, 0, 0, 0, String::new())),
                // Rename sheet (including tricky names like History, Unicode, quotes, spaces)
                prop_oneof![
                    Just("History".to_string()),
                    Just("Q1 Sales".to_string()),
                    Just("O'Brien".to_string()),
                    Just("Ü".to_string()),
                    Just("ü".to_string()),
                    "[A-Za-z0-9 ':/\\?*\\[\\]]{0,35}",
                ].prop_map(|name| (5u8, 0, 0, 0, name)),
                // Undo / Redo
                Just((6u8, 0, 0, 0, String::new())),
                Just((7u8, 0, 0, 0, String::new())),
            ],
            1..25,
        ),
    ) {
        let mut view = SheetsView::from_document(Document::new(Kind::Sheets), Kind::Sheets);
        for (op, a, b, n, s) in ops {
            let sheet_count = view.sheets().len();
            let si = (a as usize) % sheet_count;
            match op {
                0 => view.set_input(0, CellRef::new(a, b), &s),
                1 => {
                    let dr = ((n >> 8) & 0xff) as u32;
                    let dc = (n & 0xff) as u32;
                    view.toggle_merge(0, Range { start: CellRef::new(a, b), end: CellRef::new(a + dr, b + dc) });
                }
                2 => view.shift_rows(0, a, n),
                3 => view.shift_cols(0, b, n),
                4 => if sheet_count < 4 { view.add_sheet(); },
                5 => view.rename_sheet(si, &s),
                6 => { view.undo(); }
                _ => { view.redo(); }
            }
            assert_sheets_view_invariants(&view);
        }
        // Every reachable state must save cleanly to valid .xlsx and reopen!
        let compiler = Compiler::new().with_layer(Sheets);
        let saved = compiler.write(view.doc(), Kind::Sheets).unwrap();
        let reopened = compiler.read(&saved, Some("out.xlsx")).unwrap();
        let before = view.sheets();
        let Body::Workbook { sheets: after } = &reopened.body else {
            panic!("expected workbook");
        };
        prop_assert_eq!(before.len(), after.len());
        for (bs, as_) in before.iter().zip(after) {
            prop_assert_eq!(&bs.name, &as_.name);
            prop_assert_eq!(&bs.merges, &as_.merges);
        }
    }
}

#[test]
fn counterexample_regressions_verified() {
    // 1. Z3 counterexample: from_serial 1904 past 9999 & 1900 ms-carry past 9999
    assert_eq!(from_serial(2_957_066.0, DateSystem::From1904), None);
    assert_eq!(from_serial(2_958_465.999_999_999_5, DateSystem::From1900), None);
    assert_eq!(from_serial(2_957_003.0, DateSystem::From1904).unwrap().year, 9999);
    assert_eq!(from_serial(2_958_465.0, DateSystem::From1900).unwrap().year, 9999);

    // 2. Z3 counterexample: disjoint merges A1:A3 & A4:A5 stay disjoint when rows 2..4 deleted
    let mut view = SheetsView::from_document(Document::new(Kind::Sheets), Kind::Sheets);
    view.toggle_merge(0, Range::parse("A1:A3").unwrap());
    view.toggle_merge(0, Range::parse("A4:A5").unwrap());
    view.shift_rows(0, 1, -3);
    assert_sheets_view_invariants(&view);
    // And A1:A2 + A3:A4 deleting row 2: A1:A2 shrinks to A1 (dropped), A3:A4 moves to A2:A3!
    let mut view2 = SheetsView::from_document(Document::new(Kind::Sheets), Kind::Sheets);
    view2.toggle_merge(0, Range::parse("A1:A2").unwrap());
    view2.toggle_merge(0, Range::parse("A3:A4").unwrap());
    view2.shift_rows(0, 1, -1);
    assert_sheets_view_invariants(&view2);
    assert_eq!(view2.sheets()[0].merges, vec![Range::parse("A2:A3").unwrap()]);

    // 3. numfmt panics: 1e307 with 0.00% and subnormal 1e-320 with 0.00E+00
    assert_eq!(numfmt::format(&Value::Number(1e307), "0.00%", DateSystem::From1900).text, "#NUM!");
    let sub = numfmt::format(&Value::Number(1e-320), "0.00E+00", DateSystem::From1900).text;
    assert_eq!(sub, "1.00E-320");
    // Subsecond carry: 00:00.999 under mm:ss.0 => 00:01.0
    assert_eq!(numfmt::format(&Value::Number(0.999 / 86_400.0), "mm:ss.0", DateSystem::From1900).text, "00:01.0");

    // 4. formula::shift off-grid with sheet qualifier produces parseable #REF!
    let shifted = formula::shift("Sheet1!A1", -1, 0).unwrap();
    assert_eq!(shifted, "#REF!");
    assert_eq!(eval::eval(&formula::parse(&shifted).unwrap(), &mut Values::default()), V::Err("#REF!"));

    // 5. rename_sheet rejects History and Unicode case duplicates
    let mut view3 = SheetsView::from_document(Document::new(Kind::Sheets), Kind::Sheets);
    view3.rename_sheet(0, "History");
    assert_ne!(view3.sheets()[0].name, "History");
    view3.rename_sheet(0, "Ü");
    view3.add_sheet();
    view3.rename_sheet(1, "ü");
    assert_eq!(view3.sheets()[1].name, "Sheet2");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    // ---- Commits c72bf7e5, 30096ec2, 5ac72ea0, 6d4ebd85, 9af97e21, afb1af7a, dad101c7 ----
    // Cut & paste retargets dependent formulas and preserves values even after unrelated edits.

    #[test]
    fn sheets_cut_paste_preserves_dependent_formula_value_through_unrelated_edits(
        val in -10_000i32..10_000,
        dst_row in 2u32..10,
        dst_col in 2u32..8,
        unrelated in -100i32..100,
    ) {
        let mut view = SheetsView::from_document(Document::new(Kind::Sheets), Kind::Sheets);
        view.set_input(0, CellRef::new(0, 0), &val.to_string());
        view.set_input(0, CellRef::new(0, 1), "=A1*2");
        let before = view.sheets()[0].value(CellRef::new(0, 1)).clone();
        prop_assert_eq!(&before, &Value::Number(f64::from(val) * 2.0));

        let src = Range { start: CellRef::new(0, 0), end: CellRef::new(0, 0) };
        let (tsv, clip) = view.copy(0, src, Some("cut-1"));
        view.cut(0, src, "cut-1".into());
        // Unrelated edit outside cut source must not cancel pending cut (afb1af7a).
        view.set_input(0, CellRef::new(0, 9), &unrelated.to_string());
        let dst = Range { start: CellRef::new(dst_row, dst_col), end: CellRef::new(dst_row, dst_col) };
        view.paste(0, dst, &tsv, clip);

        let after = view.sheets()[0].value(CellRef::new(0, 1)).clone();
        prop_assert_eq!(after, before);
        assert_sheets_view_invariants(&view);
    }

    // ---- Commits 1312250c, fc54e822: Cross-sheet formulas follow row/col inserts & sheet renames ----

    #[test]
    fn cross_sheet_formulas_follow_inserts_and_renames(
        val in -5_000i32..5_000,
        insert_count in 1i64..=4,
        new_name in "[A-Za-z][A-Za-z0-9 ']{1,12}[A-Za-z0-9]",
    ) {
        prop_assume!(!new_name.eq_ignore_ascii_case("History"));
        prop_assume!(!new_name.eq_ignore_ascii_case("Sheet2"));
        let mut view = SheetsView::from_document(Document::new(Kind::Sheets), Kind::Sheets);
        view.add_sheet();
        view.set_input(0, CellRef::new(2, 1), &val.to_string()); // Sheet1!B3
        view.set_input(1, CellRef::new(0, 0), "=Sheet1!B3+10");
        let expected = Value::Number(f64::from(val) + 10.0);
        prop_assert_eq!(view.sheets()[1].value(CellRef::new(0, 0)), &expected);

        // Insert rows above row 2 on Sheet1: Sheet2's formula must shift and keep the exact result!
        view.shift_rows(0, 1, insert_count);
        prop_assert_eq!(view.sheets()[1].value(CellRef::new(0, 0)), &expected);

        // Rename Sheet1: Sheet2's formula must rewrite its qualifier and keep the exact result!
        view.rename_sheet(0, &new_name);
        prop_assert_eq!(view.sheets()[1].value(CellRef::new(0, 0)), &expected);

        // Save and reopen must preserve everything cleanly!
        let saved = view.save().unwrap();
        let reopened = SheetsView::open(&saved, "book.xlsx").unwrap();
        prop_assert_eq!(reopened.sheets()[1].value(CellRef::new(0, 0)), &expected);
    }

    // ---- Commits d3b50bbe, 5138b18f: Uncached & empty-cached string formulas calculate on open ----

    #[test]
    fn uncached_formulas_calculate_on_open(a in -1000i32..1000, b in -1000i32..1000) {
        let mut doc = Document::new(Kind::Sheets);
        let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
        sheets[0].set(CellRef::new(0, 0), Value::Number(f64::from(a)));
        sheets[0].set(CellRef::new(0, 1), Value::Number(f64::from(b)));
        sheets[0].cell_mut(CellRef::new(0, 2)).formula = Some(Box::new("A1+B1".into()));
        // Intentionally leave C1.value == Value::Empty (uncached).
        let bytes = Compiler::new().with_layer(Sheets).write(&doc, Kind::Sheets).unwrap();
        let view = SheetsView::open_with_now(&bytes, "uncached.xlsx", Some(45_000.0)).unwrap();
        prop_assert_eq!(view.sheets()[0].value(CellRef::new(0, 2)), &Value::Number(f64::from(a + b)));
    }

    // ---- Commit 646bdb83: Long flat formula chains parse, evaluate, and drop without stack overflow ----

    #[test]
    fn long_flat_formula_chain_parses_and_evaluates(len in 150usize..400) {
        let src = std::iter::repeat_n("1", len).collect::<Vec<_>>().join("+");
        let expr = formula::parse(&src).unwrap();
        let val = eval::eval(&expr, &mut Values::default());
        prop_assert_eq!(val, V::Num(len as f64));
    }

    // ---- Commit 2ddbd4eb: SheetsView refuses non-spreadsheet Office files ----

    #[test]
    fn sheets_view_refuses_word_documents(text in "[a-zA-Z0-9 ]{0,20}") {
        use office_core::model::{Block, Inline, Paragraph, Run};
        let mut doc = Document::new(Kind::Word);
        doc.body = Body::Flow {
            blocks: vec![Block::Paragraph(Paragraph {
                content: vec![Inline::Text(Run::new(text))],
                ..Default::default()
            })],
        };
        let bytes = Compiler::new().write(&doc, Kind::Word).unwrap();
        prop_assert!(SheetsView::open(&bytes, "disguised.xlsx").is_err());
    }
}
