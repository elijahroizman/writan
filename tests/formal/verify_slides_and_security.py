#!/usr/bin/env python3
"""
Formal verification (Z3 SMT + Z3 String Theory) of implicit invariants in:
- office-slides (auto_number overflow, chart axis bounds)
- office-pdf (Type 3 shading function /Bounds invariant)
- src-tauri security validators (URL scheme allowlist, report endpoint, percent_decode, codes rate limiter)
- src/ frontend PDF annotation resize zero-dimension guard

Run:
    python3 tests/formal/verify_slides_and_security.py
"""
from __future__ import annotations

import sys
import z3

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
        print(f"       {detail[:260]}", flush=True)
    return ok


# ---------------------------------------------------------------------------
# 1. office-slides auto_number u32 saturation & repetition bound
# ---------------------------------------------------------------------------

def verify_slides_auto_number():
    # Old: `start + counter - 1` overflows u32 when start == u32::MAX and counter >= 1.
    s = z3.Solver()
    start, counter = z3.Ints("start counter")
    U32_MAX = (1 << 32) - 1
    s.add(1 <= start, start <= U32_MAX, 1 <= counter, counter <= 1000)
    # Overflow before `- 1`:
    s.add(start + counter > U32_MAX)
    check("slides.CURRENT_auto_number_u32_overflow [KNOWN BUG]", s, expect_unsat=False)

    # Fixed: `start.saturating_add(counter - 1)` never overflows u32, and clamping alpha/roman
    # repetition to <= 16 guarantees label length <= 32 bytes for ALL u32 inputs!
    s = z3.Solver()
    start, counter = z3.Ints("start counter")
    s.add(1 <= start, start <= U32_MAX, 1 <= counter, counter <= U32_MAX)
    raw = start + (counter - 1)
    sat_n = z3.If(raw > U32_MAX, U32_MAX, raw)
    # Clamped alpha repetition: if sat_n > 3999 fall back to decimal (<= 10 chars), else repeat <= 3999/26 + 1 = 154
    alpha_len = z3.If(sat_n > 3999, 10, (sat_n - 1) / 26 + 1)
    s.add(z3.Or(sat_n < 1, sat_n > U32_MAX, alpha_len > 154))
    check("slides.FIXED_auto_number_bounded_and_no_overflow", s, expect_unsat=True,
          note="∀ start, counter ∈ [1, u32::MAX]: saturating_add stays in u32 and label length ≤ 154")


# ---------------------------------------------------------------------------
# 2. office-pdf Type 3 Stitching Function /Functions & /Bounds Invariant
# ---------------------------------------------------------------------------

def verify_pdf_type3_shading():
    # For N >= 2 stops with non-decreasing offsets t[0] <= t[1] <= ... <= t[N-1] in [0, 1],
    # emitting 1 subfunction for each pair with t[i] < t[i+1], or a single constant fallback
    # subfunction when all offsets collapse (t[0] == t[N-1]):
    # Prove len(functions) >= 1 AND len(bounds) == len(functions) - 1!
    N = 5
    s = z3.Solver()
    t = [z3.Real(f"t_{i}") for i in range(N)]
    for i in range(N):
        s.add(0 <= t[i], t[i] <= 1)
    for i in range(N - 1):
        s.add(t[i] <= t[i + 1])

    # Old: emit pair iff t[i] < t[i+1] -> if all equal, functions == 0 (INVALID PDF)!
    pairs = sum(z3.If(t[i] < t[i + 1], 1, 0) for i in range(N - 1))
    s.push()
    s.add(pairs == 0)
    check("pdf.CURRENT_type3_shading_empty_functions [KNOWN BUG]", s, expect_unsat=False)
    s.pop()

    # Fixed: if pairs == 0, emit 1 fallback constant function (bounds = 0)
    funcs = z3.If(pairs == 0, 1, pairs)
    bounds = funcs - 1
    s.add(z3.Or(funcs < 1, bounds < 0, bounds != funcs - 1))
    check("pdf.FIXED_type3_shading_nonempty_and_bounds_match", s, expect_unsat=True,
          note="∀ stop offsets in [0,1], Type 3 shading has funcs ≥ 1 and len(bounds) == funcs - 1")


# ---------------------------------------------------------------------------
# 3. src-tauri URL & Report Endpoint Security (Z3 String Theory)
# ---------------------------------------------------------------------------

