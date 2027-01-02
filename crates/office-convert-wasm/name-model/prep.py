"""prep.py <out>: every source as documents a person might be writing, with the phrase that names each."""

import sys, json, re, html, random, bz2, glob, pickle, hashlib, collections, math, itertools, multiprocessing as mp
import xml.etree.ElementTree as ET
import numpy as np
from text import DENSE, LONGEST, bare, read, words

R = random.Random


def kept(key, part=0.03):
    """Whether it's only for the test."""
    return int(hashlib.md5(key.encode()).hexdigest()[:8], 16) / 2**32 < part


def html_md(t):
    t = re.sub(r"(?s)<(script|style|svg|figure).*?</\1>", "", t)
    t = re.sub(r"(?s)<(?:b|strong)[^>]*>(.*?)</(?:b|strong)>", r"**\1**", t)
    for n in range(1, 7):
        t = re.sub(
            rf"(?s)<h{n}[^>]*>\s*(.*?)\s*</h{n}>",
            lambda m: "\n\n" + "#" * n + " " + re.sub(r"<[^>]+>|\s+|\*\*", " ", m[1]).strip() + "\n\n",
            t,
        )
    t = re.sub(
        r"(?s)<tr[^>]*>(.*?)</tr>",
        lambda m: (
            "\n| "
            + " | ".join(
                re.sub(r"<[^>]+>|\s+", " ", c).strip() for c in re.findall(r"(?s)<t[hd][^>]*>(.*?)</t[hd]>", m[1])
            )
            + " |\n"
        ),
        t,
    )
    t = re.sub(r"<li[^>]*>\s*(?:<p>)?", "\n- ", t)
    t = re.sub(r"<br\s*/?>", "\n", t)
    t = re.sub(r"</(p|div|ul|ol|table|section)>", "\n\n", t)
    t = html.unescape(re.sub(r"<[^>]+>", "", t))
    return re.sub(r"\n[ \t]*(\n[ \t]*)+", "\n\n", re.sub(r"[ \t\xa0]+", " ", t)).strip()


def wiki_md(t):
    t = re.sub(r"(?s)<!--.*?-->|<ref[^>/]*>.*?</ref>|<ref[^>]*/>|<gallery.*?</gallery>|\{\|.*?\|\}", "", t)
    for _ in range(4):
        t = re.sub(r"(?s)\{\{[^{}]*\}\}", "", t)
    t = re.sub(r"(?s)\[\[[^\[\]|:]+:(?:[^\[\]]|\[\[[^\]]*\]\])*\]\]", "", t)
    t = re.split(
        r"(?m)^==+\s*(?:Sources?|Quellen?|Fuentes?|Fonti?|Fontes?|Źródł[ao]|Bron(?:nen)?|来源|來源|消息来源|情報源|出典|Related news|Sister links|Ver também|Véase también|Themenverwandt\w*|External links|Zobacz też)",
        t,
    )[0]
    t = re.sub(r"\[\[(?:[^|\]]*\|)?([^\]]*)\]\]", r"\1", t)
    t = re.sub(r"\[https?://\S+\s?([^\]]*)\]", r"\1", t)
    t = re.sub(r"(?m)^(=+)\s*(.*?)\s*=+\s*$", lambda m: "#" * len(m[1]) + " " + m[2], t)
    t = t.replace("'''", "**").replace("''", "")
    t = re.sub(r"(?m)^\*+\s*", "- ", html.unescape(re.sub(r"<[^>]+>", "", t)))
    return re.sub(r"\n{2,}", "\n\n", re.sub(r"(?m)^[ \t:;]+", "", t)).strip()


def news(path):
    lang = path.split("/")[-1][:2]
    out = []
    for _, e in ET.iterparse(bz2.open(path), events=("end",)):
        if e.tag.endswith("}page"):
            g = lambda k: next((x.text for x in e.iter() if x.tag.endswith("}" + k)), None)
            if g("ns") == "0" and not any(x.tag.endswith("}redirect") for x in e):
                t = wiki_md(g("text") or "")
                if len(t) > 250:
                    title = re.sub(r"^\d{4}[-年]\S*\s*|\s*\(\d+\)$", "", g("title"))
                    out.append(dict(title=title, text=t[:6000], lang=lang, type="news", src="news", key=g("title")))
            e.clear()
    R(3).shuffle(out)
    return out[:13000]


