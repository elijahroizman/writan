"""Points at the phrase of a document that names it, or says that none does."""

import torch, torch.nn.functional as F
from torch import nn
from text import BUCKETS, FEATS, LONGEST

REACH = (1, 2, 4, 8, 1)  # how far apart the words each block's filter looks at are
TAPS = 7


class Block(nn.Module):
    def __init__(s, w, apart, heads):
        super().__init__()
        s.apart, s.heads = apart, heads
        s.n1 = nn.LayerNorm(w)
        s.near = nn.Conv1d(w, w, TAPS, groups=w, dilation=apart, padding=TAPS // 2 * apart)
        s.up = nn.Linear(w, 3 * w)
        s.down = nn.Linear(3 * w, w)
        if heads:
            s.n2 = nn.LayerNorm(w)
            s.qkv = nn.Linear(w, 3 * w)
            s.mix = nn.Linear(w, w)

    def forward(s, x, ok):
        k = ok[..., None].float()
        y = s.near((s.n1(x) * k).transpose(1, 2)).transpose(1, 2)
        x = x + s.down(F.relu(s.up(y)))
        if s.heads:
            b, n, w = x.shape
            q, e, v = s.qkv(s.n2(x)).view(b, n, 3, s.heads, w // s.heads).permute(2, 0, 3, 1, 4).unbind(0)
            x = x + s.mix(
                F.scaled_dot_product_attention(q, e, v, attn_mask=ok[:, None, None, :]).transpose(1, 2).reshape(b, n, w)
            )
        return x


class Namer(nn.Module):
    def __init__(s, width=160, heads=5, embed=64, drop=0.15, hide=0.0):
        super().__init__()
        s.config = dict(width=width, heads=heads, embed=embed)
        s.emb = nn.Embedding(BUCKETS, embed)
        nn.init.normal_(s.emb.weight, std=0.3)
        s.inp = nn.Linear(embed + FEATS, width)
        s.blocks = nn.ModuleList(Block(width, r, heads if i % 2 else 0) for i, r in enumerate(REACH))
        s.norm = nn.LayerNorm(width)
        s.ends = nn.Linear(width, 2 + 2 * 48)
        s.size = nn.Parameter(torch.zeros(LONGEST))
        s.none = nn.Linear(width, 1)
        s.drop = nn.Dropout(drop)
        s.hide = hide  # how often a word is kept from it while it learns

    def forward(s, h, f, line, ok):
        """h (b,n,HASHES), f (b,n,FEATS), line (b,n), ok (b,n). Scores (b, n*LONGEST+1): each phrase by its first word and length, then none."""
        b, n = ok.shape
        e = s.emb(h)
        if s.training and s.hide:
            e = (
                e
                * (torch.rand(h.shape[:2] + (1, 1), device=h.device) >= s.hide)
                * (torch.rand(h.shape + (1,), device=h.device) >= s.hide)
            )
        x = s.inp(torch.cat([e.sum(2), f], -1))
        for l in s.blocks:
            x = s.drop(l(x, ok)) if l is not s.blocks[-1] else l(x, ok)
        x = s.norm(x)
        e = s.ends(x)
        a, z, p, q = e[..., 0], e[..., 1], e[..., 2:50], e[..., 50:]
        out = []
        for d in range(LONGEST):
            g = a.new_full((b, n), -1e4)
            if d >= n:
                out.append(g)
                continue
            m = n - d
            v = a[:, :m] + z[:, d:] + (p[:, :m] * q[:, d:]).sum(-1) / 48**0.5 + s.size[d]
            same = (line[:, :m] == line[:, d:]) & ok[:, d:]
            g[:, :m] = v.masked_fill(~same, -1e4)
            out.append(g)
        k = ok[..., None].float()
        none = s.none((x * k).sum(1) / k.sum(1))
        return torch.cat([torch.stack(out, 2).flatten(1), none], 1)
