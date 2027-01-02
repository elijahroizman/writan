"""compare.py <tests.json> <ours> <others ...>: the scores ask.py gave, and how far ours are from the others'. Files are as ask.py takes them.

Documents of one book or one subject are much alike, so the ranges draw whole groups of them."""

import collections, hashlib, json, os, random, sys
from ask import title

tests = json.load(open(sys.argv[1]))
known = json.load(open("work/scores.json"))


def scores(path):
    names = json.load(open(path))
    hashes = {d["id"]: hashlib.md5(d["text"].encode()).hexdigest()[:8] for d in tests}
    return {i: known[f"{h}|{title(names[i])}"] if title(names.get(i) or "") else 0 for i, h in hashes.items()}


if __name__ == "__main__":
    groups = collections.defaultdict(list)
    for d in tests:
        groups[d["set"], d.get("key") or d["id"]].append(d["id"])
    groups = list(groups.values())
    kinds = {
        "good": lambda s: s >= 4,
        "usable": lambda s: s == 3,
        "bad": lambda s: 0 < s <= 2,
        "none": lambda s: s == 0,
    }
    all = {p: scores(p) for p in sys.argv[2:]}
    for which in ("all", "everyday"):
        ids = [d["id"] for d in tests if which == "all" or d["set"] == which]
        for p, s in all.items():
            line = " ".join(f"{k} {sum(f(s[i]) for i in ids) / len(ids):5.1%}" for k, f in kinds.items())
            print(f"{which:9} {os.path.basename(p)[:-5]:22} n={len(ids)} {line}")
    print(len(groups), "groups")
    r = random.Random(1)
    ours = all[sys.argv[2]]
    for p in sys.argv[3:]:
        for k in ("good", "bad"):
            f = kinds[k]
            d = [(sum(f(ours[i]) - f(all[p][i]) for i in g), len(g)) for g in groups]
            means = []
            for _ in range(4000):
                x = r.choices(d, k=len(d))
                means.append(sum(a for a, _ in x) / sum(n for _, n in x))
            means.sort()
            whole = sum(a for a, _ in d) / sum(n for _, n in d)
            print(
                f"{k:5} ours - {os.path.basename(p)[:-5]:22} {whole:+6.1%}  95%: {means[100]:+.1%} to {means[3899]:+.1%}"
            )
