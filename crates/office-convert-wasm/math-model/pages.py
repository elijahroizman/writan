"""Pages of prose with formulas in it: each character with the number of the formula it's in."""

import re, json, random, pickle, subprocess, tempfile, shutil, argparse, sys
from pathlib import Path
from concurrent.futures import ProcessPoolExecutor
import pypdfium2 as pdfium
from make import FONTS, TEX, label, read_page

MATH = re.compile(r"\$([^$]{1,300})\$")


def esc(t):
    return re.sub(
        r"([&%#_])", r"\\\1", t.replace("\\&", "&").replace("\\%", "%").replace("\\#", "#").replace("\\_", "_")
    )


def dress(t, rng):
    """Words set apart as papers do: slanted, bold, small capitals, code, quoted or in capitals."""
    w = t.split(" ")
    i = 0
    out = []
    while i < len(w):
        r = rng.random()
        n = rng.choice([1, 1, 1, 2, 3, 5])
        s = " ".join(w[i : i + n])
        plain = re.fullmatch(r"[A-Za-z0-9 ,.;:()'-]+", s) is not None
        if plain and r < 0.09:
            c = rng.random()
            m = (
                "emph"
                if c < 0.45
                else "textbf"
                if c < 0.62
                else "textsc"
                if c < 0.78
                else "texttt"
                if c < 0.88
                else "textit"
                if c < 0.95
                else "textsf"
            )
            out.append("\\%s{%s}" % (m, s))
            i += n
        elif plain and r < 0.10:
            out.append("``" + s + "''")
            i += n
        elif plain and r < 0.11:
            out.append(s.upper())
            i += n
        elif r < 0.115 and plain:
            out.append(
                rng.choice(
                    [
                        "\\textsc{and}",
                        "\\textsc{or}",
                        "\\textsc{not}",
                        "\\textsc{implies}",
                        "iff",
                        "\\textbf{T}",
                        "\\textbf{F}",
                        "\\textit{A}",
                        "(ii)",
                        "(tf)",
                        "[12]",
                        "3.",
                        "A",
                        "1.5",
                        "2010/9/8",
                        "0:40",
                        "\\#13",
                        "42\\%",
                    ]
                )
            )
        else:
            out.append(esc(w[i]))
            i += 1
    return " ".join(out)


def table(rng, words, forms):
    n, m = rng.randint(2, 6), rng.randint(2, 5)
    kind = rng.random()

    def cell():
        r = rng.random()
        if kind < 0.3:
            return rng.choice(["\\textbf{T}", "\\textbf{F}"])
        if r < 0.35:
            return "%.*f" % (rng.randint(0, 3), rng.uniform(0, 900))
        if r < 0.5 and forms:
            return forms.pop()
        return dress(" ".join(rng.sample(words, min(len(words), rng.randint(1, 3)))), rng)

    spec = ("|" if rng.random() < 0.3 else "").join("lcr"[rng.randrange(3)] for _ in range(m))
    head = " & ".join(
        (rng.choice([cell, lambda: "\\textbf{%s}" % rng.choice(words)]) if words else cell)()
        if rng.random() < 0.7 or not forms
        else forms.pop()
        for _ in range(m)
    )
    return "\\begin{center}\\begin{tabular}{%s}%s%s\\\\\\hline %s\\end{tabular}\\end{center}" % (
        spec,
        "\\hline " if rng.random() < 0.5 else "",
        head,
        "\\\\ ".join(" & ".join(cell() for _ in range(m)) for _ in range(n)),
    )


def rgb(k):
    return "%.4f %.4f %.4f" % ((k >> 16) / 255, ((k >> 8) & 255) / 255, (k & 255) / 255)


def paint(tex, k):
    return re.sub(r"\\C\{\d+\}", lambda m: r"\pdfliteral direct{%s rg}" % rgb(k), tex)


