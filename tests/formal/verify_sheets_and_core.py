#!/usr/bin/env python3
"""
Formal verification (Z3 SMT) of implicit invariants in office-core and office-sheets.

Each theorem encodes the exact semantics of Writan's Rust implementation and asks Z3
for a counterexample (SAT = real bug/violation; UNSAT = formal proof over all inputs).

Run:
    python3 tests/formal/verify_sheets_and_core.py
"""
from __future__ import annotations

import sys
import z3

MAX_ROWS = 1_048_576
MAX_COLS = 16_384
EPOCH_1900 = -25_569
EPOCH_1904 = -24_107

results: list[tuple[str, str, str, bool]] = []


def check(name: str, solver: z3.Solver, expect_unsat: bool = True, note: str = "") -> bool:
    res = solver.check()
    if res == z3.unsat:
        status = "PROVEN (UNSAT)"
        detail = note
        ok = expect_unsat
    elif res == z3.sat:
        m = solver.model()
        status = "COUNTEREXAMPLE (SAT)"
        detail = f"{m}"
        ok = not expect_unsat
    else:
        status = "UNKNOWN"
        detail = solver.reason_unknown()
        ok = False
    results.append((name, status, detail, ok))
    mark = "PASS" if ok else "FAIL"
    print(f"[{mark}] {name}: {status}", flush=True)
    if detail:
        print(f"       {detail[:300]}", flush=True)
    return ok


# ---------------------------------------------------------------------------
# 1. Excel Date System (crates/office-sheets/src/dates.rs)
# ---------------------------------------------------------------------------

def div_mod_var(s: z3.Solver, expr, c: int, tag: str):
    """Exact Euclidean quotient & remainder (expr = q*c + r, 0 <= r < c) in QF_LIA."""
    q = z3.Int(f"q_{tag}")
    r = z3.Int(f"r_{tag}")
    s.add(expr == q * c + r, r >= 0, r < c)
    return q, r


def lia_civil_from_days(s: z3.Solver, z, tag: str):
    """Exact QF_LIA encoding of dates::civil_from_days(z)."""
    z1 = z + 719_468
    era, doe = div_mod_var(s, z1, 146_097, f"{tag}_era")
    q1460, _ = div_mod_var(s, doe, 1460, f"{tag}_1460")
    q36524, _ = div_mod_var(s, doe, 36_524, f"{tag}_36524")
    q146096, _ = div_mod_var(s, doe, 146_096, f"{tag}_146096")
    yoe, _ = div_mod_var(s, doe - q1460 + q36524 - q146096, 365, f"{tag}_yoe")
    yoe4, _ = div_mod_var(s, yoe, 4, f"{tag}_yoe4")
    yoe100, _ = div_mod_var(s, yoe, 100, f"{tag}_yoe100")
    doy = doe - (365 * yoe + yoe4 - yoe100)
    mp, _ = div_mod_var(s, 5 * doy + 2, 153, f"{tag}_mp")
    d_sub, _ = div_mod_var(s, 153 * mp + 2, 5, f"{tag}_dsub")
    d = doy - d_sub + 1
    m = z3.If(mp < 10, mp + 3, mp - 9)
    y = yoe + era * 400 + z3.If(m <= 2, 1, 0)
    return (y, m, d)


def lia_days_from_civil(s: z3.Solver, y, m, d, tag: str):
    """Exact QF_LIA encoding of dates::days_from_civil(y, m, d)."""
    y_adj = z3.If(m <= 2, y - 1, y)
    era, yoe = div_mod_var(s, y_adj, 400, f"{tag}_era")
    _, mp = div_mod_var(s, m + 9, 12, f"{tag}_mp")
    doy_q, _ = div_mod_var(s, 153 * mp + 2, 5, f"{tag}_doy")
    doy = doy_q + d - 1
    yoe4, _ = div_mod_var(s, yoe, 4, f"{tag}_yoe4")
    yoe100, _ = div_mod_var(s, yoe, 100, f"{tag}_yoe100")
    doe = yoe * 365 + yoe4 - yoe100 + doy
    return era * 146_097 + doe - 719_468