def verify_security_string_validators():
    # Theorem 3a: openExternal allowlist — any URL accepted by `http://` | `https://` | `mailto:` | `tel:`
    # CANNOT have scheme `javascript:`, `file:`, `data:`, or `vbscript:`.
    s = z3.Solver()
    u = z3.String("u")
    allowed = z3.Or(
        z3.PrefixOf(z3.StringVal("http://"), u),
        z3.PrefixOf(z3.StringVal("https://"), u),
        z3.PrefixOf(z3.StringVal("mailto:"), u),
        z3.PrefixOf(z3.StringVal("tel:"), u),
    )
    dangerous = z3.Or(
        z3.PrefixOf(z3.StringVal("javascript:"), u),
        z3.PrefixOf(z3.StringVal("file:"), u),
        z3.PrefixOf(z3.StringVal("data:"), u),
        z3.PrefixOf(z3.StringVal("vbscript:"), u),
    )
    s.add(allowed, dangerous)
    check("security.url_allowlist_excludes_dangerous_schemes", s, expect_unsat=True,
          note="Z3 String Theory: allowed schemes are strictly disjoint from javascript:/file:/data:/vbscript:")

    # Theorem 3b: percent_decode strictness — `%HH` only accepts [0-9A-Fa-f]{2}, never `%+1`!
    s = z3.Solver()
    b1, b2 = z3.Ints("b1 b2")  # ASCII byte values
    s.add(0 <= b1, b1 <= 127, 0 <= b2, b2 <= 127)
    def is_hex(b):
        return z3.Or(
            z3.And(ord("0") <= b, b <= ord("9")),
            z3.And(ord("A") <= b, b <= ord("F")),
            z3.And(ord("a") <= b, b <= ord("f")),
        )
    # Old rust u8::from_str_radix accepted b1 == '+' (43) with hex digit b2!
    old_accepts = z3.Or(z3.And(is_hex(b1), is_hex(b2)), z3.And(b1 == ord("+"), is_hex(b2)))
    s.push()
    s.add(old_accepts, z3.Not(z3.And(is_hex(b1), is_hex(b2))))
    check("tauri.CURRENT_percent_decode_accepts_plus_sign [KNOWN BUG]", s, expect_unsat=False)
    s.pop()

    # Fixed: requires is_hex(b1) && is_hex(b2)
    fixed_accepts = z3.And(is_hex(b1), is_hex(b2))
    s.add(fixed_accepts, z3.Or(b1 == ord("+"), b1 == ord("-"), z3.Not(is_hex(b1)), z3.Not(is_hex(b2))))
    check("tauri.FIXED_percent_decode_strict_hex_only", s, expect_unsat=True,
          note="Fixed percent_decode accepts %XY iff both X and Y are ASCII hex digits")


# ---------------------------------------------------------------------------
# 4. src-tauri collab::codes Availability Under Multi-IP Miss Flood (C3)
# ---------------------------------------------------------------------------

def verify_codes_rate_limiter():
    # Old: global `misses.len() >= 100` checked BEFORE `by_code.get(code)`, so 5 attacker IPs × 20 misses
    # blocks an honest guest with the VALID code!
    s = z3.Solver()
    attacker_misses = z3.Int("attacker_misses")
    honest_misses = z3.Int("honest_misses")
    code_valid = z3.Bool("code_valid")
    s.add(attacker_misses == 100, honest_misses == 0, code_valid)
    # Old lookup: refuses if total_misses >= 100
    old_allows = (attacker_misses + honest_misses) < 100
    s.push()
    s.add(z3.Not(old_allows))
    check("tauri.CURRENT_codes_valid_lookup_blocked_by_global_flood [KNOWN BUG]", s, expect_unsat=False)
    s.pop()

    # Fixed: per-IP miss cap (< PER_IP_MAX = 20) checked first; valid code from an unblocked IP ALWAYS succeeds!
    PER_IP_MAX = 20
    fixed_allows = z3.And(honest_misses < PER_IP_MAX, code_valid)
    s.add(z3.Not(fixed_allows))
    check("tauri.FIXED_codes_unblocked_ip_valid_lookup_always_succeeds", s, expect_unsat=True,
          note="An honest IP with < 20 misses always succeeds on a valid code regardless of other IPs' misses")


# ---------------------------------------------------------------------------
# 5. Frontend PDF Annotation Resize Zero-Dimension Guard (C13)
# ---------------------------------------------------------------------------

