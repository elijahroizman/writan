"""Run on a disposable, otherwise idle, interactive desktop with fresh profiles.

Example: python desktop.py results normal-document.docx main/writan.exe native/writan.exe
A workbook fixture (.xlsx) runs the sheet workflow in bench/sheet.js and probe.rs.
On Windows use the console session (vm open on a .cmd) with psutil installed.
macOS uses ps because WebKit's XPC processes are not children of the main app.
"""
import argparse
import json
import hashlib
import platform
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import time
from zipfile import ZipFile

WINDOWS = sys.platform == "win32"
MAC = sys.platform == "darwin"
if not MAC:
    import psutil


def mac_processes():
    rows = sp.check_output(["ps", "-axo", "pid=,ppid=,rss=,comm="], text=True)
    for row in rows.splitlines():
        pid, parent, rss, name = row.split(None, 3)
        yield int(pid), int(parent), int(rss) * 1024, name


def family(pid, previous):
    if not MAC:
        root = psutil.Process(pid)
        return {p.pid: p.memory_info().rss for p in [root] + root.children(recursive=True)
                if p.is_running()}
    processes = list(mac_processes())
    ids = {pid}
    # The test desktop must have no other applications opening new WebViews.
    ids.update(i for i, _, _, name in processes if i not in previous and "com.apple.WebKit." in name)
    while True:
        children = {i for i, parent, _, _ in processes if parent in ids}
        if children <= ids:
            return {i: rss for i, _, rss, _ in processes if i in ids}
        ids.update(children)


def measure(root, fixture, binary, kind):
    root.mkdir()
    profile = root / "profile"
    profile.mkdir()
    sheet = fixture.suffix == ".xlsx"
    stem = root / ("sheet" if sheet else "word")
    shutil.copyfile(fixture, stem.with_suffix(fixture.suffix))
    env = os.environ.copy()
    if WINDOWS:
        env["WEBVIEW2_USER_DATA_FOLDER"] = str(profile)
    else:
        env.update(HOME=str(profile), CFFIXED_USER_HOME=str(profile))
    env["WRITAN_GPUI_PROBE" if kind == "gpui" else "WRITAN_PERF_STARTUP_FILE"] = str(stem)
    previous = set() if not MAC else {i for i, *_ in mac_processes()}
    with (root / "launch.log").open("w") as log:
        start = time.monotonic()
        p = sp.Popen([str(binary)], env=env, stdout=log, stderr=sp.STDOUT)
        try:
            deadline = time.monotonic() + 55
            peak, samples, peak_count = 0, 0, 0
            result = None
            while time.monotonic() < deadline:
                if p.poll() is None:
                    try:
                        rss = family(p.pid, previous)
                    except Exception as err:
                        if MAC or not isinstance(err, psutil.NoSuchProcess):
                            raise
                        continue
                    if sum(rss.values()) > peak:
                        peak, peak_count = sum(rss.values()), len(rss)
                    samples += 1
                path = stem.with_suffix(".json")
                if result is None and path.exists():
                    result = json.loads(path.read_bytes())
                    result["launchThroughExport"] = (time.monotonic() - start) * 1000
                    deadline = time.monotonic() + 0.3
                if p.poll() is not None:
                    break
                time.sleep(0.02)
            if result is None:
                return {"error": f"No result, exit={p.poll()}"}
            if "error" in result:
                return result
            if sheet:
                csv = stem.with_suffix(".csv").read_text(encoding="utf-8-sig")
                with ZipFile(stem.with_suffix(".saved.xlsx")) as book:
                    xml = b"".join(book.read(n) for n in book.namelist() if n.endswith(".xml"))
                if "Unsaved draft 19" not in csv or b"Unsaved draft 19" not in xml:
                    return {"error": "Missing edit in the saved workbook or CSV"}
                return dict(result, peakMiB=round(peak / 1048576, 2), samples=samples,
                            atPeak=peak_count, csvBytes=len(csv))
            text = stem.with_suffix(".txt").read_text(encoding="utf-8-sig")
            with ZipFile(stem.with_suffix(".saved.docx")) as doc:
                xml = doc.read("word/document.xml")
            if result["pages"] != 7 or len(text.split()) != 866 or b"Unsaved draft" not in xml or "Unsaved draft" not in text:
                return {"error": "Invalid pagination or missing edit"}
            return dict(result, peakMiB=round(peak / 1048576, 2), samples=samples,
                        atPeak=peak_count, words=len(text.split()))
        finally:
            if p.poll() is None:
                if WINDOWS:
                    sp.run(["taskkill", "/T", "/F", "/PID", str(p.pid)], stdout=sp.DEVNULL)
                else:
                    p.terminate()
                p.wait(timeout=10)


def main():
    parser = argparse.ArgumentParser()
    for arg in ("output", "fixture", "main", "gpui"):
        parser.add_argument(arg, type=Path)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--only", choices=("main", "gpui"))
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir()
    def digest(path):
        return hashlib.sha256(path.read_bytes()).hexdigest()

    (output / "host.json").write_text(json.dumps({
        "platform": platform.platform(), "machine": platform.machine(),
        "runner": os.environ.get("RUNNER_ARCH"), "fixture": digest(args.fixture),
        "binaryBytes": {k: getattr(args, k).stat().st_size for k in ("main", "gpui")},
    }, indent=2))
    rows = []
    failed = set()
    for i in range(args.runs):
        order = ("main", "gpui") if i % 2 == 0 else ("gpui", "main")
        for kind in order:
            if (args.only and args.only != kind) or kind in failed:
                continue
            trial = measure(output / f"{kind}-{i}", args.fixture, getattr(args, kind).resolve(), kind)
            if "error" in trial:
                failed.add(kind)
            rows.append(dict(kind=kind, run=i, **trial))
            (output / "measurements.json").write_text(json.dumps(rows, indent=2))
            print(rows[-1], flush=True)
            time.sleep(1)
    if failed:
        sys.exit("Missing desktop results for " + ", ".join(sorted(failed)))
    if not args.only:
        outputs = ("sheet.csv",) if args.fixture.suffix == ".xlsx" else ("word.txt", "word.saved.docx")
        for filename in outputs:
            hashes = {digest(output / f"{r['kind']}-{r['run']}" / filename) for r in rows}
            if len(hashes) != 1:
                sys.exit(f"Different outputs for {filename}, inspect the artifacts")
            print(filename, hashes.pop())


if __name__ == "__main__":
    main()
