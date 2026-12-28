"""Pages with words, drawn lines and table cells, from PubTables-1M's page images and PDF annotations.
prep.py ann | words | lines <tar> | join"""

import io
import pickle
import subprocess
import sys
import tarfile
import time
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import numpy as np
import orjson

R = Path("raw")


def members(path):
    # Works on a download still in progress: stops where the file does.
    p = subprocess.Popen(
        ["pigz", "-dc", path] if subprocess.run(["which", "pigz"], capture_output=True).returncode == 0 else ["gzip", "-dc", path],
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
    )
    t = tarfile.open(fileobj=p.stdout, mode="r|")
    try:
        for m in t:
            if m.isfile():
                yield m.name.split("/")[-1], t.extractfile(m).read()
    except (tarfile.ReadError, EOFError):
        return


def ann_one(a):
    n, b = a
    out = []
    for t in orjson.loads(b):
        if t["split"] not in ("val", "test"):
            return []
        out.append(
            (
                f"{t['pmc_id']}_{t['pdf_page_index']}",
                dict(
                    ok=not t["exclude_for_structure"],
                    det=not t["exclude_for_detection"],
                    box=t["pdf_table_bbox"],
                    split=t["split"],
                    rows=np.array([r["pdf_row_bbox"] for r in t["rows"]], "f4"),
                    cols=np.array([c["pdf_column_bbox"] for c in t["columns"]], "f4"),
                    cells=[
                        (
                            min(c["row_nums"]),
                            min(c["column_nums"]),
                            len(c["row_nums"]),
                            len(c["column_nums"]),
                            *c["pdf_bbox"],
                            bool(c["pdf_text_content"].strip()),
                        )
                        for c in t["cells"]
                        if c["row_nums"] and c["column_nums"]
                    ],
                ),
            )
        )
    return out


def ann():
    pages = {}
    with ProcessPoolExecutor(12) as ex:
        for r in ex.map(ann_one, members(R / "PubTables-1M-PDF_Annotations.tar.gz"), chunksize=64):
            for k, t in r:
                pages.setdefault(k, []).append(t)
    pickle.dump(pages, open("ann.pkl", "wb"))
    print("pages", len(pages), "tables", sum(map(len, pages.values())))


def words_one(a):
    n, b = a
    d = orjson.loads(b)
    w = [x for x in d["words"] if x["text"].strip()]
    if not w:
        return n, None
    box = np.array([x["bbox"] for x in w], "f4")
    s = [x["text"].strip() for x in w]
    ch = np.array(
        [(min(255, len(t)), *(round(255 * sum(map(f, t)) / len(t)) for f in (str.isdigit, str.isalpha, str.isupper))) for t in s], "u1"
    )
    r = d["image_rect"][2] / d["pdf_page_rect"][2]
    return n[:-11], (np.array(d["pdf_page_rect"], "f4"), box / r, ch)


def words():
    keep = pickle.load(open("ann.pkl", "rb"))
    out = {}

    def need():
        for n, b in members(R / "PubTables-1M-Detection_Page_Words.tar.gz"):
            if n[:-11] in keep:
                yield n, b

    with ProcessPoolExecutor(12) as ex:
        for k, v in ex.map(words_one, need(), chunksize=64):
            if v is not None:
                out[k] = v
    pickle.dump(out, open("words.pkl", "wb"), protocol=5)
    print("word pages", len(out))


def lines_one(a):
    from PIL import Image
    from scipy.ndimage import find_objects, label, minimum_filter1d

    n, b = a
    try:
        g = np.asarray(Image.open(io.BytesIO(b)).convert("L"))
    except Exception:
        return n[:-4], None
    dark = g < 185
    out = []
    for axis, least in ((1, 22), (0, 15)):
        o = minimum_filter1d(dark.astype("u1"), least, axis=axis)
        lab, k = label(o, np.ones((3, 3)))
        if k > 600:
            continue
        for s in find_objects(lab):
            y0, y1, x0, x1 = s[0].start, s[0].stop, s[1].start, s[1].stop
            if axis == 1:
                x0 -= least // 2
                x1 += least // 2
                thick = y1 - y0
            else:
                y0 -= least // 2
                y1 += least // 2
                thick = x1 - x0
            if thick <= 4:
                out.append((x0 / g.shape[1], y0 / g.shape[0], x1 / g.shape[1], y1 / g.shape[0]))
    return n[:-4], np.array(out, "f4").reshape(-1, 4)


def lines(tar):
    out = {}
    t = time.time()
    with ProcessPoolExecutor(18) as ex:
        for k, v in ex.map(lines_one, members(R / tar), chunksize=16):
            if v is not None:
                out[k] = v
    pickle.dump(out, open(f"lines-{tar[:-7]}.pkl", "wb"), protocol=5)
    print(tar, "pages", len(out), round(time.time() - t))


def join():
    A = pickle.load(open("ann.pkl", "rb"))
    Wd = pickle.load(open("words.pkl", "rb"))
    L = {}
    for f in Path(".").glob("lines-*.pkl"):
        L.update(pickle.load(open(f, "rb")))
    out = []
    skip = 0
    for k, ts in A.items():
        if k not in Wd or k not in L:
            continue
        rect, box, ch = Wd[k]
        n = len(box)
        # The detection set leaves out whole pages it couldn't label; a page with one bad table can't teach what isn't one.
        if not all(t["det"] for t in ts) or n > 1400:
            skip += 1
            continue
        mid = (box[:, :2] + box[:, 2:]) / 2
        y = np.full((n, 5), 255, "i2")
        y[:, 4] = -1
        good = True
        tables = []
        for ti, t in enumerate(ts):
            cs = [c for c in t["cells"]]
            if not t["ok"] or not cs or len(t["rows"]) > 120 or len(t["cols"]) > 31:
                good = False
                break
            for r, c, h, w, x0, y0, x1, y1, has in cs:
                i = np.flatnonzero(
                    (mid[:, 0] >= x0 - 1) & (mid[:, 0] <= x1 + 1) & (mid[:, 1] >= y0 - 1) & (mid[:, 1] <= y1 + 1) & (y[:, 4] < 0)
                )
                y[i] = (r, c, min(h, 32), min(w, 32), ti)
            tables.append((t["rows"], t["cols"]))
        if not good or (y[:, 4] >= 0).sum() < 4:
            skip += 1
            continue
        size = rect[2:] - rect[:2]
        ln = L[k] * np.tile(size, 2)
        out.append((k, ts[0]["split"], size, box - np.tile(rect[:2], 2), ch, y, ln[:400], tables))
    pickle.dump(out, open("pages.pkl", "wb"), protocol=5)
    print(
        "joined",
        len(out),
        "skipped",
        skip,
        "lines/page",
        np.mean([len(p[6]) for p in out]),
        "words/page",
        np.mean([len(p[3]) for p in out]),
        "tables",
        sum(len(p[7]) for p in out),
    )


if __name__ == "__main__":
    globals()[sys.argv[1]](*sys.argv[2:])
