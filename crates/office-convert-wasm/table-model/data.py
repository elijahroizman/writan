"""Training pages: real ones, the same tables with other borders, and pages put together from several."""

import random

import numpy as np
import torch
from torch.utils.data import IterableDataset


def mids(b, ax):
    """Boundaries between rows (ax 1) or columns (ax 0), from their boxes."""
    lo, hi = b[:, ax], b[:, ax + 2]
    m = (hi[:-1] + lo[1:]) / 2
    return np.concatenate([[lo[0] - 2], m, [hi[-1] + 2]])


def redraw(y, t, rows, cols, r):
    """Borders in one of the styles documents use, around the table's real cells."""
    ys, xs = mids(rows, 1), mids(cols, 0)
    if len(ys) < 2 or len(xs) < 2 or (np.diff(ys) <= 0).any() or (np.diff(xs) <= 0).any():
        return None
    nr, nc = len(ys) - 1, len(xs) - 1
    H = np.zeros((nr + 1, nc), bool)
    V = np.zeros((nr, nc + 1), bool)
    head = 1
    m = y[y[:, 4] == t]
    top = m[m[:, 0] == 0]
    if len(top):
        head = int(max(1, min(nr - 1 if nr > 1 else 1, top[:, 2].max() if (top[:, 3] > 1).sum() == 0 else 2)))
    s = r.random()
    if s < 0.30:
        H[:] = True
        V[:] = True
    elif s < 0.38:
        H[:] = True
    elif s < 0.62:
        H[[0, head, nr]] = True
    elif s < 0.70:
        H[[0, head, nr]] = True
        V[:] = True
    elif s < 0.76:
        V[:, 1:-1] = True
        H[head] = True
    elif s < 0.84:
        H[:] = True
        V[:] = True
        V[head:, :] = r.random() < 0.5
        H[head + 1 : nr] = False
    elif s < 0.90:
        H[head :: r.choice([1, 2, 2, 3, 5])] = True
        H[0] = True
    elif s < 0.95:
        H[0] = H[nr] = True
        V[:, [0, nc]] = True
    if r.random() < 0.25:
        V[:, [0, nc]] = False
    # No lines through merged cells.
    for a, b, h, w in {tuple(q) for q in m[:, :4].tolist()}:
        H[a + 1 : a + h, b : b + w] = False
        V[a : a + h, b + 1 : b + w] = False
        if w > 1 and a < head and s < 0.9 and r.random() < 0.7:
            H[min(nr, a + h), b : b + w] = True
    out = []
    split = r.random() < 0.45
    for i in range(nr + 1):
        j = 0
        while j < nc:
            if not H[i, j]:
                j += 1
                continue
            k = j + 1
            while not split and k < nc and H[i, k]:
                k += 1
            out.append((xs[j], ys[i], xs[k], ys[i] + 0.6))
            j = k
    for j in range(nc + 1):
        i = 0
        while i < nr:
            if not V[i, j]:
                i += 1
                continue
            k = i + 1
            while not split and k < nr and V[k, j]:
                k += 1
            out.append((xs[j], ys[i], xs[j] + 0.6, ys[k]))
            i = k
    return np.array(out, "f4").reshape(-1, 4)


def touching(l, b, m=4):
    return (l[:, 0] < b[2] + m) & (l[:, 2] > b[0] - m) & (l[:, 1] < b[3] + m) & (l[:, 3] > b[1] - m)


def extent(b):
    return np.array([b[:, 0].min(), b[:, 1].min(), b[:, 2].max(), b[:, 3].max()])


