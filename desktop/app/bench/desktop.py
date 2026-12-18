"""Compare two native release builds on the normal Word workflow.

Usage: python bench/desktop.py OUTPUT FIXTURE BASE HEAD [--runs N] [--check]

Run it on an otherwise idle desktop with psutil installed. Each run starts a
fresh process with a fresh profile and the WRITAN_GPUI_PROBE workflow from
src/probe.rs: open the fixture, insert text, scroll to the middle, save a DOCX
copy, export plain text and export a PDF. A workbook fixture (.xlsx) runs the
sheet workflow in probe.rs instead, checks the saved workbook and CSV, and
exports a PDF. A deck fixture (.pptx) runs the deck workflow: open, retype the
first title, switch through ten slides, save a PPTX copy and export a PDF. A
PDF fixture runs the workflow in probe_pdf.rs: open, jump to the middle page, page through the
whole file, draw an ink stroke, save and export the text. A Markdown fixture
(.md) runs the note workflow: open to read, type a marker in split view until
the preview shows it, scroll both panes halfway, save, and convert to DOCX.
bench/pdf_fixtures.py writes a 300-page PDF and a scanned PDF for it. The
driver alternates which build starts first.

With --check it exits with status 1 when HEAD is clearly slower or heavier
than BASE. THRESHOLDS below explains each limit.
"""
import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import statistics
import subprocess as sp
import sys
import time
from zipfile import ZipFile

import psutil

WINDOWS = sys.platform == "win32"

# A metric regresses when the median of HEAD exceeds the median of BASE by
# more than both the relative and the absolute limit. Open, edit and scroll
# end at frame callbacks, so they move in whole frames (16 ms under Xvfb).
# In 12 CI jobs that ran one binary as both builds with 11 runs each, the
# medians differed by at most one frame for open on Linux, and by at most
# 5.7 ms for open, 1.8 ms for edit and 1.4 ms for scroll on Windows. The
# 20 ms limit therefore needs a shift of two frames on Linux. Save and export
# medians differed by at most 0.08 ms and peak RSS by 0.16 MiB. Their limits,
# 2 ms and 8 MiB, or 5% of a larger footprint, sit far above that noise. A
# save that takes 1 ms fails once it takes more than 3 ms.
# The deck workflow's switch metric covers ten slides of two frames each, so
# its limit is two frames per five slides.
THRESHOLDS = {
    "open": (0.25, 20.0),
    "edit": (0.25, 20.0),
    "scroll": (0.25, 20.0),
    "switch": (0.25, 40.0),
    "save": (0.50, 2.0),
    "export": (0.50, 2.0),
    # Word and sheet only; the deck's export is its PDF. pdfPeakMiB, in each
    # run's measurements, is the peak resident memory during the export on Linux.
    "pdf": (0.25, 20.0),
    "peakMiB": (0.05, 8.0),
    # PDF only. scrollAll pages through the whole file, so a slower page
    # render shows up once per page. rssScrolledMiB is the memory left after
    # that scroll, which grows when off-screen pages keep their bitmaps.
    "scrollAll": (0.25, 100.0),
    "rssScrolledMiB": (0.05, 8.0),
}
UNITS = {"peakMiB": "MiB", "rssScrolledMiB": "MiB"}


def family_rss(pid):
    root = psutil.Process(pid)
    processes = [root] + root.children(recursive=True)
    return sum(p.memory_info().rss for p in processes if p.is_running())