def mail():
    for l in (l for p in sorted(glob.glob("data/mail-*.jsonl")) for l in open(p) if l.endswith("}\n")):
        d = json.loads(l)
        t = re.sub(r"^(?:(?:re|fw|fwd|aw|wg)\s*:\s*)+", "", d["title"], flags=re.I)
        t = re.sub(r"\s*[\(\[][^)\]]*\d{2,}[^)\]]*[\)\]]\s*$", "", t).strip()
        d["title"], d["key"] = t, d["type"]
        x = re.split(r"(?m)^(?:-{5,}|_{5,}|>|From: |Von: |De: )", d["text"])[0].replace("\r", "")
        d["text"] = x[:5000]
        d["type"] = "mail"
        if len(x) > 200:
            yield d


def gov():
    seen = set()
    for l in (l for l in open("data/gov.jsonl") if l.endswith("}\n")):
        d = json.loads(l)
        d["text"] = html_md(d["text"])[:7000]
        d["key"] = d.pop("parent", None) or d["title"]
        if len(d["text"]) > 250 and d["text"][:300] not in seen:
            seen.add(d["text"][:300])
            yield d


def school():
    import gzip

    for p in sorted(glob.glob("data/school/*.json*")):
        for l in gzip.open(p, "rt") if p.endswith("gz") else open(p):
            d = json.loads(l)
            m = d["metadata"]
            if not re.search(r"Public Domain|CC0|licenses/by/", m["license"]):
                continue
            title = re.sub(r"^[0-9A-Z]{0,3}[0-9.]*[.:]\s*|\s*\((?:Exercises?|Summary)\)$", "", m["title"]).strip()
            t = re.sub(r"Last updated Save as PDF.*?Page ID \d+|\\\\[()\[\]]", "", d["text"])
            if t.startswith(m["title"]):
                t = t[len(m["title"]) :].strip()
            t = re.sub(r"\n(?=[^\n])", "\n\n", t)
            if len(t) > 300 and len(title) > 4:
                yield dict(
                    title=title,
                    text=t[:6000],
                    lang="en",
                    type="school",
                    src="school",
                    key=m.get("book_url") or m["title"],
                )


PAPERS = r"invoice|rechnung|factur|fattura|fatura|faktur|bill|statement|order|quot|angebot|receipt|beleg|recibo|payslip|certificate|notice|reminder|mahnung|policy|report|timesheet|credit|delivery|packing|請求|見積|領収|証明|報告|発票|发票|报价|收据|证书|报告|单"


def papers():
    import pyarrow.parquet as pq

    for p in sorted(glob.glob("data/pdf-*.parquet")):
        t = pq.read_table(p, columns=["theme", "lang", "number", "issuer", "scanned", "text"]).to_pylist()
        left = collections.Counter()
        for r in t:
            if (
                r["scanned"]
                or not r["text"]
                or left[r["theme"], r["lang"] == "en"] >= (130 if r["lang"] == "en" else 170)
            ):
                continue
            left[r["theme"], r["lang"] == "en"] += 1
            ls = [x.strip() for x in r["text"].split("\n") if x.strip()]
            own = [
                x
                for x in ls
                if r["number"] in x
                and 2 <= len(x.split()) <= 7
                and re.search(r"[^\W\d]{3}", x.replace(r["number"], ""))
                and not x.rstrip().endswith(":")
            ]
            # What sort of paper it is and its number, without codes and dates after them.
            own = [re.split(r"\s+·\s+", x)[0] for x in own]
            own = [x for x in own if r["number"] in x and re.search(PAPERS, x, re.I)]
            yield dict(
                title=min(own, key=len) if own else "",
                text="\n".join(ls)[:4000],
                lang=r["lang"],
                type=r["theme"],
                src="paper",
                key=r["issuer"],
            )


IDF = {}


def weigh(w):
    return IDF.get(w, 1.0)


def grams(s):
    return [bare(s[a:b]) for a, b in words(s) if bare(s[a:b])]


