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
    fn numfmt_text_at_format_always_shows_finite_numbers(
        n in prop_oneof![
            -1e15f64..1e15f64,
            prop::num::f64::NORMAL,
            prop::num::f64::SUBNORMAL,
            Just(0.0),
            Just(-0.0),
        ]
    ) {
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

    // ---- Commit 2ddbd4eb: SheetsView refuses non-spreadsheet Office files (.docx & .pptx) and huge rows ----

    #[test]
    fn sheets_view_refuses_word_and_pptx_documents(text in "[a-zA-Z0-9 ]{0,20}") {
        use office_core::model::{Block, Frame, Inline, Paragraph, Run, Slide, SlideSize};
        let mut word = Document::new(Kind::Word);
        word.body = Body::Flow {
            blocks: vec![Block::Paragraph(Paragraph {
                content: vec![Inline::Text(Run::new(text.clone()))],
                ..Default::default()
            })],
        };
        let word_bytes = Compiler::new().write(&word, Kind::Word).unwrap();
        prop_assert!(SheetsView::open(&word_bytes, "disguised.xlsx").is_err());

        let mut pptx = Document::new(Kind::Slides);
        pptx.body = Body::Slides {
            size: SlideSize::default(),
            slides: vec![Slide {
                frames: vec![Frame::text_box(2, Default::default(), vec![Paragraph::text(text)])],
                ..Default::default()
            }],
        };
        let pptx_bytes = Compiler::new().write(&pptx, Kind::Slides).unwrap();
        prop_assert!(SheetsView::open(&pptx_bytes, "disguised.xlsx").is_err());
    }

    #[test]
    fn sheets_view_clamps_huge_row_numbers_without_oom_or_overflow(
        huge_row in prop_oneof![
            1_048_577u32..=2_147_483_648u32,
            (u32::MAX - 250)..=u32::MAX,
        ],
    ) {
        use office_core::opc::Package;
        use office_core::xml::ns;
        let base = SheetsView::blank(Kind::Sheets).save().unwrap();
        let mut pkg = Package::read(&base).unwrap();
        let xml = format!(
            r#"<worksheet xmlns="{}"><sheetData><row r="{huge_row}"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#,
            ns::X
        );
        pkg.replace("xl/worksheets/sheet1.xml", xml.into_bytes()).unwrap();
        let mut view = SheetsView::open(&pkg.to_bytes().unwrap(), "huge.xlsx").unwrap();
        let g = view.grid(0);
        prop_assert_eq!(g.rows, MAX_ROWS);
        prop_assert!(g.cols <= MAX_COLS);
        prop_assert!(g.content.0 <= g.rows && g.content.1 <= g.cols);
    }

    // ---- Commits 5138b18f & d3b50bbe: String formulas with empty `<v>` (`t="str"`) or missing `<v>` ----

    #[test]
    fn string_formulas_with_empty_or_missing_cache_evaluate_and_preserve_type(
        prefix in "[a-zA-Z]{1,8}",
        n in -500i32..500,
    ) {
        use office_core::opc::Package;
        use office_core::xml::ns;
        let base = SheetsView::blank(Kind::Sheets).save().unwrap();
        let mut pkg = Package::read(&base).unwrap();
        // B1: string formula with empty cached <v> under t="str" (POI / ClosedXML pattern)
        // C1: string formula with no <v> element (openpyxl pattern)
        // D1: string formula whose true result is empty string "" under t="str"
        let sheet = format!(
            r#"<worksheet xmlns="{}"><sheetData><row r="1"><c r="A1"><v>{n}</v></c><c r="B1" t="str"><f>"{prefix}-"&amp;A1</f><v></v></c><c r="C1"><f>"{prefix}:"&amp;A1</f></c><c r="D1" t="str"><f>IF(A1=A1,"","x")</f><v></v></c></row></sheetData></worksheet>"#,
            ns::X
        );
        pkg.replace("xl/worksheets/sheet1.xml", sheet.into_bytes()).unwrap();
        let bytes = pkg.to_bytes().unwrap();

        let mut view = SheetsView::open_with_now(&bytes, "strings.xlsx", Some(46_000.0)).unwrap();
        prop_assert_eq!(view.sheets()[0].value(CellRef::new(0, 1)), &Value::Text(format!("{prefix}-{n}").into()));
        prop_assert_eq!(view.sheets()[0].value(CellRef::new(0, 2)), &Value::Text(format!("{prefix}:{n}").into()));
        prop_assert_eq!(view.sheets()[0].value(CellRef::new(0, 3)), &Value::Text("".into()));

        // Saving and reopening preserves both evaluated strings and empty-text formula type (`t="str"`).
        let saved = view.save().unwrap();
        let saved_pkg = Package::read(&saved).unwrap();
        let saved_xml = String::from_utf8(saved_pkg.part("xl/worksheets/sheet1.xml").unwrap().to_vec()).unwrap();
        prop_assert!(saved_xml.contains(r#"r="B1" t="str""#), "{saved_xml}");
        prop_assert!(saved_xml.contains(r#"r="C1" t="str""#), "{saved_xml}");
        prop_assert!(saved_xml.contains(r#"r="D1" t="str""#), "{saved_xml}");

        let reopened = SheetsView::open(&saved, "strings.xlsx").unwrap();
        prop_assert_eq!(reopened.sheets()[0].value(CellRef::new(0, 1)), &Value::Text(format!("{prefix}-{n}").into()));
        prop_assert_eq!(reopened.sheets()[0].value(CellRef::new(0, 2)), &Value::Text(format!("{prefix}:{n}").into()));
    }

    // ---- Commit 6ee717e4: Conditional formatting, data validation, and pictures shift accurately ----

    #[test]
    fn cf_validation_and_pictures_shift_accurately_on_row_col_edits(
        r0 in 2u32..7,
        c0 in 2u32..6,
        dr in 1u32..3,
        dc in 1u32..3,
        horizontal in any::<bool>(),
        at in 0u32..=4,
        delta in prop_oneof![1i64..=3, -2i64..=-1],
    ) {
        use office_core::opc::content_types::types;
        use office_core::opc::Package;
        use office_core::xml::ns;

        let base = SheetsView::blank(Kind::Sheets).save().unwrap();
        let mut pkg = Package::read(&base).unwrap();
        // Add a dummy 1x1 PNG and drawing with a twoCellAnchor picture at (r0..=r0+dr, c0..=c0+dc).
        pkg.put("xl/media/image1.png", vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A], "image/png");
        let drawing = format!(
            r#"<xdr:wsDr xmlns:xdr="{}" xmlns:a="{}" xmlns:r="{}"><xdr:twoCellAnchor><xdr:from><xdr:col>{c0}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{r0}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>{}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to><xdr:pic><xdr:nvPicPr><xdr:cNvPr id="2" name="Pic1"/><xdr:cNvPicPr/></xdr:nvPicPr><xdr:blipFill><a:blip r:embed="rId1"/><a:stretch><a:fillRect/></a:stretch></xdr:blipFill><xdr:spPr/></xdr:pic><xdr:clientData/></xdr:twoCellAnchor></xdr:wsDr>"#,
            ns::XDR, ns::A, ns::R, c0 + dc, r0 + dr
        );
        pkg.put("xl/drawings/drawing1.xml", drawing.into_bytes(), office_core::formats::xlsx::chart::DRAWING_TYPE);
        pkg.relate("xl/drawings/drawing1.xml", office_core::opc::rels::kind::IMAGE, "xl/media/image1.png").unwrap();
        let dr_rid = pkg.relate("xl/worksheets/sheet1.xml", office_core::opc::rels::kind::DRAWING, "xl/drawings/drawing1.xml").unwrap();

        // Add dxf 0 to styles.xml so conditional formatting has a visible fill.
        let mut styles_xml = pkg.xml("xl/styles.xml").unwrap();
        let dxf = office_core::xml::parse_element(&format!(
            r#"<dxfs xmlns="{}" count="1"><dxf><fill><patternFill><bgColor rgb="FF00B050"/></patternFill></fill></dxf></dxfs>"#,
            ns::X
        )).unwrap();
        styles_xml.root.push(dxf);
        pkg.put_xml("xl/styles.xml", &styles_xml, types::XLSX_STYLES);

        let range = Range { start: CellRef::new(r0, c0), end: CellRef::new(r0 + dr, c0 + dc) };
        let sqref = range.to_string();
        let top_left = CellRef::new(r0, c0).to_string();
        let sheet_xml = format!(
            r#"<worksheet xmlns="{}" xmlns:r="{}"><sheetData><row r="{}"><c r="{top_left}"><v>99</v></c></row></sheetData><conditionalFormatting sqref="{sqref}"><cfRule type="cellIs" operator="greaterThan" dxfId="0" priority="1"><formula>0</formula></cfRule></conditionalFormatting><dataValidations count="1"><dataValidation type="list" sqref="{sqref}"><formula1>"Yes,No"</formula1></dataValidation></dataValidations><drawing r:id="{dr_rid}"/></worksheet>"#,
            ns::X, ns::R, r0 + 1
        );
        pkg.replace("xl/worksheets/sheet1.xml", sheet_xml.into_bytes()).unwrap();
        let bytes = pkg.to_bytes().unwrap();

        let mut view = SheetsView::open(&bytes, "shift.xlsx").unwrap();
        let orig_pic = view.sheets()[0].pictures[0].anchor;
        if horizontal {
            view.shift_cols(0, at, delta);
        } else {
            view.shift_rows(0, at, delta);
        }
        assert_sheets_view_invariants(&view);

        // Compute expected shifted span along the edited axis.
        let shift_coord = |i: u32| -> u32 {
            if i < at {
                i
            } else if delta < 0 && (i as i64) < at as i64 - delta {
                at
            } else {
                (i as i64 + delta).max(0) as u32
            }
        };
        let shift_span = |lo: u32, hi: u32| -> Option<(u32, u32)> {
            if delta > 0 {
                let d = delta as u32;
                if at <= lo {
                    Some((lo + d, hi + d))
                } else if at <= hi {
                    Some((lo, hi + d))
                } else {
                    Some((lo, hi))
                }
            } else {
                let del_lo = at;
                let del_hi = at + (-delta) as u32 - 1;
                if del_hi < lo {
                    Some((lo - (-delta) as u32, hi - (-delta) as u32))
                } else if del_lo > hi {
                    Some((lo, hi))
                } else if del_lo <= lo && del_hi >= hi {
                    None
                } else if del_lo <= lo {
                    Some((del_lo, hi - (-delta) as u32))
                } else if del_hi >= hi {
                    Some((lo, del_lo - 1))
                } else {
                    Some((lo, hi - (-delta) as u32))
                }
            }
        };

        let expected_range = if horizontal {
            shift_span(c0, c0 + dc).map(|(nc0, nc1)| Range { start: CellRef::new(r0, nc0), end: CellRef::new(r0 + dr, nc1) })
        } else {
            shift_span(r0, r0 + dr).map(|(nr0, nr1)| Range { start: CellRef::new(nr0, c0), end: CellRef::new(nr1, c0 + dc) })
        };

        // Check picture anchor shift.
        let pic_after = view.sheets()[0].pictures[0].anchor;
        if horizontal {
            prop_assert_eq!(pic_after.from.col, shift_coord(orig_pic.from.col));
            prop_assert_eq!(pic_after.to.unwrap().col, shift_coord(orig_pic.to.unwrap().col));
            prop_assert_eq!(pic_after.from.row, orig_pic.from.row);
        } else {
            prop_assert_eq!(pic_after.from.row, shift_coord(orig_pic.from.row));
            prop_assert_eq!(pic_after.to.unwrap().row, shift_coord(orig_pic.to.unwrap().row));
            prop_assert_eq!(pic_after.from.col, orig_pic.from.col);
        }

        // Check validation & CF after save + reopen!
        let saved = view.save().unwrap();
        let reopened = SheetsView::open(&saved, "shift.xlsx").unwrap();
        prop_assert_eq!(reopened.sheets()[0].pictures[0].anchor, pic_after);
        if let Some(er) = expected_range {
            prop_assert!(reopened.cell_info(0, er.start).validation.is_some(), "missing validation at {}", er.start);
            prop_assert!(reopened.cell_info(0, er.end).validation.is_some(), "missing validation at {}", er.end);
            // If the cell holding 99 survived inside the shifted range, CF fill must apply there.
            let cell_pos = if horizontal {
                if delta < 0 && c0 >= at && (c0 as i64) < at as i64 - delta { None } else { Some(CellRef::new(r0, shift_coord(c0))) }
            } else if delta < 0 && r0 >= at && (r0 as i64) < at as i64 - delta {
                None
            } else {
                Some(CellRef::new(shift_coord(r0), c0))
            };
            if let Some(pos) = cell_pos {
                if er.contains(pos) {
                    prop_assert!(office_sheets::conditional::format_at(reopened.doc(), 0, pos, None).fill.fg.is_some());
                }
            }
        }
        // Undo restores the original picture anchor.
        prop_assert!(view.undo());
        prop_assert_eq!(view.sheets()[0].pictures[0].anchor, orig_pic);
    }

    // ---- Commit 9982d78c: Excel table calculated-column & totals formulas stay aligned on row/col edits ----

    #[test]
    fn excel_table_formulas_stay_aligned_on_row_col_shifts(
        op in prop_oneof![
            // Insert/delete rows on Sheet2 (including deleting the first data row at row 1!)
            (0u8..1, prop_oneof![Just((1u32, -1i64)), (0u32..=5, 1i64..=3), (3u32..=5, -1i64..=-1)]),
            // Insert/delete cols on Sheet2 before the table (table is at G1:H3, cols 6..=7)
            (1u8..2, prop_oneof![(0u32..=5, 1i64..=2), (0u32..=4, -1i64..=-1)]),
            // Insert/delete rows/cols on Sheet1 (referenced by totals formula Summary!$B$2)
            (2u8..3, (0u32..=3, 1i64..=2)),
        ],
    ) {
        use office_core::opc::Package;
        use office_core::xml::{ns, Element, Node};
        const FIXTURE: &[u8] = include_bytes!("v111-table-row-base.xlsx");
        const TABLE: &str = "xl/tables/table1.xml";

        let mut pkg = Package::read(FIXTURE).unwrap();
        let mut xml = pkg.xml(TABLE).unwrap();
        let col_el = xml.root.child_mut(ns::X, "tableColumns").unwrap().elements_mut().nth(1).unwrap();
        let first = "SUM(G2,$G$1,Summary!B2,RefTable[@Item])";
        let second = "SUM(G3,$G$1,Summary!B3,RefTable[@Item])";
        col_el.child_mut(ns::X, "calculatedColumnFormula").unwrap().children = vec![Node::Text(first.into())];
        col_el.push(Element::new(ns::X, "totalsRowFormula").with_text("SUM($G$2:G3,Summary!$B$2)"));
        pkg.replace(TABLE, xml.to_bytes()).unwrap();

        let mut view = SheetsView::open(&pkg.to_bytes().unwrap(), "table.xlsx").unwrap();
        view.set_input(1, CellRef::parse("H2").unwrap(), &format!("={first}"));
        view.set_input(1, CellRef::parse("H3").unwrap(), &format!("={second}"));

        let (kind, (at, delta)) = op;
        match kind {
            0 => view.shift_rows(1, at, delta),
            1 => view.shift_cols(1, at, delta),
            _ => view.shift_rows(0, at, delta),
        }
        assert_sheets_view_invariants(&view);

        let saved = view.save().unwrap();
        let saved_pkg = Package::read(&saved).unwrap();
        let table = saved_pkg.xml(TABLE).unwrap().root;
        let tref = Range::parse(table.attr("ref").unwrap()).unwrap();
        // When a blank row is inserted right at the first data row (row 1), the existing calculated
        // formula shifts down by `delta` rows; otherwise the first surviving data row sits at `tref.start.row + 1`.
        let calc_row = if kind == 0 && delta > 0 && at == 1 {
            tref.start.row + 1 + delta as u32
        } else {
            tref.start.row + 1
        };
        let calc_cell = CellRef::new(calc_row, tref.end.col);
        let reopened = SheetsView::open(&saved, "table.xlsx").unwrap();
        let sheet_formula = reopened.sheets()[1].cell(calc_cell).and_then(|c| c.formula.as_deref()).map(String::as_str);
        let table_col = table.child(ns::X, "tableColumns").unwrap().children_named(ns::X, "tableColumn").nth(1).unwrap();
        let table_calc = table_col.child(ns::X, "calculatedColumnFormula").unwrap().text();
        let table_totals = table_col.child(ns::X, "totalsRowFormula").unwrap().text();
        prop_assert_eq!(sheet_formula, Some(table_calc.as_str()), "table calculatedColumnFormula diverged from worksheet cell {}", calc_cell);
        prop_assert!(formula::parse(&table_calc).is_ok(), "unparseable calc formula: {}", table_calc);
        prop_assert!(formula::parse(&table_totals).is_ok(), "unparseable totals formula: {}", table_totals);

        // Undo restores the original table range and formulas.
        prop_assert!(view.undo());
        let undone = view.save().unwrap();
        let undone_table = Package::read(&undone).unwrap().xml(TABLE).unwrap().root;
        prop_assert_eq!(undone_table.attr("ref"), Some("G1:H3"));
        let undone_col = undone_table.child(ns::X, "tableColumns").unwrap().children_named(ns::X, "tableColumn").nth(1).unwrap();
        prop_assert_eq!(undone_col.child(ns::X, "calculatedColumnFormula").unwrap().text(), first);
    }

    // ---- Commit f6344be0: Writan.SheetSize never shrinks below cells in use and round-trips ----

    #[test]
    fn sheet_size_never_shrinks_below_used_cells_and_roundtrips(
        cell_r in 0u32..40,
        cell_c in 0u32..25,
        req_r in 1u32..80,
        req_c in 1u32..50,
    ) {
        use office_core::opc::Package;
        let mut view = SheetsView::from_document(Document::new(Kind::Sheets), Kind::Sheets);
        view.set_input(0, CellRef::new(cell_r, cell_c), "42");
        view.set_sheet_size(0, req_r, req_c);

        let expected_grid_r = req_r.max(cell_r + 1).min(MAX_ROWS);
        let expected_grid_c = req_c.max(cell_c + 1).min(MAX_COLS);
        let expected_saved = (req_r.clamp(1, MAX_ROWS), req_c.clamp(1, MAX_COLS));
        prop_assert_eq!(view.sheets()[0].size, Some(expected_saved));
        let g = view.grid(0);
        prop_assert_eq!((g.rows, g.cols), (expected_grid_r, expected_grid_c));
        prop_assert!(g.rows > cell_r && g.cols > cell_c);

        let saved = view.save().unwrap();
        let wb_xml = String::from_utf8(Package::read(&saved).unwrap().part("xl/workbook.xml").unwrap().to_vec()).unwrap();
        prop_assert!(wb_xml.contains(office_sheets::SIZE_NAME), "missing Writan.SheetSize in {wb_xml}");
        let mut reopened = SheetsView::open(&saved, "sized.xlsx").unwrap();
        prop_assert_eq!(reopened.sheets()[0].size, Some(expected_saved));
        prop_assert_eq!((reopened.grid(0).rows, reopened.grid(0).cols), (expected_grid_r, expected_grid_c));
    }

    // ---- Audit fixes: move_chart / locate extreme floats never panic ----

    #[test]
    fn move_chart_never_panics_on_arbitrary_f64_coords(
        x in arb_extreme_f64(),
        y in arb_extreme_f64(),
        w in arb_extreme_f64(),
        h in arb_extreme_f64(),
    ) {
        use office_core::model::ChartKind;
        let mut view = SheetsView::from_document(Document::new(Kind::Sheets), Kind::Sheets);
        view.set_input(0, CellRef::new(0, 0), "A");
        view.set_input(0, CellRef::new(0, 1), "10");
        view.set_input(0, CellRef::new(1, 0), "B");
        view.set_input(0, CellRef::new(1, 1), "20");
        let idx = view.add_chart(0, Range::parse("A1:B2").unwrap(), ChartKind::Column).unwrap();
        view.move_chart(0, idx, x, y, w, h);
        let charts = view.charts(0);
        prop_assert_eq!(charts.len(), 1);
        prop_assert!(charts[0].x.is_finite() && charts[0].y.is_finite());
        prop_assert!(charts[0].w.is_finite() && charts[0].h.is_finite());
    }
}

#[test]
fn office_sheets_audit_bug_regressions() {
    use office_core::opc::Package;
    use office_core::xml::{self, ns};
    use office_sheets::{column_width, row_height, set_column_width, CellFormat, Font, StyleSheet};

    // 1. styles.rs: numFmtId = u32::MAX does not overflow when adding a new custom format, and sz="NaN" is ignored.
    let styles_xml = format!(
        r#"<styleSheet xmlns="{}"><numFmts count="1"><numFmt numFmtId="4294967295" formatCode="0.000"/></numFmts><fonts count="1"><font><sz val="NaN"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellXfs></styleSheet>"#,
        ns::X
    );
    let mut ss = StyleSheet::parse(xml::parse(styles_xml.as_bytes()).unwrap());
    assert_eq!(ss.format(0).font.size, None, "NaN font size must be filtered out");
    let fmt =
        CellFormat { number_format: "\"€\"#,##0.00".into(), font: Font { size: Some(12.0), ..Default::default() }, ..Default::default() };
    let idx1 = ss.add(&fmt);
    let idx2 = ss.add(&fmt);
    assert_eq!(idx1, idx2, "style deduplication must work cleanly");
    assert_eq!(ss.format(idx1).number_format, "\"€\"#,##0.00");

    // 2. lib.rs: column_width / set_column_width / row_height at u32::MAX and NaN do not panic.
    let mut doc = Document::new(Kind::Sheets);
    assert_eq!(column_width(&doc, 0, u32::MAX), None);
    set_column_width(&mut doc, 0, u32::MAX, Some(12.0));
    assert_eq!(row_height(&doc, 0, u32::MAX), None);

    // 3. view/mod.rs: make_grid ignores NaN / negative widths and heights, keeping col_x/row_y finite & monotonic.
    let base = SheetsView::blank(Kind::Sheets).save().unwrap();
    let mut pkg = Package::read(&base).unwrap();
    let xml = format!(
        r#"<worksheet xmlns="{}"><sheetFormatPr defaultColWidth="NaN" defaultRowHeight="-5"/><cols><col min="1" max="2" width="NaN" customWidth="1"/><col min="3" max="3" width="-10" customWidth="1"/></cols><sheetData><row r="1" ht="NaN" customHeight="1"><c r="A1"><v>1</v></c></row><row r="2" ht="-20" customHeight="1"><c r="A2"><v>2</v></c></row></sheetData></worksheet>"#,
        ns::X
    );
    pkg.replace("xl/worksheets/sheet1.xml", xml.into_bytes()).unwrap();
    let mut view = SheetsView::open(&pkg.to_bytes().unwrap(), "bogus_dims.xlsx").unwrap();
    assert_eq!(column_width(view.doc(), 0, 0), None);
    assert_eq!(row_height(view.doc(), 0, 0), None);
    let g = view.grid(0);
    assert!(g.default_width.is_finite() && g.default_width > 0.0);
    assert!(g.default_height.is_finite() && g.default_height > 0.0);
    for i in 0..20 {
        assert!(g.x(i).is_finite() && g.x(i) <= g.x(i + 1));
        assert!(g.y(i).is_finite() && g.y(i) <= g.y(i + 1));
    }
}

#[test]
fn sol_review_regressions_boundary_shift_filters_greek_find_and_subsecond() {
    use office_core::opc::Package;
    use office_core::xml::{ns, Element};
    use office_sheets::dates::DateSystem;

    // H1: Inserting a column/row must NOT silently drop occupied data at XFD1 or row 1_048_576.
    let mut v = SheetsView::blank(Kind::Sheets);
    let xfd1 = CellRef::new(0, MAX_COLS - 1);
    let a_last = CellRef::new(MAX_ROWS - 1, 0);
    v.set_input(0, xfd1, "edge-col");
    v.set_input(0, a_last, "edge-row");
    v.shift_cols(0, 0, 1);
    v.shift_rows(0, 0, 1);
    let saved = v.save().unwrap();
    let reopened = SheetsView::open(&saved, "edge.xlsx").unwrap();
    assert_eq!(reopened.cell_info(0, xfd1).input, "edge-col", "XFD1 data was dropped on insert col");
    assert_eq!(reopened.cell_info(0, a_last).input, "edge-row", "bottom row data was dropped on insert row");

    // M1: Excel table autoFilter filterColumn/@colId remaps on insert inside table and drops on delete.
    const FIXTURE: &[u8] = include_bytes!("v111-table-row-base.xlsx");
    const TABLE: &str = "xl/tables/table1.xml";
    let mut pkg = Package::read(FIXTURE).unwrap();
    let mut txml = pkg.xml(TABLE).unwrap();
    if let Some(af) = txml.root.child_mut(ns::X, "autoFilter") {
        af.push(Element::new(ns::X, "filterColumn").with_attr("", "colId", "1"));
    } else {
        txml.root.push(
            Element::new(ns::X, "autoFilter")
                .with_attr("", "ref", "G1:H3")
                .with_child(Element::new(ns::X, "filterColumn").with_attr("", "colId", "1")),
        );
    }
    pkg.replace(TABLE, txml.to_bytes()).unwrap();
    let mut tv = SheetsView::open(&pkg.to_bytes().unwrap(), "af.xlsx").unwrap();
    // Table is G1:H3 (cols 6..=7). Insert 1 col at H (col 7) -> table becomes G1:I3, colId 1 moves to 2.
    tv.shift_cols(1, 7, 1);
    let after_ins = Package::read(&tv.save().unwrap()).unwrap().xml(TABLE).unwrap().root;
    let af_ins = after_ins.child(ns::X, "autoFilter").unwrap();
    assert_eq!(af_ins.attr("ref"), Some("G1:I3"));
    let fc_ins: Vec<_> = af_ins.children_named(ns::X, "filterColumn").filter_map(|e| e.attr("colId")).collect();
    assert_eq!(fc_ins, vec!["2"], "filterColumn colId did not shift when column inserted inside table");
    // Deleting col I (col 8, where colId=2 now lives) drops that filterColumn.
    tv.shift_cols(1, 8, -1);
    let after_del = Package::read(&tv.save().unwrap()).unwrap().xml(TABLE).unwrap().root;
    let af_del = after_del.child(ns::X, "autoFilter").unwrap();
    assert_eq!(af_del.attr("ref"), Some("G1:H3"));
    assert_eq!(af_del.children_named(ns::X, "filterColumn").count(), 0, "deleted column filter should be dropped");

    // M3: Greek final sigma Find ("ος") & Replace ("ok") on "ΟΣ" both match and replace accurately.
    let mut gv = SheetsView::blank(Kind::Sheets);
    gv.set_input(0, CellRef::new(0, 0), "ΟΣ");
    let found = gv.find("ος");
    assert_eq!(found, vec![(0, CellRef::new(0, 0))]);
    let replaced = gv.replace(&found, "ος", "ok");
    assert_eq!(replaced, 1);
    assert_eq!(gv.cell_info(0, CellRef::new(0, 0)).input, "ok");

    // L1: Subsecond single-step rounding (no double rounding on 1.9946s under mm:ss.00).
    let s1 = numfmt::format(&Value::Number(1.9946 / 86_400.0), "mm:ss.00", DateSystem::From1900).text;
    assert_eq!(s1, "00:01.99", "1.9946s rounded twice to {s1}");
    let s2 = numfmt::format(&Value::Number(1.9951 / 86_400.0), "mm:ss.00", DateSystem::From1900).text;
    assert_eq!(s2, "00:02.00");
    let mid = numfmt::format(&Value::Number(1.0 + 86_399.996 / 86_400.0), "yyyy-mm-dd hh:mm:ss.00", DateSystem::From1900).text;
    assert_eq!(mid, "1900-01-02 00:00:00.00");
}