def measure(root, fixture, binary, pages=7, words=866):
    root.mkdir()
    profile = root / "profile"
    profile.mkdir()
    kind = {".xlsx": "sheet", ".pptx": "deck", ".pdf": "pdf", ".md": "note"}.get(fixture.suffix, "word")
    sheet = kind == "sheet"
    deck = kind == "deck"
    stem = root / kind
    shutil.copyfile(fixture, stem.with_suffix(fixture.suffix))
    # The app keeps its probe profile next to the fixture. A fresh HOME also
    # gives every run an empty Mesa shader cache on Linux.
    env = dict(os.environ, WRITAN_GPUI_PROBE=str(stem))
    if not WINDOWS:
        env["HOME"] = str(profile)
    with (root / "launch.log").open("w") as log:
        start = time.monotonic()
        p = sp.Popen([str(binary)], env=env, stdout=log, stderr=sp.STDOUT)
        try:
            deadline = time.monotonic() + 55
            peak = 0
            result = None
            while time.monotonic() < deadline:
                if p.poll() is None:
                    try:
                        peak = max(peak, family_rss(p.pid))
                    except psutil.Error:
                        pass
                path = stem.with_suffix(".json")
                if result is None and path.exists():
                    result = json.loads(path.read_bytes())
                    result["launchThroughExport"] = (time.monotonic() - start) * 1000
                    # Keep sampling memory briefly after the last operation.
                    deadline = time.monotonic() + 0.3
                if p.poll() is not None:
                    break
                time.sleep(0.02)
            if result is None:
                return {"error": f"No result, exit={p.poll()}"}
            if "error" in result:
                return result
            if deck:
                pdf = stem.with_suffix(".pdf").read_bytes()
                with ZipFile(stem.with_suffix(".saved.pptx")) as book:
                    xml = b"".join(book.read(n) for n in book.namelist() if n.startswith("ppt/slides/slide"))
                if not pdf.startswith(b"%PDF") or b"Unsaved draft" not in xml:
                    return {"error": "Missing edit in the saved deck or no PDF"}
                return dict(result, peakMiB=round(peak / 1048576, 2), pdfBytes=len(pdf))
            if kind == "note":
                saved = stem.with_suffix(".saved.md").read_bytes()
                with ZipFile(stem.with_suffix(".docx")) as doc:
                    xml = doc.read("word/document.xml")
                if b"writanmdperf" not in saved or b"writanmdperf" not in xml:
                    return {"error": "Missing the typed marker in the saved note or its DOCX"}
                return dict(result, peakMiB=round(peak / 1048576, 2), docxBytes=stem.with_suffix(".docx").stat().st_size)
            if kind == "pdf":
                text = stem.with_suffix(".txt").read_text(encoding="utf-8")
                saved = stem.with_suffix(".saved.pdf").read_bytes()
                # A scan has no text of its own; recognized text isn't exported.
                empty = not text.strip() and "scanned" not in fixture.name
                if not saved.startswith(b"%PDF-") or b"/Ink" not in saved or empty:
                    return {"error": "Missing ink in the saved PDF or empty text"}
                return dict(result, peakMiB=round(peak / 1048576, 2), words=len(text.split()))
            if sheet:
                csv = stem.with_suffix(".csv").read_text(encoding="utf-8-sig")
                with ZipFile(stem.with_suffix(".saved.xlsx")) as book:
                    xml = b"".join(book.read(n) for n in book.namelist() if n.endswith(".xml"))
                if "Unsaved draft 19" not in csv or b"Unsaved draft 19" not in xml:
                    return {"error": "Missing edit in the saved workbook or CSV"}
                # Typing twenty cells, each one drawn, is the sheet workflow's edit.
                return dict(result, edit=result["type"], peakMiB=round(peak / 1048576, 2), csvBytes=len(csv))
            text = stem.with_suffix(".txt").read_text(encoding="utf-8-sig")
            with ZipFile(stem.with_suffix(".saved.docx")) as doc:
                xml = doc.read("word/document.xml")
            if result["pages"] != pages or len(text.split()) != words or b"Unsaved draft" not in xml or "Unsaved draft" not in text:
                return {"error": "Invalid pagination or missing edit"}
            return dict(result, peakMiB=round(peak / 1048576, 2), words=len(text.split()))
        finally:
            if p.poll() is None:
                if WINDOWS:
                    sp.run(["taskkill", "/T", "/F", "/PID", str(p.pid)], stdout=sp.DEVNULL)
                else:
                    p.terminate()
                p.wait(timeout=10)


def compare(rows):
    lines = ["| Metric | Base | Head | Change | Limit | Result |", "| --- | ---: | ---: | ---: | ---: | --- |"]
    regressions = []
    for metric, (relative, absolute) in THRESHOLDS.items():
        if any(metric not in r for r in rows):
            continue
        base = statistics.median(r[metric] for r in rows if r["kind"] == "base")
        head = statistics.median(r[metric] for r in rows if r["kind"] == "head")
        limit = max(base * relative, absolute)
        unit = UNITS.get(metric, "ms")
        failed = head - base > limit
        if failed:
            regressions.append(metric)
        change = f"{head - base:+.2f} {unit}" + (f" ({(head - base) / base:+.0%})" if base else "")
        lines.append(f"| {metric} | {base:.2f} {unit} | {head:.2f} {unit} | {change} | +{limit:.2f} {unit} | "
                     + ("slower" if failed else "ok") + " |")
    return "\n".join(lines), regressions


def main():
    parser = argparse.ArgumentParser()
    for arg in ("output", "fixture", "base", "head"):
        parser.add_argument(arg, type=Path)
    parser.add_argument("--runs", type=int, default=11)
    # Other fixtures: their page count, and words in the exported text after the edit.
    parser.add_argument("--pages", type=int, default=7)
    parser.add_argument("--words", type=int, default=866)
    parser.add_argument("--check", action="store_true", help="exit 1 when HEAD regresses")
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir()
    binaries = {"base": args.base.resolve(), "head": args.head.resolve()}
    (output / "host.json").write_text(json.dumps({
        "platform": platform.platform(), "machine": platform.machine(),
        "binaryBytes": {k: v.stat().st_size for k, v in binaries.items()},
    }, indent=2))
    rows = []
    for i in range(args.runs):
        for kind in ("base", "head") if i % 2 == 0 else ("head", "base"):
            trial = measure(output / f"{kind}-{i}", args.fixture, binaries[kind], args.pages, args.words)
            if "error" in trial:
                sys.exit(f"{kind} run {i} failed: {trial['error']}. See {output / f'{kind}-{i}' / 'launch.log'}")
            rows.append(dict(kind=kind, run=i, **trial))
            (output / "measurements.json").write_text(json.dumps(rows, indent=2))
            print({k: rows[-1][k] for k in ("kind", "run", *THRESHOLDS) if k in rows[-1]}, flush=True)
            time.sleep(1)
    table, regressions = compare(rows)
    print(table)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as f:
            f.write(f"### Desktop performance, {platform.system()} {platform.machine()}\n\n{table}\n\n")
    if args.check and regressions:
        sys.exit("Head is slower or heavier than base: " + ", ".join(regressions))


if __name__ == "__main__":
    main()