def spans(toks, title):
    """Each phrase that names the document, and how well: how many of the title's words it has, and few others."""
    want = collections.Counter(grams(title))
    total = sum(weigh(w) * n for w, n in want.items())
    if not total:
        return []
    ends = [grams(title)[0], grams(title)[-1]]
    out = []
    n = len(toks)
    for i in range(n):
        if toks[i][6] not in want:
            continue
        have, size, hit = collections.Counter(), 0.0, 0.0
        for j in range(i, min(n, i + LONGEST)):
            if toks[j][3] != toks[i][3]:
                break
            w = toks[j][6]
            if not w:
                continue
            have[w] += 1
            size += weigh(w)
            if have[w] <= want.get(w, 0):
                hit += weigh(w)
            if w in want and hit:
                # Not one that begins or ends with a word like "the", unless the title does.
                loose = sum(weigh(t) < 0.3 and t != u for t, u in ((toks[i][6], ends[0]), (w, ends[1])))
                out.append((2 * hit / (size + total) - 0.05 * loose, i, j))
    return out


def shape(d, r):
    """A document as somebody writes it: with its title on top in one of the ways people do that, or without."""
    t, title = d["text"], d["title"]
    if d["src"] == "paper":
        if r.random() < 0.5:
            t = "\n".join("| " + x.replace("|", " ") + " |" for x in t.split("\n"))
        return t
    if d["src"] == "mail":
        x = r.random()
        if x < 0.12:
            t = f"Subject: {title}\n\n{t}" if d["lang"] == "en" else f"{title}\n\n{t}"
        elif x < 0.2:
            t = f"**{title}**\n\n{t}"
        elif x < 0.24:
            t = f"# {title}\n\n{t}"
        return t
    x = r.random()
    if x < 0.14:
        t = f"# {title}\n\n{t}"
    elif x < 0.22:
        t = f"**{title}**\n\n{t}"
    elif x < 0.32:
        t = f"{title}\n\n{t}"
    elif x < 0.42:
        ps = [re.sub(r"^#+ |\*\*", "", p) for p in re.split(r"\n\n|(?<=[.。])\s", t) if len(p) > 3][:24]
        out, k = [f"## Slide 1: {title}" if r.random() < 0.7 else f"## Slide 1\n\n{title}"], 2
        while ps:
            m = r.randint(1, 4)
            head, ps = ps[: m + 1], ps[m + 1 :]
            out.append(
                f"## Slide {k}: {head[0]}\n\n" + "\n\n".join("- " + h for h in head[1:])
                if len(head[0]) < 70
                else f"## Slide {k}\n\n" + "\n\n".join("- " + h for h in head)
            )
            k += 1
        t = "\n\n".join(out)
    elif x < 0.47:
        g = r.choice(HEADS.get(d["lang"]) or HEADS["en"])
        t = f"# {g}\n\n{t}"
    return t


# Headings that name a kind of text and not the text.
FIRST = {
    "en": ["Introduction", "Overview", "Summary", "Notes", "Minutes", "Report", "Draft", "Background", "Agenda"],
    "de": ["Einleitung", "Übersicht", "Zusammenfassung", "Notizen", "Protokoll", "Bericht", "Entwurf"],
    "fr": ["Introduction", "Résumé", "Notes", "Compte rendu", "Rapport", "Sommaire"],
    "es": ["Introducción", "Resumen", "Notas", "Acta", "Informe", "Borrador"],
    "it": ["Introduzione", "Riassunto", "Appunti", "Verbale", "Relazione"],
    "pt": ["Introdução", "Resumo", "Notas", "Ata", "Relatório"],
    "nl": ["Inleiding", "Samenvatting", "Notities", "Notulen", "Verslag"],
    "pl": ["Wstęp", "Podsumowanie", "Notatki", "Protokół", "Raport"],
    "ja": ["はじめに", "概要", "メモ", "議事録", "報告書"],
    "zh": ["前言", "概述", "摘要", "会议记录", "报告"],
}
HEADS = collections.defaultdict(list)


def cut(t, r):
    """Names are asked for while a document is short."""
    n = r.choice([60, 80, 120, 200, 250, 250, 400, 700])
    m = list(re.finditer(r"\S+", t))
    if DENSE.search(t[:200]):
        return t[: n * 2]
    return t[: m[n - 1].end()] if len(m) > n else t


def work(a):
    d, seed = a
    r = R(seed)
    t = cut(shape(d, r), r)
    toks = read(t)
    if len(toks) < 12:
        return None
    s = spans(toks, d["title"]) if d["title"] else []
    best = max((x[0] for x in s), default=0)
    return (
        np.array([x[4] for x in toks], "u2"),
        (np.array([x[5] for x in toks], "f4") * 120).round().astype("u1"),
        np.array([x[3] for x in toks], "u2"),
        [(round(q, 3), i, j) for q, i, j in s if q >= max(0.3, best - 0.12)][:60],
        best,
        d["src"],
        d["lang"],
    )


