"""sweep.py <tests.json> <name.sure>: good, usable, bad and no names at each level of sureness."""

import json, sys, hashlib

t = json.load(open(sys.argv[1]))
s = json.load(open(sys.argv[2]))
k = json.load(open("work/scores.json"))
g = [
    (s[d["id"]][1], k.get(hashlib.md5(d["text"].encode()).hexdigest()[:8] + "|" + (s[d["id"]][0] or "")), d["set"])
    for d in t
]
for name in ("all", "everyday"):
    r = [x for x in g if name == "all" or x[2] == name]
    n = len(r)
    for c in (0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9):
        u = [x[1] or 1 for x in r if x[0] >= c]
        print(
            f"{name} {c:.1f} good {sum(x >= 4 for x in u) / n:4.0%} ok {sum(x == 3 for x in u) / n:4.0%} BAD {sum(x <= 2 for x in u) / n:4.0%} none {1 - len(u) / n:4.0%} mean {sum(u) / max(1, len(u)):.2f}"
        )
