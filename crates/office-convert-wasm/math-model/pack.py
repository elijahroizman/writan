"""Shards -> the symbol table (font and code -> character) and one file of arrays for training."""

import os, pickle, glob, sys, re, json, collections, unicodedata, random
import numpy as np

STRUCT = [
    "BOS",
    "EOS",
    "END",
    "SEP",
    "FRAC",
    "STACK",
    "ROOT",
    "SUB",
    "SUP",
    "UNDER",
    "OVER",
    "COVER",
    "OF",
    "GROUP",
    "TABLE",
    "ROW",
    "CELL",
]
S = {k: i for i, k in enumerate(STRUCT)}
SUF = re.compile(r"(?<=.)(bfrak|bcal|frak|cal|sfbi|sfb|sfi|sf|bb|bi|tt|b|i|@)$")


def fam(f):
    f = re.sub(r"^([A-Z]{6}\+)+", "", f)
    return re.sub(r"\d+$", "", f) if re.match(r"^[A-Za-z]+\d+$", f) else re.sub(r"(?<=[A-Za-z])\d+(?=-|$)", "", f)


def plain(u):
    c = chr(u) if u < 0x110000 and not 0xD800 <= u < 0xE000 else "\ufffd"
    if 0x1D400 <= u < 0x1D800 or u in (0x210E, 0x210F, 0x212C, 0x2130, 0x2131, 0x210B, 0x2110, 0x2112, 0x2133, 0x211B):
        c = unicodedata.normalize("NFKC", c)
    return c


def base(s):
    return SUF.sub("", s)


def load(d):
    return [(f, x) for p in sorted(glob.glob(d + "/*.pkl")) for f, xs in [pickle.load(open(p, "rb"))] for x in xs]


def table(D):
    t = collections.defaultdict(collections.Counter)
    for f, (tex, o, ss, d, gs) in D:
        for s, g in zip(ss, gs):
            g = [q for q in g if q[8] != "rule"]
            for q in g:
                t[fam(q[8]), q[7]][s] += 10 if len(g) == 1 else 1
    return t


def pieces(g):
    return (
        sorted(g, key=lambda q: (round((q[0] + q[2]) / 2 / max(1.5, (q[2] - q[0]) * 0.6)), q[1]))
        if len(g) > 1
        and max(q[3] for q in g) - min(q[1] for q in g) > 1.8 * (max(q[2] for q in g) - min(q[0] for q in g))
        else sorted(g, key=lambda q: q[0])
    )


def example(x, look, vocab, rng):
    tex, target, ss, disp, gs = x
    toks = []
    idx = []
    for s, g in zip(ss, gs):
        at = []
        for q in pieces(g):
            at.append(len(toks))
            toks.append(q)
        idx.append(at)
    perm = list(range(len(toks)))
    perm.sort(key=lambda i: (toks[i][0], toks[i][1]))
    inv = {p: i for i, p in enumerate(perm)}
    F = np.zeros((len(toks), 7), np.float32)
    C = np.zeros(len(toks), np.int16)
    for i, p in enumerate(perm):
        q = toks[p]
        rule = q[8] == "rule"
        F[i] = [
            q[0],
            q[1],
            q[2],
            q[3],
            q[0] if rule else q[4],
            (q[1] + q[3]) / 2 if rule else q[5],
            0 if rule else q[6],
        ]
        C[i] = 1 if rule else vocab.get(look.get((fam(q[8]), q[7])) or plain(q[7]), 0)
    y = [S["BOS"]]
    cover = False
    for t in target:
        if t.isdigit():
            y += [len(STRUCT) + inv[a] for a in idx[int(t)]]
            if cover:
                y.append(S["OF"])
                cover = False
        else:
            y.append(S[t])
            cover = t == "COVER"
    y.append(S["EOS"])
    return F, C, np.array(y, np.int16)


if __name__ == "__main__":
    dirs = sys.argv[2:]
    D = load(dirs[0]) + (load(dirs[1]) if len(dirs) > 1 and dirs[1].split("/")[-1] == "b" else [])
    print(len(D), flush=True)
    if os.path.isdir("work/old"):
        D2 = load("work/old")
        print("old", len(D2))
        D = D + D2
    t = table(D)
    look = {k: base(c.most_common(1)[0][0]) for k, c in t.items()}
    n = collections.Counter(
        look.get((fam(q[8]), q[7])) or plain(q[7]) for f, x in D for g in x[4] for q in g if q[8] != "rule"
    )
    vocab = {c: i + 2 for i, (c, k) in enumerate((c, k) for c, k in n.most_common() if k >= 25)}
    # For the converter: what each code means, with its alphabet.
    json.dump(
        {"look": [[k[0], k[1], c.most_common(1)[0][0], sum(c.values())] for k, c in t.items()], "vocab": vocab},
        open(sys.argv[1] + ".json", "w"),
        ensure_ascii=False,
    )
    print("codes", len(t), "characters", len(vocab), flush=True)

    def write(D, name):
        E = [example(x, look, vocab, None) for _, x in D]
        E = [e for e in E if len(e[0]) <= 300 and len(e[2]) <= 700]
        off = lambda i: np.cumsum([0] + [len(e[i]) for e in E])
        np.savez(
            name,
            F=np.concatenate([e[0] for e in E]),
            C=np.concatenate([e[1] for e in E]),
            Y=np.concatenate([e[2] for e in E]),
            n=off(0),
            m=off(2),
        )
        print(name, len(E), flush=True)

    if not os.environ.get("TABLE"):
        write(D, sys.argv[1] + "-train.npz")
    for d in dirs[1:] if not os.environ.get("TABLE") else []:
        if d.split("/")[-1] != "b":
            write(load(d), f"{sys.argv[1]}-{d.split('/')[-1]}.npz")
