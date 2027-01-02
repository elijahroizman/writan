"""A document's words as the model sees them. `crates/office-convert-wasm/src/name.rs` does the same: change both, and train again."""

import re

START = 12000  # letters read
MOST = 448  # words read
LONGEST = 48  # words in a name, or letters in a script without spaces
BUCKETS = 8192
WIDEST = 80  # letters in a name
HASHES = 4
FEATS = 26
DENSE = re.compile(r"[\u0e00-\u0e7f\u3040-\u30ff\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff]")
MARK = re.compile(r"^\s*(?:(#{1,6})\s+|([-*+•])\s+|([0-9]{1,3}[.)])\s+|(>)\s?|(\|))")
SLIDE = re.compile(r"^Slide [0-9]+(?::\s*|$)")
OPEN = "\"'“”‘’«»„([{¿¡「『（【<"
CLOSE = "\"'“”‘’«»)]}」』）】>.,;:!?…。、，；：！？"


def fnv(s):
    h = 2166136261
    for b in s.encode():
        h = ((h ^ b) * 16777619) & 0xFFFFFFFF
    return h


def lines(text):
    """(kind, words) for each line: kind 0 text, 1-3 heading, 4 list, 5 numbered, 6 quote, 7 table, 8 bold."""
    for raw in text[:START].split("\n"):
        line, kind = raw.strip(), 0
        if not line or re.fullmatch(r"[\s|:*_=\-]+", line) or line.startswith("```"):
            yield None
            continue
        m = MARK.match(line)
        if m:
            kind = min(len(m[1]), 3) if m[1] else 4 if m[2] else 5 if m[3] else 6 if m[4] else 7
            if kind != 7:
                line = line[m.end() :]
        if kind in (1, 2, 3):
            line = SLIDE.sub("", line, count=1)
        if kind == 7:
            for cell in line.strip("|").split("|"):
                if cell.strip():
                    yield 7, clean(cell.strip())
            continue
        if kind == 0 and re.fullmatch(r"\*\*[^*]+\*\*:?", line):
            kind = 8
        line = clean(line)
        if line:
            yield kind, line


def clean(s):
    s = re.sub(r"!?\[([^\]]*)\]\([^)]*\)", r"\1", s)
    return re.sub(r"\*\*|__|~~|`|(?<!\w)[*_]|[*_](?!\w)", "", s).strip()


def words(line):
    """Words, or in a script without spaces, every letter."""
    out = []
    for m in re.finditer(r"\S+", line):
        w, a = m[0], m.start()
        if not DENSE.search(w):
            out.append((a, m.end()))
            continue
        i = 0
        while i < len(w):
            j = i + 1
            if not DENSE.match(w[i]):
                while j < len(w) and not DENSE.match(w[j]):
                    j += 1
            out.append((a + i, a + j))
            i = j
    return out


def bare(w):
    return w.lstrip(OPEN).rstrip(CLOSE).lower()


def read(text):
    """Words with what the model is told of each, as (line text, start, end, line number, hashes, features)."""
    out, gap, n = [], 1.0, 0
    for l in lines(text):
        if l is None:
            gap = 1.0
            continue
        kind, line = l
        ws = words(line)
        for k, (a, b) in enumerate(ws):
            w = line[a:b]
            c = bare(w)
            f = [0.0] * FEATS
            f[kind] = 1.0
            f[9] = gap
            f[10] = float(k == 0)
            f[11] = float(k == len(ws) - 1)
            f[12] = min(k, 30) / 30
            f[13] = min(len(ws), 40) / 40
            f[14] = min(n, 40) / 40
            f[15] = float(n == 0)
            core = w.lstrip(OPEN)
            f[16] = float(core[:1].isupper())
            f[17] = float(len(c) > 1 and core.upper() == core and core.lower() != core)
            f[18] = float(any("0" <= ch <= "9" for ch in w))
            f[19] = float(w[-1] in ".!?。！？…")
            f[20] = float(w[-1] in ",;、，；")
            f[21] = float(w[-1] in ":：")
            f[22] = float(w[0] in OPEN)
            f[23] = min(len(c), 16) / 16
            hs = (
                fnv("w" + c) % BUCKETS,
                fnv("p" + c[:4]) % BUCKETS,
                fnv("s" + c[-3:]) % BUCKETS,
                fnv("m" + c[1:5]) % BUCKETS,
            )
            out.append([line, a, b, n, hs, f, c])
            if len(out) >= MOST:
                break
        gap = 0.0
        n += 1
        if len(out) >= MOST:
            break
    count = {}
    for t in out:
        count[t[6]] = count.get(t[6], 0) + 1
    for t in out:
        t[5][24] = min(count[t[6]] - 1, 8) / 8
        t[5][25] = min(len(out), MOST) / MOST
    return out


def name(toks, i, j):
    """The words from i to j as a name."""
    s = toks[i][0][toks[i][1] : toks[j][2]]
    s = s.lstrip(OPEN if s.count("(") <= s.count(")") and s[0] != "(" else "\"'“”‘’«»„").rstrip(".,;:。、，；： ")
    for a, b in ("()", "“”", "«»", "「」", "『』", "（）"):
        if s.endswith(b) and a not in s:
            s = s[:-1]
    return re.sub(r"\s+", " ", s).strip()


def fits(toks, i, j):
    """Whether the words from i to j can be a name: with letters, no address, and not too long."""
    s = toks[i][0][toks[i][1] : toks[j][2]]
    return (
        len(s) <= WIDEST
        and not re.search(r"@|://|www\.", s)
        and sum(c.isalpha() for c in s) >= (2 if DENSE.search(s) else 3)
    )


def whole(toks, i, j):
    """In a script without spaces a phrase can end inside a word, so one that's most of its line is the line."""
    if not DENSE.search(toks[i][0][toks[i][1] : toks[j][2]]):
        return i, j
    a, b = i, j
    while a and toks[a - 1][3] == toks[i][3]:
        a -= 1
    while b + 1 < len(toks) and toks[b + 1][3] == toks[i][3]:
        b += 1
    return (a, b) if (j - i + 1) * 10 >= (b - a + 1) * 7 and fits(toks, a, b) else (i, j)


def choose(toks, p):
    """The phrase that most overlaps what the network thinks likely, and how much. `p` has how likely each (first word, length) is."""
    top = [(p[k].item(), *divmod(k, LONGEST)) for k in p.topk(min(40, len(p))).indices.tolist()]
    # One as long as the limit was cut off by it.
    top = [(v, i, i + d) for v, i, d in top if v > 1e-6 and d + 1 < LONGEST and fits(toks, i, i + d)]
    best = (0.0, None)
    for _, i, j in top:
        s = sum(v * 2 * max(0, min(j, b) - max(i, a) + 1) / (j - i + 1 + b - a + 1) for v, a, b in top)
        if s > best[0]:
            best = (s, (i, j))
    return (best[0], whole(toks, *best[1])) if best[1] else best