PART = 2000


def one(a):
    """Reads one part of the documents and gives their arrays: nothing big is shared between processes."""
    path, where, seed = a
    out = []
    with open(path, "rb") as f:
        f.seek(where)
        for i in range(PART):
            l = f.readline()
            if not l:
                break
            x = work((json.loads(l), seed + i))
            if x:
                out.append(x)
    if not out:
        return None
    n = np.array([len(x[0]) for x in out], "i4")
    sp = [(k, *q) for k, x in enumerate(out) for q in x[3]]
    return (
        n,
        np.concatenate([x[0] for x in out]),
        np.concatenate([x[1] for x in out]),
        np.concatenate([x[2] for x in out]),
        np.array(sp, "f4").reshape(-1, 4),
        np.array([x[4] for x in out], "f4"),
        np.array([SRC.index(x[5]) for x in out], "u1"),
        np.array([x[6][:2] for x in out], "U2"),
    )


SRC = ["mail", "gov", "news", "paper", "school"]


def setup(idf, heads):
    IDF.update(idf)
    HEADS.update(heads)


if __name__ == "__main__":
    out = sys.argv[1]
    paths = sorted(glob.glob("data/*.xml.bz2"))
    df, heads, seen = collections.Counter(), collections.defaultdict(collections.Counter), collections.Counter()
    test = []
    with (
        open(out + ".train.jsonl", "w") as f,
        open(out + ".val.jsonl", "w") as g,
        mp.Pool(2, maxtasksperchild=1) as pool,
    ):
        for d in itertools.chain(mail(), gov(), school(), papers(), (d for p in pool.imap(news, paths, 1) for d in p)):
            seen[d["src"]] += 1
            k = kept(d["src"] + d["key"])
            (g if k else f).write(json.dumps(d, ensure_ascii=False) + "\n")
            if k:
                test.append(d)
            if seen[d["src"]] % 3 == 0:
                df.update(set(grams(d["text"][:1500])))
            m = re.match(r"#+ (.{3,50})\n", d["text"])
            if m:
                heads[d["lang"]][re.sub(r"^\d+[.)]?\s*", "", m[1])] += 1
    print(seen, flush=True)
    top = max(df.values())
    idf = {w: max(0.1, min(1.0, math.log(top / n) / math.log(top / 10))) for w, n in df.items() if n > 10}
    hs = {l: [h for h, n in c.most_common(40) if n >= 3] for l, c in heads.items()}
    hs = {l: hs.get(l) or [] for l in {*hs, *FIRST}}
    for l, v in FIRST.items():
        hs[l] = hs[l][:20] + v
    print({l: v[:8] for l, v in hs.items()}, len(idf), flush=True)
    pickle.dump((idf, hs, test), open(out + ".test.pkl", "wb"))
    del test, df, heads
    with mp.Pool(4, setup, (idf, hs)) as pool:
        for part, times in (("train", 2), ("val", 1)):
            at, k = [0], 0
            with open(f"{out}.{part}.jsonl", "rb") as f:
                for k, _ in enumerate(iter(f.readline, b""), 1):
                    if k % PART == 0:
                        at.append(f.tell())
            jobs = [(f"{out}.{part}.jsonl", a, t * 10**7 + i * PART) for t in range(times) for i, a in enumerate(at)]
            got = [x for x in pool.imap(one, jobs) if x]
            base = np.cumsum([0] + [len(x[0]) for x in got])
            for x, b in zip(got, base):
                x[4][:, 0] += b
            got = [list(x) for x in got]
            a = []
            for i in range(8):
                a.append(np.concatenate([x[i] for x in got]))
                for x in got:
                    x[i] = None
            np.savez(f"{out}.{part}.npz", n=a[0], h=a[1], x=a[2], l=a[3], s=a[4], best=a[5], src=a[6], lang=a[7])
            print(
                part,
                len(a[0]),
                {
                    s: (int((a[6] == i).sum()), round(float((a[5][a[6] == i] >= 0.55).mean()), 3))
                    for i, s in enumerate(SRC)
                },
                flush=True,
            )