def sample(P, i, r, plain=False):
    k, _, size, box, ch, y, ln, tabs = P[i]
    box = box.copy()
    y = y.astype("i4").copy()
    ln = ln.copy()
    y[y[:, 4] < 0, :4] = 0
    for t in np.unique(y[y[:, 4] >= 0, 4]):
        m = y[:, 4] == t
        at = np.unique(y[m, 0])
        if len(at) != at[-1] + 1:
            a, e = np.searchsorted(at, y[m, 0]), np.searchsorted(at, y[m, 0] + y[m, 2])
            y[m, 0] = a
            y[m, 2] = np.maximum(1, e - a)
    if plain:
        return box, ch, y, ln
    s = r.random()
    if s < 0.55:
        for t, (rows, cols) in enumerate(tabs):
            if r.random() < 0.8:
                m = y[:, 4] == t
                if not m.any():
                    continue
                e = extent(box[m])
                new = redraw(y, t, rows, cols, r)
                if new is not None:
                    ln = np.concatenate([ln[~touching(ln, e)], new])
    if r.random() < 0.45:
        # Part of the page: the tables and some of what's around them, as a region would be.
        m = y[:, 4] >= 0
        if m.any():
            e = (
                extent(box[m])
                if r.random() < 0.5
                else extent(box[y[:, 4] == r.randrange(max(1, len(tabs)))])
                if (y[:, 4] == 0).any()
                else extent(box[m])
            )
            pad = np.array([r.choice([4, 20, 200, 900]) for _ in range(4)])
            e = e + pad * [-1, -1, 1, 1]
            c = (box[:, :2] + box[:, 2:]) / 2
            keep = (c[:, 0] > e[0]) & (c[:, 0] < e[2]) & (c[:, 1] > e[1]) & (c[:, 1] < e[3])
            # A table cut by the window isn't one to learn from.
            for t in range(len(tabs)):
                w = y[:, 4] == t
                if w.any() and keep[w].any() and not keep[w].all():
                    keep |= w
            if keep.sum() >= 6:
                box, ch, y = box[keep], ch[keep], y[keep]
                ln = ln[touching(ln, extent(box), 12)]
    return box, ch, y, ln


def crop(P, i, r):
    """One table of a page by itself."""
    box, ch, y, ln = sample(P, i, r)
    ids = [t for t in np.unique(y[:, 4]) if t >= 0]
    if not ids:
        return None
    t = r.choice(ids)
    m = y[:, 4] == t
    e = extent(box[m])
    l = ln[touching(ln, e)]
    o = e[:2]
    q = y[m].copy()
    q[:, 4] = 0
    return box[m] - np.tile(o, 2), ch[m], q, l - np.tile(o, 2)


def label(words, x, y, unit, align, r):
    """Made-up words on one line: at x, or ending or centered there."""
    n = [r.randint(1, 9) for _ in range(words)]
    step = unit * r.uniform(0.40, 0.52)
    w = (sum(n) + len(n) - 1) * step * 0.95
    at = x - w * align
    out = []
    for k in n:
        out.append((at, y, at + k * step * 0.95, y + unit))
        at += (k + 1) * step * 0.95
    d = r.random() < 0.12
    return np.array(out, "f4"), np.array([(k, 255 if d else 0, 0 if d else 255, int(255 / k) if r.random() < 0.6 else 0) for k in n], "u1")