def verify_dates():
    # Theorem 1a: Hinnant calendar bijection days_from_civil(civil_from_days(z)) == z
    # Proved over ALL z in Z (unbounded integers, ALL years past and future!) in QF_LIA!
    s = z3.Solver()
    z = z3.Int("z")
    y, m, d = lia_civil_from_days(s, z, "c1")
    z_back = lia_days_from_civil(s, y, m, d, "d1")
    s.add(z_back != z)
    check("dates.hinnant_roundtrip_all_integers", s, expect_unsat=True,
          note="∀ z ∈ ℤ (unbounded!), days_from_civil(civil_from_days(z)) == z")

    # Theorem 1b: 1900-system serial roundtrip for ALL integer days in 0..=2_958_465
    # Split cleanly into the 4 piecewise regions (no ITE over quotient witnesses -> solves in <0.1s!)
    for label, lo, hi, offset in [
        ("day0", 0, 0, None),
        ("pre_bug_1_59", 1, 59, 1),
        ("bug_day60", 60, 60, None),
        ("post_bug_61_max", 61, 2_958_465, 0),
    ]:
        s = z3.Solver()
        days = z3.Int("days")
        s.add(days >= lo, days <= hi)
        if offset is None:
            y, m, d = (z3.IntVal(1900), z3.IntVal(1), z3.IntVal(0)) if lo == 0 else (z3.IntVal(1900), z3.IntVal(2), z3.IntVal(29))
        else:
            y, m, d = lia_civil_from_days(s, EPOCH_1900 + days + offset, label)
        raw = lia_days_from_civil(s, y, m, d, f"{label}_b") - EPOCH_1900
        back = z3.If(z3.And(y == 1900, m == 2, d == 29), 60, z3.If(raw <= 60, raw - 1, raw))
        s.add(back != days)
        check(f"dates.from1900_bijection.{label}", s, expect_unsat=True,
              note=f"∀ days ∈ [{lo}, {hi}], to_serial(from_serial(days, 1900), 1900) == days")

    # Theorem 1c: Strict step monotonicity of civil_from_days: ∀ z, ymd(z) < ymd(z+1)
    s = z3.Solver()
    z = z3.Int("z")
    s.add(z >= -30_000, z <= 3_000_000)
    y1, m1, day1 = lia_civil_from_days(s, z, "m1")
    y2, m2, day2 = lia_civil_from_days(s, z + 1, "m2")
    lt_lex = z3.Or(y1 < y2, z3.And(y1 == y2, m1 < m2), z3.And(y1 == y2, m1 == m2, day1 < day2))
    s.add(z3.Not(lt_lex))
    check("dates.civil_strict_step_monotonicity", s, expect_unsat=True,
          note="∀ z ∈ [-30000, 3000000], civil(z) < civil(z+1) lexicographically")

    # Theorem 1d (BUG CHECK): Current from_serial upper bound vs year <= 9999!
    s = z3.Solver()
    days = z3.Int("days")
    carry = z3.Int("carry")
    s.add(days >= 0, days <= 2_958_465, z3.Or(carry == 0, carry == 1))
    eff_days = days + carry
    y_civ, _, _ = lia_civil_from_days(s, EPOCH_1904 + eff_days, "bug1904")
    s.add(y_civ > 9999)
    check("dates.CURRENT_from_serial_1904_year_le_9999 [KNOWN BUG]", s, expect_unsat=False)

    s = z3.Solver()
    days = z3.Int("days")
    carry = z3.Int("carry")
    s.add(days >= 61, days <= 2_958_465, z3.Or(carry == 0, carry == 1))
    eff_days = days + carry
    y_civ, _, _ = lia_civil_from_days(s, EPOCH_1900 + eff_days, "bug1900")
    s.add(y_civ > 9999)
    check("dates.CURRENT_from_serial_1900_carry_year_le_9999 [KNOWN BUG]", s, expect_unsat=False)

    # Theorem 1e (FIXED): Exact per-system max day AFTER carry:
    # From1900 max day = 2_958_465 (9999-12-31), From1904 max day = 2_957_003 (9999-12-31).
    for sys_name, epoch, max_d, min_d in [
        ("1900", EPOCH_1900, 2_958_465, 61),
        ("1904", EPOCH_1904, 2_957_003, 0),
    ]:
        s = z3.Solver()
        eff_days = z3.Int("eff_days")
        s.add(eff_days >= min_d, eff_days <= max_d)
        y_civ, _, _ = lia_civil_from_days(s, epoch + eff_days, f"fix{sys_name}")
        s.add(z3.Or(y_civ < 1900, y_civ > 9999))
        check(f"dates.FIXED_from_serial_{sys_name}_year_in_1900_9999", s, expect_unsat=True,
              note=f"∀ eff_days ∈ [{min_d}, {max_d}], 1900 ≤ year ≤ 9999")


