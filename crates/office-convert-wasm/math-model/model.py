"""Reads a formula's symbols and lines, and writes its structure by pointing at them."""

import math, torch, torch.nn.functional as F
from torch import nn

NS = 17


def geometry(f, cls, valid):
    """f (b,n,7): box, origin, size in points. Everything is measured in the formula's own letter size."""
    f = f.float()
    lo, hi, org, size = f[..., :2], f[..., 2:4], f[..., 4:6], f[..., 6]
    u = size.masked_fill(~valid | (size <= 0), float("nan")).nanmedian(1).values.nan_to_num(10.0).clamp_min(0.5)
    v = valid[..., None]
    start = lo.masked_fill(~v, 1e6).amin(1, keepdim=True)
    end = hi.masked_fill(~v, -1e6).amax(1, keepdim=True)
    U = u[:, None, None]
    ext = (end - start).clamp_min(0.01)
    pos = (lo + hi) * 0.5
    wh = (hi - lo).clamp_min(0) / U
    sz = size / u[:, None]
    x = (
        torch.cat(
            [
                (lo - start) / ext,
                (hi - start) / ext,
                (pos - start) / U * 0.05,
                (end - pos) / U * 0.05,
                torch.log1p(wh),
                (org - pos) / U,
                sz[..., None],
                (sz[..., None] > 0).float(),
            ],
            -1,
        )
        .clamp(-4, 4)
        .masked_fill(~v, 0)
    )
    d = lambda z: (z[:, :, None] - z[:, None, :]) / U[..., None]
    a, b, p, o = d(lo), d(hi), d(pos), d(org)
    gap = (torch.maximum(lo[:, :, None], lo[:, None, :]) - torch.minimum(hi[:, :, None], hi[:, None, :])) / U[..., None]
    s = lambda z: z / (1 + z.abs())
    e = lambda z: 1 / (1 + z * z * 4)
    r = torch.cat(
        [e(a), e(b), e(p), s(p * 0.5), s(gap), s(gap * 4), s(o * 3), (sz[:, :, None] - sz[:, None, :])[..., None]], -1
    )
    return x, r


class Attend(nn.Module):
    def __init__(s, w, h):
        super().__init__()
        s.h = h
        s.q = nn.Linear(w, w)
        s.kv = nn.Linear(w, 2 * w)
        s.mix = nn.Linear(w, w)

    def keys(s, m):
        b, n, w = m.shape
        return s.kv(m).view(b, n, 2, s.h, w // s.h).permute(2, 0, 3, 1, 4).unbind(0)

    def forward(s, x, kv, bias):
        b, n, w = x.shape
        k, v = kv
        q = s.q(x).view(b, n, s.h, w // s.h).transpose(1, 2)
        return s.mix(
            F.scaled_dot_product_attention(q, k, v, attn_mask=bias.to(q.dtype)).transpose(1, 2).reshape(b, n, w)
        )


class Feed(nn.Module):
    def __init__(s, w, k=3):
        super().__init__()
        s.up = nn.Linear(w, k * w)
        s.down = nn.Linear(k * w, w)

    def forward(s, x):
        return s.down(F.relu(s.up(x)))


class Enc(nn.Module):
    def __init__(s, w, h):
        super().__init__()
        s.n1 = nn.LayerNorm(w)
        s.a = Attend(w, h)
        s.n2 = nn.LayerNorm(w)
        s.f = Feed(w)

    def forward(s, x, bias):
        y = s.n1(x)
        x = x + s.a(y, s.a.keys(y), bias)
        return x + s.f(s.n2(x))


class Dec(nn.Module):
    def __init__(s, w, h):
        super().__init__()
        s.n1 = nn.LayerNorm(w)
        s.a = Attend(w, h)
        s.n2 = nn.LayerNorm(w)
        s.c = Attend(w, h)
        s.n3 = nn.LayerNorm(w)
        s.f = Feed(w)

    def forward(s, x, mem, past, cross):
        y = s.n1(x)
        x = x + s.a(y, s.a.keys(y), past)
        x = x + s.c(s.n2(x), mem, cross)
        return x + s.f(s.n3(x))


class Reader(nn.Module):
    def __init__(s, vocab, width=160, heads=5, enc=4, dec=3):
        super().__init__()
        s.config = dict(vocab=vocab, width=width, heads=heads, enc=enc, dec=dec)
        s.h = heads
        s.cls = nn.Embedding(vocab, width)
        s.inp = nn.Linear(14, width)
        s.rel1 = nn.Linear(15, 32)
        s.rel2 = nn.Linear(32, heads)
        s.enc = nn.ModuleList(Enc(width, heads) for _ in range(enc))
        s.ne = nn.LayerNorm(width)
        s.word = nn.Embedding(NS, width)
        s.point = nn.Linear(width, width)
        s.near = nn.Linear(15, heads)
        s.ago = nn.Parameter(torch.zeros(heads, 32))
        s.dec = nn.ModuleList(Dec(width, heads) for _ in range(dec))
        s.nd = nn.LayerNorm(width)
        s.say = nn.Linear(width, NS)
        s.want = nn.Linear(width, width)
        for m in (s.cls, s.word):
            nn.init.normal_(m.weight, std=0.05)

    def read(s, f, cls, valid):
        x, r = geometry(f, cls, valid)
        x = s.cls(cls) + s.inp(x)
        b = (
            s.rel2(F.relu(s.rel1(r)))
            .permute(0, 3, 1, 2)
            .masked_fill(~valid[:, None, None, :], float("-inf"))
            .contiguous()
        )
        for l in s.enc:
            x = l(x, b)
        return s.ne(x), r

    def forward(s, f, cls, valid, y):
        """y (b,m): what was written so far. Scores (b,m,NS+n) for what comes next."""
        mem, r = s.read(f, cls, valid)
        b, n, w = mem.shape
        m = y.size(1)
        isp = y >= NS
        at = (y - NS).clamp_min(0)
        pt = s.point(mem)
        x = torch.where(isp[..., None], pt.gather(1, at[..., None].expand(-1, -1, w)), s.word(y.clamp_max(NS - 1)))
        i = torch.arange(m, device=y.device)
        ago = i[:, None] - i[None, :]
        lag = torch.where(ago < 16, ago, (16 + (ago.clamp_min(1).float() / 16).log2() * 4).long()).clamp(0, 31)
        past = s.ago[:, lag].masked_fill(ago[None] < 0, float("-inf"))[None]
        # Where the last symbol was, for looking around it.
        last = torch.where(isp, i[None].expand_as(y), torch.full_like(y, -1)).cummax(1).values
        seen = last >= 0
        la = at.gather(1, last.clamp_min(0))
        near = s.near(r).gather(1, la[..., None, None].expand(-1, -1, n, s.h)) * seen[..., None, None]
        cross = near.permute(0, 3, 1, 2).masked_fill(~valid[:, None, None, :], float("-inf")).contiguous()
        for l in s.dec:
            x = l(x, l.c.keys(mem), past, cross)
        x = s.nd(x)
        return torch.cat(
            [
                s.say(x).float(),
                ((s.want(x) @ pt.transpose(1, 2)).float() / math.sqrt(w) + near.float().mean(-1)).masked_fill(
                    ~valid[:, None, :], -1e4
                ),
            ],
            -1,
        )
