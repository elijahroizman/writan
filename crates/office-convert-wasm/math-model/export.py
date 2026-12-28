"""export.py <reader run> <tagger run> <data> <out.bin>: both networks with 8-bit weights, and what each font's codes mean."""

import json, re, struct, sys, collections, glob, pickle
import numpy as np, torch
from model import Reader
from tag import Tagger
from pack import fam, plain, base, SUF, pieces, load


def pack(reader, tagger, vocab, look, joins):
    o = [b"WMR1"]
    f = lambda t: o.append(t.detach().float().contiguous().numpy().astype("<f4").tobytes())

    def rows(w):
        s = (w.abs().amax(1) / 127).clamp_min(1e-12)
        q = (w / s[:, None]).round().clamp(-127, 127)
        f(s)
        o.append(q.numpy().astype("i1").tobytes())
        return q * s[:, None]

    def lin(m):
        w = m.weight.detach().float()
        s = (w.abs().amax(1) / 127).clamp_min(1e-12)
        q = (w / s[:, None]).round().clamp(-127, 127)
        f(s)
        f(m.bias)
        o.append(q.numpy().astype("i1").tobytes())
        m.weight.data = q * s[:, None]

    def emb(m):
        m.weight.data = rows(m.weight.detach().float())

    def norm(m):
        f(m.weight)
        f(m.bias)

    def text(s):
        b = s.encode()
        o.append(struct.pack("<I", len(b)) + b)

    c = reader.config
    t = tagger.config
    o.append(struct.pack("<8H", c["vocab"], c["width"], c["heads"], c["enc"], c["dec"], t["width"], t["layers"], 0))
    text("\n".join(sorted(vocab, key=vocab.get)))
    text("\n".join(f"{a}\t{b}\t{d}" for a, b, d in look))
    text("\n".join(f"{a}\t{b}" for a, b in joins))
    emb(tagger.cls)
    lin(tagger.inp)
    for a, m, n in zip(tagger.conv, tagger.mix, tagger.norm):
        norm(n)
        w = a.weight.detach().float()
        k = w.shape
        flat = torch.nn.Linear(k[1] * k[2], k[0])
        flat.weight.data = w.reshape(k[0], -1)
        flat.bias.data = a.bias.data
        lin(flat)
        a.weight.data = flat.weight.data.reshape(k)
        lin(m)
    lin(tagger.out)
    r = reader
    emb(r.cls)
    lin(r.inp)
    lin(r.rel1)
    lin(r.rel2)

    def att(a):
        lin(a.q)
        lin(a.kv)
        lin(a.mix)

    for l in r.enc:
        norm(l.n1)
        att(l.a)
        norm(l.n2)
        lin(l.f.up)
        lin(l.f.down)
    norm(r.ne)
    emb(r.word)
    lin(r.point)
    lin(r.near)
    f(r.ago)
    for l in r.dec:
        norm(l.n1)
        att(l.a)
        norm(l.n2)
        att(l.c)
        norm(l.n3)
        lin(l.f.up)
        lin(l.f.down)
    norm(r.nd)
    lin(r.say)
    lin(r.want)
    return b"".join(o)


def nets(a, b):
    a = torch.load(a + "/last.pt", map_location="cpu")
    r = Reader(**a["config"]).eval()
    r.load_state_dict(a["model"])
    b = torch.load(b + "/last.pt", map_location="cpu")
    t = Tagger(**b["config"]).eval()
    t.load_state_dict(b["model"])
    return r, t


if __name__ == "__main__":
    r, t = nets(sys.argv[1], sys.argv[2])
    j = json.load(open(sys.argv[3] + ".json"))
    keep = []
    for f, c, s, n in j["look"]:
        v = SUF.search(s)
        b = base(s)
        up = plain(c)
        # What a font's name and the code alone don't tell.
        # A script or blackboard font has other signs where its small letters would be.
        if v and v.group(1) in ("cal", "bcal", "bb") and not b.isupper() and re.match("CM|MSBM|EUSM|EUSB|rsfs", f):
            continue
        if n >= 3 and (b != up or (v and v.group(1) not in ("i", "@"))):
            keep.append((f, c, s))
    # Fonts whose letters are slanted by nature.
    lean = collections.defaultdict(lambda: [0, 0])
    for f, c, tt, n in j["look"]:
        if base(tt).isalpha() and len(base(tt)) == 1:
            lean[f][0] += tt != base(tt) and SUF.search(tt).group(1) in ("i", "bi")
            lean[f][1] += 1
    keep += [(f, "i", "x") for f, (a, b) in lean.items() if b >= 4 and a >= b * 0.7]
    joins = collections.Counter()
    for d in ("work/va", "work/te", "work/a"):
        for f, x in load(d)[:40000]:
            for s, g in zip(x[2], x[4]):
                g = [q for q in pieces(g) if q[8] != "rule"]
                if len(g) > 1:
                    look = {(a, b): base(c) for a, b, c, _ in j["look"]} if False else None
                    joins[
                        (
                            "".join(L.get((fam(q[8]), q[7])) or plain(q[7]) for q in g)
                            if (L := globals().setdefault("_L", {(a, b): base(c) for a, b, c, _ in j["look"]}))
                            else "",
                            base(s),
                        )
                    ] += 1
    best = {}
    for (a, b), n in joins.most_common():
        if len(a) > 1 and n >= 4 and not (len(set(a)) == 1 and a[0] == b) and a not in best:
            best[a] = b
    out = pack(r, t, j["vocab"], keep, sorted(best.items(), key=lambda x: -len(x[0])))
    open(sys.argv[4], "wb").write(out)
    print(len(out), "bytes", len(keep), "codes", best)
