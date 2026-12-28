"""One small network that reads a page: its words and drawn lines in, table cells out."""

import math

import torch
import torch.nn.functional as F
from torch import nn

SPANS = 32


def geometry(box, char, kind, valid):
    """box (b,n,4) in points; char (b,n,5) letters; kind (b,n) 0 word, 1 level line, 2 upright line."""
    word = valid & (kind == 0)
    lo, hi = box.float().split(2, -1)
    unit = (hi[..., 1] - lo[..., 1]).masked_fill(~word, float("nan")).nanmedian(1).values.clamp_min(0.01)
    w = word[..., None]
    start = lo.masked_fill(~w, 1e6).amin(1, keepdim=True)
    end = hi.masked_fill(~w, -1e6).amax(1, keepdim=True)
    ext = (end - start).clamp_min(0.01)
    u = unit[:, None, None]
    pos = (lo + hi) * 0.5
    x = torch.cat(
        [
            ((lo - start) / ext).clamp(-1, 2),
            ((hi - start) / ext).clamp(-1, 2),
            (pos - start) / u * 0.02,
            torch.log1p((hi - lo).clamp_min(0) / u),
            char,
            F.one_hot(kind.clamp(0, 2), 3).float(),
        ],
        -1,
    )
    x = x.masked_fill(~valid[..., None], 0.0)
    d = lambda z: (z[:, :, None] - z[:, None, :]) / u[..., None]
    a, b, c = d(lo), d(hi), d(pos)
    gap = (torch.maximum(lo[:, :, None], lo[:, None, :]) - torch.minimum(hi[:, :, None], hi[:, None, :])) / u[..., None]
    s = lambda z: z / (1 + z.abs())
    # Rational curves in place of exp and asinh, which cost more than the network on a CPU.
    e = lambda z: 1 / (1 + z * z * 4)
    return x, torch.cat([e(a), e(b), e(c), s(c * 0.5), s(gap), s(gap * 0.1)], -1)


class Block(nn.Module):
    def __init__(s, w, h):
        super().__init__()
        s.h = h
        s.n1 = nn.LayerNorm(w)
        s.qkv = nn.Linear(w, 3 * w)
        s.mix = nn.Linear(w, w)
        s.n2 = nn.LayerNorm(w)
        s.up = nn.Linear(w, 4 * w)
        s.down = nn.Linear(4 * w, w)

    def forward(s, x, bias):
        b, n, d = x.shape
        q, k, v = s.qkv(s.n1(x)).view(b, n, 3, s.h, d // s.h).permute(2, 0, 3, 1, 4).unbind(0)
        x = x + s.mix(F.scaled_dot_product_attention(q, k, v, attn_mask=bias.to(q.dtype)).transpose(1, 2).reshape(b, n, d))
        return x + s.down(F.relu(s.up(s.n2(x))))


class Grid(nn.Module):
    def __init__(s, width=160, heads=5, layers=5):
        super().__init__()
        s.config = dict(width=width, heads=heads, layers=layers)
        s.h = heads
        s.inp = nn.Linear(16, width)
        s.inp2 = nn.Linear(width, width)
        s.rel1 = nn.Linear(12, 24)
        s.rel2 = nn.Linear(24, heads + 3)
        s.blocks = nn.ModuleList(Block(width, heads) for _ in range(layers))
        s.norm = nn.LayerNorm(width)
        s.links = nn.Linear(width, 192)
        s.labels = nn.Linear(width, 1 + 2 * SPANS)

    def forward(s, box, char, kind, valid):
        b, n = valid.shape
        x, r = geometry(box, char, kind, valid)
        x = s.inp2(F.relu(s.inp(x)))
        r = s.rel2(F.relu(s.rel1(r))).permute(0, 3, 1, 2)
        bias = r[:, : s.h].masked_fill(~valid[:, None, None, :], float("-inf")).contiguous()
        for l in s.blocks:
            x = l(x, bias)
        x = s.norm(x)
        q, k = s.links(x).view(b, n, 3, 2, 32).permute(3, 0, 2, 1, 4).unbind(0)
        e = (q @ k.transpose(-1, -2)) / math.sqrt(32) + r[:, s.h :]
        return s.labels(x).float(), ((e + e.transpose(-1, -2)) * 0.5).float()


def objective(out, kind, valid, y):
    """y (b,n,5): row, column, rows, columns, table; table -1 is outside any table, -2 unknown."""
    local, edges = out
    word = valid & (kind == 0) & (y[..., 4] != -2)
    live = word & (y[..., 4] >= 0)
    fg = F.binary_cross_entropy_with_logits(local[..., 0], live.float(), reduction="none", pos_weight=torch.tensor(1.5, device=y.device))
    fg = (fg * word).sum() / word.sum().clamp_min(1)
    sp = local[..., 1:].reshape(*live.shape, 2, -1)
    tgt = (y[..., 2:4] - 1).clamp(0, SPANS - 1)
    wt = live[..., None] * (1.0 + 3.0 * (y[..., 2:4] > 1))
    sl = F.cross_entropy(sp.reshape(-1, SPANS), tgt.reshape(-1), reduction="none").view_as(wt)
    sl = (sl * wt).sum() / wt.sum().clamp_min(1)
    g = y[..., [4, 0, 1]].transpose(1, 2)
    eq = g[:, :, :, None] == g[:, :, None, :]
    pos = eq & eq[:, :1]
    pairs = live[:, None, :, None] & live[:, None, None, :] & ~torch.eye(live.size(1), device=y.device, dtype=torch.bool)
    # Rows and columns only mean something between words of one table.
    scope = torch.cat([pairs, pairs & eq[:, :1], pairs & eq[:, :1]], 1)
    ls = F.binary_cross_entropy_with_logits(edges, pos.float(), reduction="none")
    # Most pairs are far apart and easy. Weigh each by how wrong it is, so neighboring rows count.
    hard = (edges.detach().sigmoid() - pos.float()).abs() + 0.05

    def avg(w):
        w = w * hard
        return (ls * w).sum((0, 2, 3)) / w.sum((0, 2, 3)).clamp_min(1)

    v = 0.5 * (avg(scope & pos) + avg(scope & ~pos))
    return fg + sl + 0.7 * v[0] + v[1] + v[2]