def page(job):
    seed, paras, shows, font = job
    rng = random.Random(seed)
    k = 0
    body = []
    two = rng.random() < 0.3
    size = rng.choice(["10pt", "10pt", "11pt", "12pt"])
    old = rng.random() < 0.5
    head = (
        r"\documentclass[%s%s]{article}\usepackage[letterpaper,margin=%.2fin]{geometry}\usepackage{amsmath,mathtools,amssymb}"
        % (size, ",twocolumn" if two else "", rng.uniform(0.7, 1.5))
    )
    if re.search("stix|newtx|newpx|txfonts|pxfonts|libertin|mathdesign|kpfonts", FONTS[font][1]):
        head = head.replace(",amssymb", "")
    head += (
        FONTS[font][1]
        + r"\providecommand\mathbfcal[1]{\mathcal{#1}}\providecommand\mathbffrak[1]{\mathfrak{#1}}\providecommand\mathbfsf[1]{\mathsf{#1}}\providecommand\mathsfit[1]{\mathsf{#1}}\newtheorem{thm}{Theorem}[section]\newtheorem{prop}[thm]{Proposition}"
        + (r"\pagestyle{headings}" if rng.random() < 0.4 else "")
        + (
            r"\markright{"
            + dress(" ".join(re.sub(r"[^A-Za-z ]", "", "".join(x for q, x in paras[0] if q == "t")).split()[:5]), rng)
            + "}"
            if rng.random() < 0.0
            else ""
        )
        + r"\pdfcompresslevel0"
        + (r"\pdfgentounicode=0 " if old else "")
        + r"\begin{document}"
        + (
            r"\markboth{%s}{%s}"
            % ((" ".join(re.sub(r"[^A-Za-z ]", "", "".join(x for q, x in paras[0] if q == "t")).split()[:5]),) * 2)
            if rng.random() < 0.5
            else ""
        )
    )
    for parts in paras:
        out = []
        for kind, t in parts:
            if kind == "t":
                out.append(dress(t, rng))
            else:
                k += 1
                out.append("$" + paint(t, k) + r"$\pdfliteral direct{0 g}")
        t = "".join(out)
        r = rng.random()
        if r < 0.12:
            t = r"\begin{thm}" + t + r"\end{thm}"
        elif r < 0.18:
            t = r"\begin{prop}[Goldbach]" + t + r"\end{prop}"
        elif r < 0.26:
            t = r"\begin{enumerate}\item " + t + r"\end{enumerate}"
        elif r < 0.36:
            t = (
                r"\section{"
                + " ".join(re.sub(r"\W+", " ", "".join(x for q, x in parts if q == "t")).split()[: rng.randint(1, 6)])
                + "}"
                + t
            )
        elif r < 0.42:
            t = r"\noindent\textbf{Definition %d.%d.} " % (rng.randint(1, 9), rng.randint(1, 30)) + t
        elif r < 0.48:
            t += " See also (%d.%d), [%d, %d] and Section %d.%d for $n$ = 3 cases.".replace(
                "$n$ = 3", "%d" % rng.randint(2, 40)
            ) % tuple(rng.randint(1, 30) for _ in range(6))
        if rng.random() < 0.15:
            t += (
                "\\footnote{"
                + dress(
                    " ".join(re.sub(r"[^A-Za-z0-9 ,.]", "", "".join(x for q, x in parts if q == "t")).split()[:14]), rng
                )
                + ".}"
            )
        body.append(t)
        if rng.random() < 0.22:
            words = [
                w for w in re.sub(r"[^A-Za-z ]", "", "".join(x for q, x in parts if q == "t")).split() if len(w) < 12
            ] or ["a"]
            forms = []
            for q, x in parts:
                if q == "m" and len(x) < 200:
                    k += 1
                    forms.append("$" + paint(x, k) + r"$\pdfliteral direct{0 g}")
            body.append(table(rng, words, forms))
        if shows and rng.random() < 0.6:
            s = shows.pop()
            k += 1
            body.append(
                (r"\begin{equation}%s\end{equation}" if rng.random() < 0.6 else r"\[%s\]")
                % (paint(s, k) + r"\pdfliteral direct{0 g}")
            )
    d = Path(tempfile.mkdtemp(dir="/dev/shm"))
    try:
        (d / "a.tex").write_text(head + "\n\n".join(body) + (r"\pdfgentounicode=0 " if old else "") + r"\end{document}")
        subprocess.run(
            [str(TEX / "pdflatex") if TEX else "pdflatex", "-interaction=batchmode", "a.tex"],
            cwd=d,
            capture_output=True,
            timeout=120,
        )
        if not (d / "a.pdf").exists():
            return font, []
        out = []
        for p in pdfium.PdfDocument(str(d / "a.pdf")):
            cs, _ = read_page(p)
            if len(cs) > 80 and all(q[9] <= k for q in cs):
                out.append(cs)
        return font, out
    except Exception as e:
        return font, []
    finally:
        shutil.rmtree(d, ignore_errors=True)