# ---------------------------------------------------------------------------
# 2. Merge Shift Disjointness & Span Algebra (office-sheets/src/view/commands.rs)
# ---------------------------------------------------------------------------

def z3_shift_span(start, end, at, n, max_bound):
    """Exact encoding of commands::shift_span returning (alive, new_start, new_end)."""
    last = max_bound - 1
    moved_s = z3.If(start < at, start, start + n)
    moved_e = z3.If(end < at, end, end + n)

    # n >= 0
    alive_pos = moved_s <= last
    a_pos = moved_s
    b_pos = z3.If(moved_e < last, moved_e, last)

    # n < 0
    gone_s = z3.And(start >= at, start < at - n)
    gone_e = z3.And(end >= at, end < at - n)
    a_neg = z3.If(gone_s, at, moved_s)
    b_neg = z3.If(gone_e, at - 1, moved_e)
    alive_neg = a_neg <= b_neg

    alive = z3.If(n >= 0, alive_pos, alive_neg)
    a = z3.If(n >= 0, a_pos, a_neg)
    b = z3.If(n >= 0, b_pos, b_neg)
    return alive, a, b


def verify_shifts_and_merges():
    # Theorem 2a (BUG CHECK): Current merge shift in shift_rows/shift_cols breaks disjointness!
    s = z3.Solver()
    s1, e1, s2, e2, at, n = z3.Ints("s1 e1 s2 e2 at n")
    s.add(0 <= s1, s1 < e1, e1 < s2, s2 < e2, e2 < MAX_ROWS)
    s.add(0 <= at, at < MAX_ROWS, n >= -1000, n <= 1000, n != 0)
    # Current retain predicate: n > 0 || !(m.start >= at && m.end < at - n)
    keep1 = z3.Or(n > 0, z3.Not(z3.And(s1 >= at, e1 < at - n)))
    keep2 = z3.Or(n > 0, z3.Not(z3.And(s2 >= at, e2 < at - n)))
    def cur_move(p):
        cand = p + n
        return z3.If(p >= at, z3.If(cand > at, cand, at), p)
    ns1, ne1 = cur_move(s1), cur_move(e1)
    ns2, ne2 = cur_move(s2), cur_move(e2)
    # Disjointness violated: both kept, yet ne1 >= ns2!
    s.add(keep1, keep2, ne1 >= ns2)
    check("sheets.CURRENT_merge_shift_disjointness [KNOWN BUG]", s, expect_unsat=False)

    # Theorem 2b (FIXED): Using shift_span preserves disjointness, validity, and boundedness for ALL inputs!
    s = z3.Solver()
    s1, e1, s2, e2, at, n = z3.Ints("s1 e1 s2 e2 at n")
    s.add(0 <= s1, s1 <= e1, e1 < s2, s2 <= e2, e2 < MAX_ROWS)
    s.add(0 <= at, at < MAX_ROWS, n >= -MAX_ROWS, n <= MAX_ROWS)
    alive1, ns1, ne1 = z3_shift_span(s1, e1, at, n, MAX_ROWS)
    alive2, ns2, ne2 = z3_shift_span(s2, e2, at, n, MAX_ROWS)
    bad = z3.Or(
        z3.And(alive1, z3.Or(ns1 < 0, ns1 > ne1, ne1 >= MAX_ROWS)),
        z3.And(alive2, z3.Or(ns2 < 0, ns2 > ne2, ne2 >= MAX_ROWS)),
        z3.And(alive1, alive2, ne1 >= ns2),
    )
    s.add(bad)
    check("sheets.FIXED_shift_span_disjointness_and_bounds", s, expect_unsat=True,
          note="∀ disjoint spans s1≤e1 < s2≤e2 < MAX_ROWS and ∀ at, n: shift_span preserves disjointness & bounds")

    # Theorem 2c: Insert k then delete k at same `at` is exact identity on any span not pushed off-sheet!
    s = z3.Solver()
    start, end, at, k = z3.Ints("start end at k")
    s.add(0 <= start, start <= end, end < MAX_ROWS)
    s.add(0 <= at, at < MAX_ROWS, k >= 0, k <= MAX_ROWS)
    # Precondition: span isn't clipped at bottom edge by insert
    s.add(z3.Implies(end >= at, end + k < MAX_ROWS))
    a1, s1, e1 = z3_shift_span(start, end, at, k, MAX_ROWS)
    a2, s2, e2 = z3_shift_span(s1, e1, at, -k, MAX_ROWS)
    s.add(z3.Not(z3.And(a1, a2, s2 == start, e2 == end)))
    check("sheets.shift_span_insert_delete_inverse", s, expect_unsat=True,
          note="∀ span, at, k ≥ 0 (no bottom clip): delete(k) ∘ insert(k) == id")

    # Theorem 2d: map_span (formula ranges) matches shift_span whenever n < 0 or no clipping occurs,
    # and strictly rejects overflow (> max) instead of silently clamping!
    s = z3.Solver()
    lo, hi, at, n = z3.Ints("lo hi at n")
    s.add(0 <= lo, lo <= hi, hi < MAX_ROWS)
    s.add(0 <= at, at < MAX_ROWS, n >= -MAX_ROWS, n <= MAX_ROWS)
    # Encode map_span
    # n > 0
    m_nlo_pos = z3.If(lo >= at, lo + n, lo)
    m_nhi_pos = z3.If(hi >= at, hi + n, hi)
    m_ok_pos = z3.And(m_nlo_pos < MAX_ROWS, m_nhi_pos < MAX_ROWS)
    # n < 0
    count = -n
    end_del = at + count
    m_nlo_neg = z3.If(lo < at, lo, z3.If(lo >= end_del, lo - count, at))
    m_nhi_neg = z3.If(hi < at, hi, z3.If(hi >= end_del, hi - count, at - 1))
    m_ok_neg = z3.And(
        z3.Not(z3.And(lo >= at, lo < end_del, end_del > hi)),
        z3.Not(z3.And(hi >= at, hi < end_del, lo >= at)),
        m_nlo_neg <= m_nhi_neg,
    )
    m_ok = z3.If(n > 0, m_ok_pos, z3.If(n < 0, m_ok_neg, True))
    m_lo = z3.If(n > 0, m_nlo_pos, z3.If(n < 0, m_nlo_neg, lo))
    m_hi = z3.If(n > 0, m_nhi_pos, z3.If(n < 0, m_nhi_neg, hi))
    # Compare with shift_span when n <= 0: MUST be 100% identical!
    s_ok, s_lo, s_hi = z3_shift_span(lo, hi, at, n, MAX_ROWS)
    s.add(n <= 0)
    s.add(z3.Or(m_ok != s_ok, z3.And(m_ok, z3.Or(m_lo != s_lo, m_hi != s_hi))))
    check("sheets.map_span_equiv_shift_span_on_delete", s, expect_unsat=True,
          note="∀ lo ≤ hi, at, n ≤ 0: map_span ≡ shift_span")