def headings(c, r):
    """The table with other headings: several lines standing on the last one, and groups over them."""
    b, ch, y, l = c
    top = y[:, 0] == 0
    nc = int((y[:, 1] + y[:, 3]).max())
    if nc < 3 or y[:, 0].max() < 2 or (y[top, 2] > 1).any() or (y[top, 3] > 1).any():
        return c
    unit = float(np.median(b[:, 3] - b[:, 1]))
    body = ~top
    ext = []
    for k in range(nc):
        m = body & (y[:, 1] == k) & (y[:, 3] == 1)
        if not m.any():
            return c
        ext.append((b[m, 0].min(), b[m, 2].max()))
    if any(ext[k][1] > ext[k + 1][0] for k in range(nc - 1)):
        return c
    foot = b[top, 3].max()
    floor = b[body, 1].min()
    if foot > floor + 0.3 * unit:
        return c
    pitch = unit * r.uniform(1.0, 1.35)
    base = foot - unit
    al = r.choice([0, 0.5, 0.5, 1])
    stand = r.random() < 0.75
    deep = r.choice([1, 2, 2, 3, 4])
    B, C, Y, L = [], [], [], []
    grouped = r.random() < 0.6
    tier = [None] * nc
    if grouped:
        k = r.choice([0, 1, 1, 1, 2])
        while k < nc:
            n = min(nc - k, r.choice([1, 2, 2, 3, 3, 4, 6]))
            if n > 1:
                for j in range(k, k + n):
                    tier[j] = (k, n)
            k += n
        grouped = any(tier)
    lines = [0 if (k == 0 and r.random() < 0.25) else r.randint(1, deep) for k in range(nc)]
    most = max(lines + [1])
    for k in range(nc):
        room = max(3.0, (ext[k][1] - ext[k][0]) / unit)
        a = 0 if k == 0 else al
        x = ext[k][0] * (1 - a) + ext[k][1] * a
        off = 0 if stand else most - lines[k]
        for j in range(lines[k]):
            w, q = label(r.choice([1, 1, 2, 2, 3]) if room > 5 else 1, x, base - (j + off) * pitch, unit, a, r)
            B.append(w)
            C.append(q)
            Y.append(np.tile([1 if grouped and tier[k] else 0, k, 1 if not grouped or tier[k] else 2, 1, 0], (len(w), 1)))
    head = base - (most - 1) * pitch
    if grouped:
        g = head - unit * r.uniform(1.15, 1.9)
        for k, n in {t for t in tier if t}:
            x0, x1 = ext[k][0], ext[k + n - 1][1]
            for j in range(r.choice([1, 1, 1, 2])):
                w, q = label(
                    r.randint(1, 4), (x0 + x1) / 2 if r.random() < 0.8 else x0, g - j * pitch, unit, 0.5 if r.random() < 0.8 else 0, r
                )
                B.append(w)
                C.append(q)
                Y.append(np.tile([0, k, 1, n, 0], (len(w), 1)))
            if r.random() < 0.7:
                L.append((x0 - unit * 0.3, g + unit * 1.1, x1 + unit * 0.3, g + unit * 1.1 + 0.6))
        head = min(q[:, 1].min() for q in B)
    nb = np.concatenate(B)
    # Headings that would run into each other aren't ones anyone prints.
    o = np.argsort(nb[:, 0])
    for i in range(len(o)):
        for j in range(i + 1, len(o)):
            p, q = nb[o[i]], nb[o[j]]
            if q[0] > p[2] + 0.15 * unit:
                break
            if min(p[3], q[3]) - max(p[1], q[1]) > 0.25 * unit:
                return c
    y2 = y[body].copy()
    y2[:, 0] += 1 if grouped else 0
    w0, w1 = ext[0][0] - unit * 0.4, ext[-1][1] + unit * 0.4
    l = l[l[:, 1] > foot - 0.2 * unit] if len(l) else l
    if r.random() < 0.75:
        L.append((w0, head - unit * 0.35, w1, head - unit * 0.35 + 0.6))
    if r.random() < 0.75:
        L.append((w0, foot + unit * 0.15, w1, foot + unit * 0.15 + 0.6))
    out = [
        np.concatenate([nb, b[body]]),
        np.concatenate(C + [ch[body]]),
        np.concatenate(Y + [y2]).astype("i4"),
        np.concatenate([np.array(L, "f4").reshape(-1, 4), l]).astype("f4"),
    ]
    if r.random() < 0.5:
        # Its title stands over it, and isn't in it.
        w, q = label(r.randint(4, 12), w0, head - unit * r.uniform(1.6, 3), unit * r.uniform(1, 1.15), 0, r)
        t = np.zeros((len(w), 5), "i4")
        t[:, 4] = -1
        out = [np.concatenate([w, out[0]]), np.concatenate([q, out[1]]), np.concatenate([t, out[2]]), out[3]]
    m = out[0][:, :2].min(0)
    out[0] = out[0] - np.tile(m, 2)
    out[3] = out[3] - np.tile(m, 2)
    return tuple(out)


