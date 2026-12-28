"""Which characters of a page are math, and where each formula starts: a small convolution over the characters in order."""

import json, pickle, re, sys, time, argparse, collections
from pathlib import Path
import numpy as np, torch, torch.nn.functional as F
from torch import nn
from pack import fam, plain

MATHY = re.compile(
    r"^(?:MT2(?:MI|SY|EX)|(?:CM|LM|HFBR|HFBB|EU)(?:MI|SY|EX|BSY|BMI|FM|RM|SM)|MS[AB]M|LMMath|.*Math|.*(?:MI|mi|sy|ex|SY|EX)[a-zA-Z_]*$|rsfs|StandardSym|Symbol)"
)
KINDS = 8
_F = {}


def _font(f):
    if f not in _F:
        _F[f] = (
            fam(f),
            bool(re.search(r"ital|obli|-it|slant|CMTI|SFTI|MI\d*$|mi\d*$", f, re.I)),
            bool(re.search(r"bold|medi|CMBX|SFBX|-bd|demi", f, re.I)),
            bool(MATHY.match(f)),
        )
    return _F[f]


_C = {}


def feats(cs, look, vocab):
    """cs: [x0,y0,x1,y1,ox,oy,size,code,font,label]"""
    a = np.array([q[:7] for q in cs], np.float32)
    n = len(cs)
    size = a[:, 6].clip(0.5)
    fonts = [q[8] for q in cs]
    cnt = collections.Counter(zip(fonts, np.round(size * 2) / 2))
    (bf, bs), _ = cnt.most_common(1)[0]
    c = np.array(
        [
            _C[k]
            if (k := (q[8], q[7])) in _C
            else _C.setdefault(k, vocab.get(look.get((_font(q[8])[0], q[7])) or plain(q[7]), 0))
            for q in cs
        ],
        np.int64,
    )
    dx = np.zeros(n, np.float32)
    dy = dx.copy()
    dx[1:] = (a[1:, 4] - a[:-1, 2]) / size[1:]
    dy[1:] = (a[1:, 5] - a[:-1, 5]) / size[1:]
    it, bd, mt = [np.array([_font(f)[k] for f in fonts]) for k in (1, 2, 3)]
    x = np.stack(
        [
            np.clip(dx, -3, 3),
            np.clip(dy, -3, 3),
            size / bs - 1,
            np.array([f == bf for f in fonts]),
            it,
            bd,
            mt,
            np.clip((a[:, 2] - a[:, 0]) / size, 0, 3),
        ],
        1,
    ).astype(np.float32)
    return x, c


class Tagger(nn.Module):
    def __init__(s, vocab, width=80, layers=6):
        super().__init__()
        s.config = dict(vocab=vocab, width=width, layers=layers)
        s.cls = nn.Embedding(vocab, width)
        s.inp = nn.Linear(KINDS, width)
        s.conv = nn.ModuleList(
            nn.Conv1d(width, width, 5, padding=2 * d, dilation=d, groups=width) for d in ([1, 2, 4, 8, 1, 2][:layers])
        )
        s.mix = nn.ModuleList(nn.Linear(width, width) for _ in range(layers))
        s.norm = nn.ModuleList(nn.LayerNorm(width) for _ in range(layers))
        s.out = nn.Linear(width, 3)
        nn.init.normal_(s.cls.weight, std=0.1)

    def forward(s, x, c):
        h = s.cls(c) + s.inp(x)
        for a, m, n in zip(s.conv, s.mix, s.norm):
            h = h + m(F.relu(a(n(h).transpose(1, 2)).transpose(1, 2)))
        return s.out(h).float()


def pages(f, look, vocab):
    out = []
    for font, cs in pickle.load(open(f, "rb")):
        x, c = feats(cs, look, vocab)
        k = np.array([q[9] for q in cs])
        y = (k > 0).astype(np.int64) * 2
        y[(k > 0) & (np.r_[0, k[:-1]] != k)] = 1
        out.append((x, c, y))
    return out