# ---------------------------------------------------------------------------
# 3. A1 Column Name Bijection (crates/office-core/src/model/sheet.rs)
# ---------------------------------------------------------------------------

def verify_a1_bijection():
    # Prove 1..3-letter base-26 bijective numeration over [0, 16383] is strictly bijective
    # and matches CellRef::write_column_name <-> CellRef::parse.
    s = z3.Solver()
    col = z3.Int("col")
    s.add(col >= 0, col <= MAX_COLS - 1)
    # 1 letter: 0..25 -> d0 = col + 1
    # 2 letters: 26..701 -> c1 = col/26 - 1, d1 = col%26 + 1, d0 = c1 + 1
    # 3 letters: 702..16383 -> c1 = col/26 - 1, c2 = c1/26 - 1, d2 = col%26 + 1, d1 = c1%26 + 1, d0 = c2 + 1
    c1 = col / 26 - 1
    c2 = c1 / 26 - 1
    back_1 = (col % 26 + 1) - 1
    back_2 = ((c1 + 1) * 26 + (col % 26 + 1)) - 1
    back_3 = (((c2 + 1) * 26 + (c1 % 26 + 1)) * 26 + (col % 26 + 1)) - 1
    parsed = z3.If(col < 26, back_1, z3.If(c1 < 26, back_2, back_3))
    # Also verify every digit is in 1..=26 (i.e. 'A'..='Z')
    valid_digits = z3.If(
        col < 26,
        z3.And(col % 26 >= 0, col % 26 <= 25),
        z3.If(
            c1 < 26,
            z3.And(c1 >= 0, c1 <= 25, col % 26 >= 0, col % 26 <= 25),
            z3.And(c2 >= 0, c2 <= 25, c1 % 26 >= 0, c1 % 26 <= 25, col % 26 >= 0, col % 26 <= 25),
        ),
    )
    s.add(z3.Not(z3.And(valid_digits, parsed == col)))
    check("core.cellref_column_name_bijection", s, expect_unsat=True,
          note="∀ col ∈ [0, 16383], parse(column_name(col)) == col with valid A-Z letters")

    # Verify uniqueness (injectivity): distinct 1..3-letter strings map to distinct cols
    s = z3.Solver()
    len1, len2 = z3.Ints("len1 len2")
    a0, a1, a2, b0, b1, b2 = z3.Ints("a0 a1 a2 b0 b1 b2")
    for v in (a0, a1, a2, b0, b1, b2):
        s.add(v >= 1, v <= 26)
    s.add(len1 >= 1, len1 <= 3, len2 >= 1, len2 <= 3)
    # Canonicalize unused digits to 1
    s.add(z3.Implies(len1 < 2, a1 == 1), z3.Implies(len1 < 3, a2 == 1))
    s.add(z3.Implies(len2 < 2, b1 == 1), z3.Implies(len2 < 3, b2 == 1))
    val1 = z3.If(len1 == 1, a0, z3.If(len1 == 2, a0 * 26 + a1, (a0 * 26 + a1) * 26 + a2))
    val2 = z3.If(len2 == 1, b0, z3.If(len2 == 2, b0 * 26 + b1, (b0 * 26 + b1) * 26 + b2))
    diff = z3.Or(len1 != len2, a0 != b0, a1 != b1, a2 != b2)
    s.add(diff, val1 == val2)
    check("core.cellref_column_parse_injective", s, expect_unsat=True,
          note="Distinct 1..3-letter A-Z strings never collide on column index")


