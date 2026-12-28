"""Formulas -> PDFs in many fonts -> symbols with boxes, and what to write for them.
make.py <parquet...> --out shards --n N : one pickle per document."""

import sys, os, re, subprocess, random, pickle, argparse, tempfile, shutil, ctypes
from pathlib import Path
from concurrent.futures import ProcessPoolExecutor
import pypdfium2 as pdfium, pypdfium2.raw as c

HOME = Path.home()
TEX = next((HOME / ".cache/texlive/bin").glob("*"), None)
HERE = Path(__file__).resolve().parent
ALLOLD = bool(os.environ.get("ALLOLD"))
FONTS = {  # weight, preamble
    "cm": (10, ""),
    "cmt1": (2, r"\usepackage[T1]{fontenc}"),
    "lm": (4, r"\usepackage[T1]{fontenc}\usepackage{lmodern}"),
    "ptmx": (3, r"\usepackage{mathptmx}"),
    "newtx": (5, r"\usepackage{newtxtext}\usepackage{newtxmath}"),
    "tx": (3, r"\usepackage{txfonts}"),
    "newpx": (2, r"\usepackage{newpxtext}\usepackage{newpxmath}"),
    "px": (1, r"\usepackage{pxfonts}"),
    "pazo": (2, r"\usepackage{mathpazo}"),
    "kp": (1, r"\usepackage{kpfonts}"),
    "fourier": (1, r"\usepackage{fourier}"),
    "euler": (1, r"\usepackage{eulervm}"),
    "arev": (1, r"\usepackage{arev}"),
    "stix": (2, r"\usepackage{stix}"),
    "stix2": (2, r"\usepackage{stix2}"),
    "libertine": (1, r"\usepackage{libertinus-type1}\usepackage{libertinust1math}"),
    "charter": (1, r"\usepackage[bitstream-charter]{mathdesign}"),
    "utopia": (1, r"\usepackage[adobe-utopia]{mathdesign}"),
    "cmbright": (1, r"\usepackage{cmbright}"),
}


def tex_doc(items, font, rng):
    old = rng.random() < 0.5
    size = rng.choice(["10pt", "10pt", "11pt", "12pt"])
    head = (
        r"\documentclass[%s]{article}\usepackage[paperwidth=60in,paperheight=14in,margin=1in]{geometry}\usepackage{amsmath,mathtools}"
        % size
    )
    if not any(
        k in FONTS[font][1]
        for k in (
            "stix",
            "newtx",
            "newpx",
            "txfonts",
            "pxfonts",
            "libertin",
            "mathdesign",
            "kpfonts",
            "fourier",
            "arev",
        )
    ):
        head += r"\usepackage{amssymb}"
    elif any(k in FONTS[font][1] for k in ("fourier", "arev", "ptmx")):
        head += r"\usepackage{amssymb}"
    head += (
        FONTS[font][1]
        + r"\pagestyle{empty}\parindent0pt\providecommand\mathbfcal[1]{\mathcal{#1}}\providecommand\mathbffrak[1]{\mathfrak{#1}}\providecommand\mathbfsf[1]{\mathsf{#1}}\providecommand\mathsfit[1]{\mathsf{#1}}\providecommand\mathbfsfit[1]{\mathsf{#1}}\pdfcompresslevel0\begin{document}\setbox0\hbox{$x^{x^x}$}"
    )
    body = []
    at = 1
    first = []
    for tex, target, syms, display in items:
        first.append(at)
        n = len(syms)

        def col(m, a=at):
            k = a + int(m.group(1))
            r, g, b = k >> 16, (k >> 8) & 255, k & 255
            return r"\pdfliteral direct{%.4f %.4f %.4f rg}" % (r / 255, g / 255, b / 255)

        t = re.sub(r"\\C\{(\d+)\}", col, tex)
        body.append((r"$\displaystyle " + t + "$" if display else "$" + t + "$") + r"\pdfliteral direct{0 g}\newpage")
        at += n
    return head + "\n".join(body) + (r"\pdfgentounicode=0 " if old or ALLOLD else "") + r"\end{document}", first