def crop(P, rng, b, n, train=True):
    X = np.zeros((b, n, KINDS), np.float32)
    C = np.zeros((b, n), np.int64)
    Y = np.full((b, n), -100, np.int64)
    for i in range(b):
        x, c, y = P[rng.integers(len(P))]
        a = rng.integers(0, max(1, len(c) - n + 1))
        m = min(n, len(c))
        X[i, :m] = x[a : a + m]
        C[i, :m] = c[a : a + m]
        Y[i, :m] = y[a : a + m]
        if a > 0:
            Y[i, 0] = -100
    if train:
        X[..., :3] += rng.normal(0, 0.01, X[..., :3].shape)
        C[rng.random(C.shape) < 0.02] = 0
        X[rng.random(b) < 0.15, :, 6] = 0
    return [torch.from_numpy(z).cuda() for z in (X.astype(np.float32), C, Y)]


def score(net, P):
    net.eval()
    hit = tot = fo = ft = fg = 0
    with torch.inference_mode():
        for x, c, y in P:
            p = net(torch.from_numpy(x)[None].cuda(), torch.from_numpy(c)[None].cuda())[0].argmax(-1).cpu().numpy()
            hit += ((p > 0) == (y > 0)).sum()
            tot += len(y)

            def spans(z):
                s = set()
                a = None
                for i, v in enumerate(list(z) + [0]):
                    if a is not None and v != 2:
                        s.add((a, i))
                        a = None
                    if v == 1 or (v == 2 and a is None):
                        a = i
                return s

            A, B = spans(p), spans(y)
            fo += len(A & B)
            ft += len(B)
            fg += len(A)
    net.train()
    return hit / tot, fo / ft, fo / fg


if __name__ == "__main__":
    a = argparse.ArgumentParser()
    a.add_argument("--out", required=True)
    a.add_argument("--steps", type=int, default=20000)
    a.add_argument("--train", default="work/pa.pkl")
    a.add_argument("--val", default="work/pt.pkl")
    a.add_argument("--data", default="work/m1")
    a.add_argument("--width", type=int, default=80)
    a = a.parse_args()
    j = json.load(open(a.data + ".json"))
    vocab = j["vocab"]
    look = {
        (f, c): re.sub(r"(?<=.)(bfrak|bcal|frak|cal|sfbi|sfb|sfi|sf|bb|bi|tt|b|i|@)$", "", s)
        for f, c, s, _ in j["look"]
    }
    T = pages(a.train, look, vocab)
    V = pages(a.val, look, vocab)[:200]
    net = Tagger(len(vocab) + 2, a.width).cuda()
    print(len(T), sum(p.numel() for p in net.parameters()), flush=True)
    opt = torch.optim.AdamW(net.parameters(), lr=2e-3, weight_decay=0.01)
    rng = np.random.default_rng(3)
    t0 = time.time()
    w = torch.tensor([1.0, 2.0, 1.0]).cuda()
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    for i in range(1, a.steps + 1):
        for g in opt.param_groups:
            g["lr"] = 2e-3 * min(1, i / 500) * (0.02 + 0.98 * 0.5 * (1 + np.cos(np.pi * i / a.steps)))
        x, c, y = crop(T, rng, 64, 512)
        l = F.cross_entropy(net(x, c).flatten(0, 1), y.flatten(), weight=w, ignore_index=-100)
        opt.zero_grad()
        l.backward()
        torch.nn.utils.clip_grad_norm_(net.parameters(), 1.0)
        opt.step()
        if i % 4000 == 0:
            s = score(net, V)
            print(
                json.dumps(
                    dict(
                        step=i,
                        loss=round(l.item(), 4),
                        characters=round(float(s[0]), 5),
                        found=round(s[1], 4),
                        right=round(s[2], 4),
                        seconds=int(time.time() - t0),
                    )
                ),
                flush=True,
            )
            torch.save(dict(model=net.state_dict(), config=net.config), out / "last.pt")
