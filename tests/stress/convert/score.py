#!/usr/bin/env python3
"""Scores how close Writan's conversions come to the original files.

LibreOffice draws the original and the converted file, and this compares the two: the words on them,
how many pages, and what the pages look like. LibreOffice isn't Office, so a low score says where to
look, not what's wrong. Needs LibreOffice, poppler-utils, python3-numpy and python3-pil.

  cargo build --release -p office-import-wasm --example convert      (in crates/)
  python3 tests/stress/convert/score.py <folder with files> --formats doc,rtf --sample 60

Prints a line for each format and the worst files, and writes everything to <out>/score.json. The
same --seed picks the same files again. LibreOffice's pictures of the originals are kept in <out>.
"""

import argparse
import collections
import concurrent.futures
import hashlib
import json
import os
import pathlib
import random
import shutil
import signal
import statistics
import subprocess
import tempfile

import numpy
from PIL import Image

ROOT = pathlib.Path(__file__).resolve().parents[3]
TARGETS = {"doc": "docx", "rtf": "docx", "odt": "docx", "xls": "xlsx", "xlsb": "xlsx", "ods": "xlsx", "ppt": "pptx", "odp": "pptx"}
PAGES = 6


def draw(file, folder, timeout):
    """The file as a PDF, or None when LibreOffice can't."""
    folder.mkdir(parents=True, exist_ok=True)
    pdf = folder / (file.stem + ".pdf")
    if pdf.exists():
        return pdf
    # Each run has a profile of its own, or runs at the same time wait for each other.
    with tempfile.TemporaryDirectory(prefix="writan-score-") as profile:
        command = ["soffice", f"-env:UserInstallation=file://{profile}", "--headless", "--convert-to", "pdf", "--outdir", str(folder), str(file)]
        # A group of its own: soffice is a script, and stopping only that leaves LibreOffice running.
        run = subprocess.Popen(command, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
        try:
            run.wait(timeout)
        except subprocess.TimeoutExpired:
            os.killpg(run.pid, signal.SIGKILL)
            run.wait()
            return None
    return pdf if pdf.exists() else None


def words(pdf):
    text = subprocess.run(["pdftotext", "-layout", str(pdf), "-"], capture_output=True).stdout.decode("utf-8", "replace")
    return collections.Counter(text.split()), text.count("\f")


def pages(pdf):
    with tempfile.TemporaryDirectory(prefix="writan-score-") as folder:
        subprocess.run(["pdftoppm", "-r", "24", "-gray", "-l", str(PAGES), str(pdf), f"{folder}/p"], stderr=subprocess.DEVNULL)
        return [255.0 - numpy.asarray(Image.open(p), dtype=float) for p in sorted(pathlib.Path(folder).iterdir())]


def alike(a, b):
    """1 when two pages have the same ink in the same places, 0 when none of it is."""
    h, w = max(a.shape[0], b.shape[0]), max(a.shape[1], b.shape[1])
    a, b = (numpy.pad(x, ((0, h - x.shape[0]), (0, w - x.shape[1]))) for x in (a, b))
    ink = a.sum() + b.sum()
    return 1.0 if ink < 1 else 1.0 - numpy.abs(a - b).sum() / ink


def score(file, args):
    kind = file.suffix[1:].lower()
    # Names repeat between folders.
    key = hashlib.sha1(str(file).encode()).hexdigest()[:10]
    out = args.out / kind / key
    result = {"file": str(file), "format": kind}
    shutil.rmtree(out / "new", ignore_errors=True)
    (out / "new").mkdir(parents=True)
    try:
        done = subprocess.run([str(args.convert), str(out / "new"), str(file)], capture_output=True, timeout=60)
        line = done.stdout.decode("utf-8", "replace").strip().split("\n")[-1].split("\t")
    except subprocess.TimeoutExpired:
        line = ["error", "60000", "", "TIMEOUT"]
    result["ms"] = int(line[1]) if len(line) > 1 else 0
    if line[0] != "ok":
        return {**result, "error": line[3] if len(line) > 3 else "CRASH"}
    new = out / "new" / f"{file.name}.{TARGETS[kind]}"
    before, after = draw(file, out / "old", args.timeout), draw(new, out / "new", args.timeout)
    if not before:
        return {**result, "skipped": "LibreOffice can't draw the original"}
    if not after:
        return {**result, "error": "LibreOffice can't open the converted file"}
    (old_words, old_pages), (new_words, new_pages) = words(before), words(after)
    total = sum(old_words.values())
    result["words"] = 1.0 if not total else sum((old_words & new_words).values()) / total
    result["extra"] = sum((new_words - old_words).values()) / max(1, sum(new_words.values()))
    result["pages"] = [old_pages, new_pages]
    a, b = pages(before), pages(after)
    result["looks"] = sum(alike(x, y) for x, y in zip(a, b)) / max(len(a), len(b), 1)
    result["at"] = str(out)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("folder", type=pathlib.Path, nargs="+")
    parser.add_argument("--formats", default=",".join(TARGETS))
    parser.add_argument("--sample", type=int, default=40, help="files of each format; 0 for all")
    parser.add_argument("--seed", default="1")
    parser.add_argument("--larger", type=int, default=0, metavar="KB", help="only files at least this large, which leaves out most one-word tests")
    parser.add_argument("--worst", type=int, default=12)
    parser.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 2) // 2))
    parser.add_argument("--timeout", type=int, default=40)
    parser.add_argument("--out", type=pathlib.Path, default=pathlib.Path.home() / ".cache/writan-score")
    parser.add_argument("--convert", type=pathlib.Path, default=ROOT / "crates/target/release/examples/convert")
    args = parser.parse_args()

    found = [p.resolve() for f in args.folder for p in ([f] if f.is_file() else sorted(f.rglob("*"))) if p.is_file()]
    files = []
    for kind in args.formats.split(","):
        some = [p for p in found if p.suffix.lower() == f".{kind}" and p.stat().st_size >= args.larger * 1024]
        random.Random(args.seed).shuffle(some)
        files += some[: args.sample] if args.sample else some
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        results = list(pool.map(lambda f: score(f, args), files))
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "score.json").write_text(json.dumps(results, indent=1))

    print(f"{'format':8}{'files':>6}{'opened':>8}{'words':>8}{'extra':>8}{'same pages':>12}{'looks':>8}{'median':>8}")
    for kind in args.formats.split(","):
        all_ = [r for r in results if r["format"] == kind and "skipped" not in r]
        good = [r for r in all_ if "looks" in r]
        if not all_:
            continue
        mean = lambda name: statistics.mean(r[name] for r in good) if good else 0
        same = statistics.mean(r["pages"][0] == r["pages"][1] for r in good) if good else 0
        middle = statistics.median(r["looks"] for r in good) if good else 0
        print(f"{kind:8}{len(all_):6}{len(good):8}{mean('words'):8.1%}{mean('extra'):8.1%}{same:12.0%}{mean('looks'):8.3f}{middle:8.3f}")
    print("\nerrors:")
    for r in results:
        if "error" in r:
            print(f"  {r['file']}: {r['error'][:140]}")
    print("\nworst:")
    for r in sorted((r for r in results if "looks" in r), key=lambda r: r["looks"] + r["words"])[: args.worst]:
        print(f"  looks {r['looks']:.2f} words {r['words']:.0%} pages {r['pages'][0]}→{r['pages'][1]}  {r['file']}\n    {r['at']}")


main()
