"""testset.py <data> <out.json> [tests to leave out ...]: what the names are compared on: the invented documents, and others kept out of training."""

import json, os, pickle, random, re, sys, collections
import prep

HERE = os.path.dirname(os.path.abspath(__file__))


def written(path):
    """Invented documents of the kinds people write."""
    for b in re.split(r"(?m)^@@ ", open(path).read())[1:]:
        h, t = b.split("\n", 1)
        i, k, l = h.split()
        yield dict(id=i, kind=k, lang=l, set="everyday", text=t.strip(), title=None, type=i)


if __name__ == "__main__":
    idf, heads, test = pickle.load(open(sys.argv[1] + ".test.pkl", "rb"))
    prep.HEADS.update(heads)
    old = {d["title"] for p in sys.argv[3:] for d in json.load(open(p)) if d["title"]}
    r = random.Random(11 + len(old))
    r.shuffle(test)
    out = list(written(f"{HERE}/documents.txt"))
    test = [d for d in test if d["title"] not in old]
    for src, most, key in (
        ("gov", 80, "type"),
        ("news", 54, "lang"),
        ("mail", 70, "lang"),
        ("paper", 24, "type"),
        ("school", 36, "type"),
    ):
        ds = [d for d in test if d["src"] == src]
        by = collections.defaultdict(list)
        for d in ds:
            by[d[key]].append(d)
        take = []
        while len(take) < most and any(by.values()):
            for k in sorted(by):
                if by[k] and len(take) < most:
                    take.append(by[k].pop())
        for n, d in enumerate(take):
            rr = random.Random(f"{src}{n}")
            t = prep.shape(d, rr)
            m = list(re.finditer(r"\S+", t))
            cap = 250 if not prep.DENSE.search(t[:200]) else None
            t = t[:500] if cap is None else t[: m[249].end()] if len(m) > 250 else t
            out.append(
                dict(id=f"{src}-{n}", kind="docx", lang=d["lang"], set=src, text=t, title=d["title"], type=d["type"])
            )
    json.dump(out, open(sys.argv[2], "w"), ensure_ascii=False, indent=1)
    print(collections.Counter(d["set"] for d in out), collections.Counter(d["lang"] for d in out))