def compose(P, r):
    """Tables beside and under each other, with prose around some of them."""
    parts = []
    n = r.choice([2, 2, 3, 4])
    same = r.random() < 0.4
    first = r.randrange(len(P))
    for a in range(n):
        c = crop(P, first if same else r.randrange(len(P)), r)
        if c is not None and r.random() < 0.5:
            c = headings(c, r)
        if c is not None and len(c[0]) < 350:
            parts.append(c)
    if not parts:
        return None
    unit = np.median(parts[0][0][:, 3] - parts[0][0][:, 1])
    out = []
    x = y0 = 0.0
    row = 0.0
    tot = 0
    for a, (b, c, y, l) in enumerate(parts):
        k = unit / max(1.0, np.median(b[:, 3] - b[:, 1]))
        b, l = b * k, l * k
        title = y[:, 4] < 0
        if a and r.random() < 0.55:
            x += r.uniform(0.8, 6) * unit
        else:
            x = 0.0
            y0 += row + r.uniform(1.0, 6) * unit if a else 0.0
            row = 0.0
        o = np.array([x, y0, x, y0])
        y = y.copy()
        y[:, 4] = np.where(title, -1, a)
        out.append((b + o, c, y, l + o))
        e = extent(b)
        x += e[2]
        row = max(row, e[3])
        tot += len(b)
    if r.random() < 0.7:
        _, _, size, pb, pc, py, _, _ = P[r.randrange(len(P))]
        m = py[:, 4] < 0
        if m.sum() > 20:
            b = pb[m]
            c = pc[m]
            o = np.argsort(b[:, 1])
            s = r.randrange(len(b))
            t = min(len(b), s + r.randint(10, 220))
            b, c = b[o][s:t], c[o][s:t]
            k = unit / max(1.0, np.median(b[:, 3] - b[:, 1]))
            b = b * k
            e = extent(b)
            b = b - [0, e[1], 0, e[1]]
            b = (
                b + np.tile([0, y0 + row + r.uniform(1, 3) * unit], 2)
                if r.random() < 0.5
                else b - np.tile([0, extent(b)[3] + r.uniform(1, 3) * unit], 2)
            )
            q = np.zeros((len(b), 5), "i4")
            q[:, 4] = -1
            out.append((b, c, q, np.zeros((0, 4), "f4")))
    return tuple(np.concatenate([p[j] for p in out]) for j in range(4))


def runs(box, ch):
    """The run each word is in: words a space apart on a line, except two numbers, which can be two columns."""
    n = len(box)
    yc = (box[:, 1] + box[:, 3]) / 2
    unit = float(np.median(box[:, 3] - box[:, 1]))
    o = np.argsort(yc, kind="stable")
    line = np.zeros(n, int)
    at = -1e9
    k = -1
    for i, v in zip(o.tolist(), yc[o].tolist()):
        if v - at > 0.35 * unit:
            at = v
            k += 1
        line[i] = k
    o = np.lexsort((box[:, 0], line))
    a, b = o[:-1], o[1:]
    gap = box[b, 0] - box[a, 2]
    num = ch[:, 1] >= 102
    join = (line[a] == line[b]) & (gap < 0.40 * unit) & (gap > -0.6 * unit) & ~(num[a] & num[b])
    g = np.zeros(n, int)
    g[o] = np.concatenate([[0], np.cumsum(~join)])
    return g


def merge(box, ch, g):
    k = g.max() + 1
    b = np.empty((k, 4), "f4")
    b[:, :2] = 1e9
    b[:, 2:] = -1e9
    np.minimum.at(b[:, 0], g, box[:, 0])
    np.minimum.at(b[:, 1], g, box[:, 1])
    np.maximum.at(b[:, 2], g, box[:, 2])
    np.maximum.at(b[:, 3], g, box[:, 3])
    n = ch[:, 0].astype("f4")
    t = np.bincount(g, n, k)
    c = np.empty((k, 5), "f4")
    c[:, 0] = np.log1p(t) / 4
    for j in (1, 2, 3):
        c[:, j] = np.bincount(g, n * ch[:, j] / 255.0, k) / t
    c[:, 4] = np.log1p(np.bincount(g, minlength=k)) / 3
    return b, c