if __name__ == "__main__":
    a = argparse.ArgumentParser()
    a.add_argument("--out", required=True)
    a.add_argument("--n", type=int, default=20000)
    a.add_argument("--skip", type=int, default=0)
    a.add_argument("--shows", default="data/train.parquet")
    a = a.parse_args()
    import pyarrow.parquet as pq

    rng = random.Random(a.skip + 5)
    docs = []
    forms = []
    with open("data/abs.jsonl") as f:
        for i, l in enumerate(f):
            if i < a.skip:
                continue
            if len(docs) >= a.n:
                break
            try:
                t = json.loads(l)["abstract"]
            except Exception:
                continue
            t = re.sub(r"\s+", " ", t).strip().replace("$$", "$")
            if t.count("$") % 2 or ("$" not in t and rng.random() < 0.75) or re.search(r"[^\x00-\x7f]", t):
                continue
            parts = []
            last = 0
            ok = True
            for m in MATH.finditer(t):
                if m.start() > last:
                    parts.append(("t", t[last : m.start()]))
                parts.append(("m", len(forms)))
                forms.append("$" + m.group(1))
                last = m.end()
            parts.append(("t", t[last:]))
            if any(k == "t" and re.search(r"[\\{}^~$]", x) for k, x in parts):
                forms = forms[: min([x for k, x in parts if k == "m"], default=len(forms))]
                continue
            docs.append(parts)
    # The labeler leaves lines out, so number them first.
    got = {}
    import os

    chunk = [f + r"\qquad" for f in forms]
    r, _ = label(chunk) if False else (None, None)
    p = subprocess.run(
        [str(Path(__file__).resolve().parent / "label/target/release/label"), "-v"],
        input="\n".join(forms),
        capture_output=True,
        text=True,
    )
    bad = set(l.split(": ", 1)[1] for l in p.stderr.splitlines() if ": " in l and not l.startswith(("thread", "note")))
    good = iter(p.stdout.splitlines())
    lab = []
    for f in forms:
        lab.append(None if f.lstrip("$") in bad else next(good).split("\t")[0])
    docs = [[(k, x if k == "t" else lab[x]) for k, x in d] for d in docs if all(k == "t" or lab[x] for k, x in d)]
    s = pq.read_table(a.shows).column("formula").to_pylist()
    rng.shuffle(s)
    s, _ = label([x for x in s[: a.n] if len(x) < 500])
    s = [x[0] for x in s if len(x[2]) < 90]
    pick = [f for f, (w, _) in FONTS.items() for _ in range(w)]
    jobs = []
    i = 0
    while i < len(docs):
        n = rng.randint(2, 6)
        jobs.append((a.skip + i, docs[i : i + n], [s[(i * 3 + j) % len(s)] for j in range(n)], rng.choice(pick)))
        i += n
    pages = []
    with ProcessPoolExecutor(16) as ex:
        for font, ps in ex.map(page, jobs, chunksize=4):
            pages += [(font, p) for p in ps]
    pickle.dump(pages, open(a.out, "wb"))
    print(len(docs), "texts", len(jobs), "documents", len(pages), "pages", sum(len(p) for _, p in pages), "characters")