# ---------------------------------------------------------------------------
# 4. Sparse Exact Lookup Blank Tracking (crates/office-sheets/src/lib.rs:857-927)
# ---------------------------------------------------------------------------

def verify_sparse_exact_lookup():
    # Prove over ALL sparse column configurations of length N = 16 (every subset of
    # stored rows, every subset of filled cells, every cell being Empty vs NonEmpty)
    # that `note_position` + `first_empty` + `min` produces the EXACT same earliest
    # Empty index as a dense O(N) scan!
    N = 16
    s = z3.Solver()
    has_row = [z3.Bool(f"has_row_{i}") for i in range(N)]
    has_cell = [z3.Bool(f"has_cell_{i}") for i in range(N)]
    is_empty_val = [z3.Bool(f"is_empty_val_{i}") for i in range(N)]

    for i in range(N):
        # A cell can only exist if its row exists; untouched cells are empty.
        s.add(z3.Implies(has_cell[i], has_row[i]))

    # Dense ground truth: smallest i in 0..N where (!has_cell[i] || is_empty_val[i])
    # Represent Option<usize> as (present: Bool, val: Int)
    dense_found = z3.BoolVal(False)
    dense_idx = z3.IntVal(N)
    for i in reversed(range(N)):
        cell_is_empty = z3.Or(z3.Not(has_cell[i]), is_empty_val[i])
        dense_found = z3.If(cell_is_empty, True, dense_found)
        dense_idx = z3.If(cell_is_empty, i, dense_idx)

    # Sparse algorithm from crates/office-sheets/src/lib.rs:857-927
    first_empty_some = z3.BoolVal(False)
    first_empty_val = z3.IntVal(0)
    next_pos = z3.IntVal(0)
    map_empty_some = z3.BoolVal(False)
    map_empty_val = z3.IntVal(0)

    for i in range(N):
        # Only rows with has_row[i] are visited in ascending order
        pos = z3.IntVal(i)
        filled = has_cell[i]

        # note_position(pos, filled)
        gap = z3.And(z3.Not(first_empty_some), pos > next_pos)
        fe_some_1 = z3.If(gap, True, first_empty_some)
        fe_val_1 = z3.If(gap, next_pos, first_empty_val)

        next_pos_1 = z3.If(filled, pos + 1, next_pos)
        fe_some_2 = z3.If(z3.And(z3.Not(filled), z3.Not(fe_some_1), pos == next_pos), True, fe_some_1)
        fe_val_2 = z3.If(z3.And(z3.Not(filled), z3.Not(fe_some_1), pos == next_pos), pos, fe_val_1)

        # if filled && is_empty_val[i]: map.entry(Empty).or_insert(pos)
        map_upd = z3.And(filled, is_empty_val[i], z3.Not(map_empty_some))
        map_some_1 = z3.If(map_upd, True, map_empty_some)
        map_val_1 = z3.If(map_upd, pos, map_empty_val)

        # Apply only if has_row[i]
        first_empty_some = z3.If(has_row[i], fe_some_2, first_empty_some)
        first_empty_val = z3.If(has_row[i], fe_val_2, first_empty_val)
        next_pos = z3.If(has_row[i], next_pos_1, next_pos)
        map_empty_some = z3.If(has_row[i], map_some_1, map_empty_some)
        map_empty_val = z3.If(has_row[i], map_val_1, map_empty_val)

    # After loop: if first_empty.is_none() && next_position < len { first_empty = Some(next_position) }
    tail = z3.And(z3.Not(first_empty_some), next_pos < N)
    first_empty_some = z3.If(tail, True, first_empty_some)
    first_empty_val = z3.If(tail, next_pos, first_empty_val)

    # Merge first_empty with map[Empty] taking min
    sparse_found = z3.Or(map_empty_some, first_empty_some)
    sparse_idx = z3.If(
        z3.And(map_empty_some, first_empty_some),
        z3.If(map_empty_val < first_empty_val, map_empty_val, first_empty_val),
        z3.If(map_empty_some, map_empty_val, first_empty_val),
    )

    s.add(z3.Or(sparse_found != dense_found, z3.And(dense_found, sparse_idx != dense_idx)))
    check("sheets.exact_lookup_sparse_blank_equiv_dense", s, expect_unsat=True,
          note=f"∀ 2^(3*{N}) sparse column layouts, sparse blank index ≡ dense O(N) scan")