def finish(s, r, train):
    box, ch, y, ln = s
    box = box.astype("f4").copy()
    ln = ln.astype("f4").copy()
    if train:
        # Word boxes differ between PDF readers in how far above and below the letters they go.
        h = box[:, 3] - box[:, 1]
        base = box[:, 3] - 0.22 * h
        f, g = r.uniform(0.62, 1.0), r.uniform(0.6, 1.1)
        rng = np.random.default_rng(r.randrange(1 << 31))
        box[:, 1] = base - 0.78 * h * f
        box[:, 3] = base + 0.22 * h * g
        if r.random() < 0.5:
            j = rng.normal(0, 0.03, (len(box), 2)) * h[:, None]
            box += np.tile(j, 2)
        q = r.random()
        if q < 0.12:
            ln = ln[:0]
        elif q < 0.35:
            ln = ln[rng.random(len(ln)) > 0.08]
        if len(ln):
            ln += np.tile(rng.normal(0, 0.35, (len(ln), 2)), 2)
    if len(ln) > 300:
        ln = ln[np.argsort(-(ln[:, 2] - ln[:, 0] + ln[:, 3] - ln[:, 1]))[:300]]
    g = runs(box, ch)
    first = np.zeros(g.max() + 1, int)
    first[g[::-1]] = np.arange(len(g))[::-1]
    mixed = np.zeros(len(first), bool)
    np.logical_or.at(mixed, g, (y != y[first][g]).any(1))
    box, cc = merge(box, ch, g)
    y = y[first].copy()
    y[mixed, 4] = -2
    n, m = len(box), len(ln)
    c = np.zeros((n + m, 5), "f4")
    c[:n] = cc
    kind = np.zeros(n + m, "i8")
    kind[n:] = np.where(ln[:, 2] - ln[:, 0] > ln[:, 3] - ln[:, 1], 1, 2)
    t = np.zeros((n + m, 5), "i8")
    t[:n] = y
    t[n:, 4] = -2
    return np.concatenate([box, ln]), c, kind, t, g


def batch(items):
    n = (max(len(i[0]) for i in items) + 15) // 16 * 16
    B = len(items)
    o = [np.zeros((B, n, 4), "f4"), np.zeros((B, n, 5), "f4"), np.zeros((B, n), "i8"), np.zeros((B, n), bool), np.full((B, n, 5), -2, "i8")]
    for a, (b, c, k, t, _) in enumerate(items):
        m = len(b)
        o[0][a, :m] = b
        o[1][a, :m] = c
        o[2][a, :m] = k
        o[3][a, :m] = True
        o[4][a, :m] = t
    return tuple(map(torch.from_numpy, o))


HARD = 0.18


def single(P, r):
    c = crop(P, r.randrange(len(P)), r)
    return headings(c, r) if c is not None else None


class Pages(IterableDataset):
    def __init__(s, P, seed, budget=4e6, cap=64):
        s.P = P
        s.seed = seed
        s.budget = budget
        s.cap = cap

    def __iter__(s):
        w = torch.utils.data.get_worker_info()
        r = random.Random(s.seed * 1000 + (w.id if w else 0))
        np.random.seed(r.randrange(1 << 31))
        while True:
            pool = []
            for _ in range(256):
                try:
                    x = (
                        (single(s.P, r) if r.random() < 0.4 else compose(s.P, r))
                        if r.random() < HARD
                        else sample(s.P, r.randrange(len(s.P)), r)
                    )
                except (ValueError, IndexError):
                    continue
                if x is None or not 6 <= len(x[0]) <= 1400:
                    continue
                pool.append(finish(x, r, True))
            pool.sort(key=lambda i: len(i[0]))
            out = []
            cur = []
            for i in pool:
                n = (len(i[0]) + 15) // 16 * 16
                if cur and ((len(cur) + 1) * n * n > s.budget or len(cur) >= s.cap):
                    out.append(cur)
                    cur = []
                cur.append(i)
            if cur:
                out.append(cur)
            r.shuffle(out)
            for b in out:
                yield batch(b)
