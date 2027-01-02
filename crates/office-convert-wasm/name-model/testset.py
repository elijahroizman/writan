"""testset.py <data> <out.json> [tests to leave out ...]: what the names are compared on: the invented documents, and others kept out of training that aren't much like one in it. Each is there as it is at 250 words, and in <out>-60.json at 60."""

import json, os, pickle, random, re, sys, collections
import prep

HERE = os.path.dirname(os.path.abspath(__file__))


def written(path):
    """Invented documents of the kinds people write."""
    for b in re.split(r"(?m)^@@ ", open(path).read())[1:]:
        h, t = b.split("\n", 1)
        i, k, l = h.split()
        yield dict(id=i, kind=k, lang=l, set="everyday", text=t.strip(), title=None, type=i)


def pieces(text):
    """Every run of eight words, or of sixteen letters where there are no spaces."""
    w, n = (text[:3000], 16) if prep.DENSE.search(text[:200]) else (text[:5000].lower().split(), 8)
    return {hash(w[i : i + n] if n == 16 else " ".join(w[i : i + n])) for i in range(len(w) - n + 1)}


def copies(train, test):
    """The documents that share over a third of their text with one in training."""
    own = [pieces(d["text"]) for d in test]
    where = collections.defaultdict(list)
    for i, p in enumerate(own):
        for h in p:
            where[h].append(i)
    out = set()
    for l in open(train):
        hits = collections.Counter(i for h in pieces(json.loads(l)["text"]) for i in where.get(h, ()))
        out.update(i for i, n in hits.items() if n * 3 > len(own[i]))
    return out


def cut(text, n):
    """As it is when the app asks: n words in, where two letters of a script without spaces are one."""
    if prep.DENSE.search(text[:200]):
        return text[: n * 2]
    m = list(re.finditer(r"\S+", text))
    return text[: m[n - 1].end()] if len(m) > n else text


if __name__ == "__main__":
    idf, heads, test = pickle.load(open(sys.argv[1] + ".test.pkl", "rb"))
    prep.HEADS.update(heads)
    old = {d["title"] for p in sys.argv[3:] for d in json.load(open(p)) if d["title"]}
    r = random.Random(11 + len(old))
    r.shuffle(test)
    out = list(written(f"{HERE}/documents.txt"))
    test = [d for d in test if d["title"] not in old]
    alike = copies(sys.argv[1] + ".train.jsonl", test)
    test = [d for i, d in enumerate(test) if i not in alike]
    for src, most, key in (
        ("gov", 100, "type"),
        ("news", 60, "lang"),
        ("mail", 70, "lang"),
        ("paper", 24, "type"),
        ("school", 40, "type"),
    ):
        ds = [d for d in test if d["src"] == src]
        by = collections.defaultdict(list)
        for d in ds:
            by[d[key]].append(d)
        take, seen = [], collections.Counter()
        while len(take) < most and any(by.values()):
            for k in sorted(by):
                while by[k] and len(take) < most:
                    d = by[k].pop()
                    # A few of each subject: one book's chapters or one topic's emails are much alike.
                    if seen[d["key"]] < 4:
                        seen[d["key"]] += 1
                        take.append(d)
                        break
        for n, d in enumerate(take):
            rr = random.Random(f"{src}{n}")
            t = prep.shape(d, rr)
            t = cut(t, 250)
            out.append(
                dict(
                    id=f"{src}-{n}",
                    kind="docx",
                    lang=d["lang"],
                    set=src,
                    text=t,
                    title=d["title"],
                    type=d["type"],
                    key=d["key"],
                )
            )
    json.dump(out, open(sys.argv[2], "w"), ensure_ascii=False, indent=1)
    short = [{**d, "text": cut(d["text"], 60)} for d in out]
    json.dump(short, open(sys.argv[2][:-5] + "-60.json", "w"), ensure_ascii=False, indent=1)
    print(len(alike), "left out as too much like training")
    print(collections.Counter(d["set"] for d in out), collections.Counter(d["lang"] for d in out))