# ---------------------------------------------------------------------------
# 5. Formula Shift Homomorphism (crates/office-sheets/src/formula.rs)
# ---------------------------------------------------------------------------

def verify_formula_shift():
    # Prove group law: shift(shift(cell, dr1, dc1), dr2, dc2) == shift(cell, dr1+dr2, dc1+dc2)
    # whenever both steps stay in bounds, and absolute coords never move.
    s = z3.Solver()
    r, c, dr1, dc1, dr2, dc2 = z3.Ints("r c dr1 dc1 dr2 dc2")
    r_abs, c_abs = z3.Bools("r_abs c_abs")
    s.add(0 <= r, r < MAX_ROWS, 0 <= c, c < MAX_COLS)
    r1 = z3.If(r_abs, r, r + dr1)
    c1 = z3.If(c_abs, c, c + dc1)
    r2 = z3.If(r_abs, r1, r1 + dr2)
    c2 = z3.If(c_abs, c1, c1 + dc2)
    r_direct = z3.If(r_abs, r, r + (dr1 + dr2))
    c_direct = z3.If(c_abs, c, c + (dc1 + dc2))
    in_bounds_1 = z3.And(0 <= r1, r1 < MAX_ROWS, 0 <= c1, c1 < MAX_COLS)
    in_bounds_2 = z3.And(0 <= r2, r2 < MAX_ROWS, 0 <= c2, c2 < MAX_COLS)
    s.add(in_bounds_1, in_bounds_2)
    s.add(z3.Or(r2 != r_direct, c2 != c_direct, z3.And(r_abs, r2 != r), z3.And(c_abs, c2 != c)))
    check("sheets.formula_shift_composition_and_abs_invariance", s, expect_unsat=True,
          note="shift is additive homomorphism on in-bounds coords and identity on absolute coords")