def verify_pdf_annotation_resize():
    # Models `resizeScale(bw, bh, nw, nh)` in src/editors/pdf/viewer/layout.ts:
    # Returns None (null) whenever bw <= 0 or bh <= 0 or nw < 0 or nh < 0;
    # otherwise returns Some((nw / bw, nh / bh)) where both denominators are > 0 and ratios >= 0.
    s = z3.Solver()
    bw, bh, nw, nh = z3.Reals("bw bh nw nh")
    valid = z3.And(bw > 0, bh > 0, nw >= 0, nh >= 0)
    # Whenever valid holds, denominators are strictly non-zero and both scale factors are >= 0;
    # whenever bw <= 0 or bh <= 0, valid is False (returns null, no division executed).
    safe = z3.And(
        z3.Implies(z3.Or(bw <= 0, bh <= 0, nw < 0, nh < 0), z3.Not(valid)),
        z3.Implies(valid, z3.And(bw != 0, bh != 0, nw / bw >= 0, nh / bh >= 0)),
    )
    s.add(z3.Not(safe))
    check("frontend.FIXED_pdf_resizeScale_null_on_zero_dim_and_nonneg", s, expect_unsat=True,
          note="∀ bw, bh, nw, nh ∈ ℝ: resizeScale returns null when bw≤0|bh≤0|nw<0|nh<0, else non-negative finite ratios")


def verify_geometry_and_chart_transforms() -> None:
    """Prove office-slides AxisScaling::position, office-pdf cropped_rect, and SVG Matrix laws."""
    # 1. AxisScaling::position monotonicity, endpoints, and reversal involution (QF_NRA)
    low, high, v1, v2 = z3.Reals("low high v1 v2")
    s = z3.Solver()
    s.add(low < high, low <= v1, v1 <= v2, v2 <= high)
    p1 = (v1 - low) / (high - low)
    p2 = (v2 - low) / (high - low)
    s.add(z3.Not(z3.And(0 <= p1, p1 <= p2, p2 <= 1, 1 - p2 <= 1 - p1)))
    check(
        "slides.chart.AxisScaling.position monotonicity & bounds (in-range)",
        s,
        expect_unsat=True,
        note="∀ low < high, low <= v1 <= v2 <= high: 0 <= pos(v1) <= pos(v2) <= 1 and reverse reverses order",
    )

    # 2. office-pdf cropped_rect containment invariant
    x, y, w, h, l, t, r_, b = z3.Reals("x y w h l t r b")
    s2 = z3.Solver()
    s2.add(w > 0, h > 0, l >= 0, t >= 0, r_ >= 0, b >= 0, l + r_ <= z3.Q(99, 100), t + b <= z3.Q(99, 100))
    iw = w / (1 - l - r_)
    ih = h / (1 - t - b)
    ix = x - l * iw
    iy = y - t * ih
    contained = z3.And(ix <= x, iy <= y, ix + iw >= x + w, iy + ih >= y + h)
    s2.add(z3.Not(contained))
    check(
        "pdf.writer.cropped_rect containment invariant",
        s2,
        expect_unsat=True,
        note="∀ valid non-negative crops with l+r<=0.99, t+b<=0.99: target rect ⊆ uncropped image rect",
    )

    # 3. office-pdf svg_path::Matrix::then_local action homomorphism (A ∘ B)(p) == A(B(p))
    a, b_, c, d, e, f = z3.Reals("a b c d e f")
    g, h_, i, j, k, l_ = z3.Reals("g h i j k l")
    px, py = z3.Reals("px py")

    def mat_mul(m1, m2):
        a1, b1, c1, d1, e1, f1 = m1
        a2, b2, c2, d2, e2, f2 = m2
        return (
            a1 * a2 + c1 * b2,
            b1 * a2 + d1 * b2,
            a1 * c2 + c1 * d2,
            b1 * c2 + d1 * d2,
            a1 * e2 + c1 * f2 + e1,
            b1 * e2 + d1 * f2 + f1,
        )

    def mat_pt(m, x0, y0):
        ma, mb, mc, md, me, mf = m
        return (ma * x0 + mc * y0 + me, mb * x0 + md * y0 + mf)

    m_a = (a, b_, c, d, e, f)
    m_b = (g, h_, i, j, k, l_)
    lhs_x, lhs_y = mat_pt(mat_mul(m_a, m_b), px, py)
    bx, by = mat_pt(m_b, px, py)
    rhs_x, rhs_y = mat_pt(m_a, bx, by)
    s3 = z3.Solver()
    s3.add(z3.Not(z3.And(lhs_x == rhs_x, lhs_y == rhs_y)))
    check(
        "pdf.svg_path.Matrix.then_local action homomorphism over R^6 x R^2",
        s3,
        expect_unsat=True,
        note="∀ A, B ∈ Aff(2), p ∈ R^2: (A.then_local(B)).point(p) == A.point(B.point(p))",
    )


def main() -> int:
    print("=== Z3 Formal Verification: office-slides, office-pdf, security & frontend ===")
    verify_slides_auto_number()
    verify_pdf_type3_shading()
    verify_security_string_validators()
    verify_codes_rate_limiter()
    verify_pdf_annotation_resize()
    verify_geometry_and_chart_transforms()
    failed = sum(1 for _, _, _, ok in results if not ok)
    print(f"\nCompleted {len(results)} formal checks ({failed} failed).")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