def read_page(page, links=False):
    """What Writan's PDF worker sees of a page: its characters and thin boxes, in points from the top left."""
    tp = c.FPDFText_LoadPage(page.raw)
    H = page.get_height()
    n = c.FPDFText_CountChars(tp)
    out = []
    l, r, b, t, x, y = [ctypes.c_double() for _ in range(6)]
    col = [ctypes.c_uint() for _ in range(4)]
    buf = ctypes.create_string_buffer(256)
    m = c.FS_MATRIX()
    names = {}
    for i in range(n):
        u = c.FPDFText_GetUnicode(tp, i)
        if u in (13, 10, 32, 0xA0, 9) or 0xFE00 <= u <= 0xFE0F or c.FPDFText_IsGenerated(tp, i) == 1:
            continue
        if 0xDC00 <= u < 0xE000:
            if out and 0xD800 <= out[-1][7] < 0xDC00:
                out[-1][7] = 0x10000 + ((out[-1][7] - 0xD800) << 10) + (u - 0xDC00)
            continue
        if not c.FPDFText_GetCharBox(tp, i, l, r, b, t):
            continue
        c.FPDFText_GetCharOrigin(tp, i, x, y)
        c.FPDFText_GetFillColor(tp, i, *col)
        o = c.FPDFText_GetTextObject(tp, i)
        k = ctypes.addressof(o.contents) if o else 0
        if k not in names:
            f = c.FPDFTextObj_GetFont(o)
            c.FPDFFont_GetBaseFontName(f, buf, 256)
            names[k] = re.sub(r"^([A-Z]{6}\+)+", "", buf.value.decode("latin1"))
        s = c.FPDFText_GetFontSize(tp, i)
        c.FPDFText_GetMatrix(tp, i, m)
        s *= (m.c**2 + m.d**2) ** 0.5 or 1
        out.append(
            [
                l.value,
                H - t.value,
                r.value,
                H - b.value,
                x.value,
                H - y.value,
                s,
                u,
                names[k],
                (col[0].value << 16) | (col[1].value << 8) | col[2].value,
            ]
        )
    c.FPDFText_ClosePage(tp)
    rules = []
    fl = [ctypes.c_float() for _ in range(4)]
    for i in range(c.FPDFPage_CountObjects(page.raw)):
        o = c.FPDFPage_GetObject(page.raw, i)
        if c.FPDFPageObj_GetType(o) != 2:
            continue
        c.FPDFPageObj_GetBounds(o, *fl)
        a, bb, rr, tt = [v.value for v in fl]
        if min(rr - a, tt - bb) > 4:
            continue
        c.FPDFPageObj_GetFillColor(o, *col)
        rules.append([a, H - tt, rr, H - bb, (col[0].value << 16) | (col[1].value << 8) | col[2].value])
    return out, rules


def document(job):
    seed, items, font = job
    rng = random.Random(seed)
    src, first = tex_doc(items, font, rng)
    d = Path(tempfile.mkdtemp(dir="/dev/shm"))
    out = []
    stats = [0, 0]
    try:
        (d / "a.tex").write_text(src)
        subprocess.run(
            [str(TEX / "pdflatex") if TEX else "pdflatex", "-interaction=batchmode", "a.tex"],
            cwd=d,
            capture_output=True,
            timeout=240,
        )
        log = (d / "a.log").read_text("latin1") if (d / "a.log").exists() else ""
        if not (d / "a.pdf").exists():
            return font, out, log[-600:]
        pdf = pdfium.PdfDocument(str(d / "a.pdf"))
        pages = [read_page(p) for p in pdf]
        chars = {}
        for cs, rs in pages:
            for q in cs:
                chars.setdefault(q[9], []).append(q)
            for q in rs:
                chars.setdefault(q[4], []).append(q[:4] + [None, None, 0, 0, "rule", q[4]])
        for (tex, target, syms, display), a in zip(items, first):
            got = [chars.get(a + k, []) for k in range(len(syms))]
            if any(not g for g in got):
                stats[0] += 1
                continue
            out.append((tex, target, syms, display, got))
            stats[1] += 1
        return font, out, stats
    except Exception as e:
        return font, out, repr(e)
    finally:
        shutil.rmtree(d, ignore_errors=True)


def label(lines):
    p = subprocess.run(
        [str(HERE / "label/target/release/label")], input="\n".join(lines), capture_output=True, text=True
    )
    r = []
    for l in p.stdout.splitlines():
        t, o, s, d = l.split("\t")
        r.append((t, o.split(), s.split(), d == "1"))
    return r, p.stderr.strip()


if __name__ == "__main__":
    a = argparse.ArgumentParser()
    a.add_argument("src", nargs="+")
    a.add_argument("--out", required=True)
    a.add_argument("--n", type=int, default=2000)
    a.add_argument("--skip", type=int, default=0)
    a.add_argument("--per", type=int, default=100)
    a.add_argument("--workers", type=int, default=18)
    a.add_argument("--font")
    a = a.parse_args()
    import pyarrow.parquet as pq

    rows = []
    for f in a.src:
        t = pq.ParquetFile(f)
        col = (
            "formula"
            if "formula" in t.schema.names
            else ("latex_formula" if "latex_formula" in t.schema.names else t.schema.names[-1])
        )
        for b in t.iter_batches(20000, columns=[col]):
            rows += b.column(0).to_pylist()
            if len(rows) > a.skip + a.n:
                break
    rng = random.Random(a.skip + 1)
    rows = rows[a.skip : a.skip + a.n]
    rows = [
        re.sub(r"\s+", " ", re.sub(r"\\(label|tag)\s*\{[^}]*\}|\\(nonumber|notag)", "", r or "")).strip().strip("$")
        for r in rows
    ]
    rows = [("$" if rng.random() < 0.35 else "") + r for r in rows if 0 < len(r) < 900]
    items, err = label(rows)
    print(err, flush=True)
    rng.shuffle(items)
    pick = [f for f, (w, _) in FONTS.items() for _ in range(w)]
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    jobs = [(a.skip + i, items[i : i + a.per], a.font or rng.choice(pick)) for i in range(0, len(items), a.per)]
    tot = {}
    with ProcessPoolExecutor(a.workers) as ex:
        for k, (font, got, st) in enumerate(ex.map(document, jobs)):
            pickle.dump((font, got), open(out / f"{a.skip + k * a.per:08d}.pkl", "wb"))
            s = tot.setdefault(font, [0, 0])
            s[0] += len(got)
            s[1] += len(jobs[k][1])
            if not got:
                print(font, str(st)[-300:], flush=True)
    print({f: f"{x}/{y}" for f, (x, y) in sorted(tot.items())})