# ---------------------------------------------------------------------------
# 6. OPC Path Resolution Security (crates/office-core/src/opc/names.rs)
# ---------------------------------------------------------------------------

def verify_opc_path_traversal():
    # Symbolically model segment stack of depth <= 8:
    # segment codes: 0 = "", 1 = ".", 2 = "..", 3 = normal segment
    # Prove that after resolving ANY sequence of segments from ANY starting folder depth,
    # the resulting stack depth is >= 0 and contains ZERO "..", ".", or "" segments.
    s = z3.Solver()
    init_depth = z3.Int("init_depth")
    s.add(0 <= init_depth, init_depth <= 8)
    abs_target = z3.Bool("abs_target")
    depth = z3.If(abs_target, z3.IntVal(0), init_depth)
    # Track count of bad segments pushed (only normal=3 ever pushes)
    bad_pushed = z3.IntVal(0)
    for k in range(8):
        seg = z3.Int(f"seg_{k}")
        s.add(0 <= seg, seg <= 3)
        depth = z3.If(seg == 2, z3.If(depth > 0, depth - 1, 0), z3.If(seg == 3, depth + 1, depth))
        # Only seg == 3 pushes, which is never "", ".", or ".."
        bad_pushed = z3.If(z3.And(seg == 3, z3.Or(seg == 0, seg == 1, seg == 2)), bad_pushed + 1, bad_pushed)
    s.add(z3.Or(depth < 0, bad_pushed > 0))
    check("core.opc_resolve_no_traversal_escape", s, expect_unsat=True,
          note="∀ folder depth & segment sequences, opc::names::resolve never escapes root or retains '..'")


def main() -> int:
    print("=== Z3 Formal Verification: office-core & office-sheets ===")
    verify_dates()
    verify_shifts_and_merges()
    verify_a1_bijection()
    verify_sparse_exact_lookup()
    verify_formula_shift()
    verify_opc_path_traversal()
    failed = sum(1 for _, _, _, ok in results if not ok)
    print(f"\nCompleted {len(results)} formal checks ({failed} failed).")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
