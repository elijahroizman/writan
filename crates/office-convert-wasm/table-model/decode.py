"""Which cell each word is in, from the network's scores. The Rust version must agree with this one."""

import numpy as np
from scipy.cluster.hierarchy import fcluster, linkage
from scipy.spatial.distance import squareform


def groups(e, ids):
    if len(ids) < 2:
        return [ids]
    x = e[np.ix_(ids, ids)]
    p = 1 / (1 + np.exp(-np.clip(x, -30, 30)))
    d = 1 - (p + p.T) / 2
    np.fill_diagonal(d, 0)
    k = fcluster(linkage(squareform(d, checks=False), "average"), 0.5, "distance")
    return [ids[k == j] for j in np.unique(k)]


def decode(box, local, edges):
    n = len(box)
    out = np.zeros((n, 5), int)
    out[:, 4] = -1
    ids = np.flatnonzero(local[:, 0] >= 0)
    if not len(ids):
        return out
    sp = local[:, 1:].reshape(n, 2, -1)
    for t, m in enumerate(groups(edges[0], ids)):
        out[m, 4] = t
        for ax in (0, 1):
            c = (box[:, 1 - ax] + box[:, 3 - ax]) / 2
            one = sp[:, ax].argmax(-1) == 0

            def at(g):
                s = g[one[g]]
                return np.median(c[s if len(s) else g])

            for j, g in enumerate(sorted(groups(edges[ax + 1], m), key=at)):
                out[g, ax] = j
        R, C = out[m, 0].max() + 1, out[m, 1].max() + 1
        cells = {}
        for i in m:
            cells.setdefault((int(out[i, 0]), int(out[i, 1])), []).append(i)
        used = np.zeros((R, C), bool)
        for a, b in cells:
            used[a, b] = True
        for (a, b), q in sorted(cells.items()):
            s = sp[q].mean(0)
            h, w = s[0, : R - a], s[1, : C - b]
            used[a, b] = False
            blocked = used[a : a + len(h), b : b + len(w)].cumsum(0).cumsum(1) > 0
            cost = h[:, None] + w[None]
            cost = np.where(blocked, -np.inf, cost)
            i, j = np.unravel_index(cost.argmax(), cost.shape)
            out[q, 2:4] = i + 1, j + 1
            used[a : a + i + 1, b : b + j + 1] = True
    return out
