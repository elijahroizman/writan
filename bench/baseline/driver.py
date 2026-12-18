"""Drive main (Tauri + React) and the GPUI app through the same workflows.

Usage: python3 bench/baseline/driver.py OUT --main BIN --gpui BIN --fixtures DIR
           --seeds DIR [--runs 7] [--cases word-normal,...] [--cpus 0-5]

Each run starts a fresh Xvfb display with Openbox, a fresh D-Bus session and a
fresh HOME that holds only the app's seed profile (onboarding finished,
analytics off), then launches the release binary with the fixture as its
argument. frametap (frametap.c) sends all input through XTest and times every
step from the screen, so both apps are measured by the same rules, and
psutil samples the memory and CPU time of the app's whole process tree.
Runs alternate main and GPUI (ABAB, then BABA) to spread machine noise over
both. README.md in this folder defines every metric.
"""
import argparse
import json
import os
import random
import shutil
import signal
import statistics
import subprocess as sp
import sys
import threading
import time
from pathlib import Path

import psutil

HERE = Path(__file__).resolve().parent
DISPLAY = ":77"
PARK = "move 60 600"
TYPED = "awesomebenchmarkword"  # 20 letters, none as narrow as a caret.

# What each case does after opening its file. Positions are in screen pixels
# on the 1320 x 860 display, where both apps put the same control at the
# same place (checked with screenshots, see README.md).
CASES = {
    "startup": dict(file=None, steps=[]),
    "word-normal": dict(file="normal-document.docx", steps=["type", "save", "scroll", "jump", "export"],
                        click=(600, 172), before_type=["End"]),
    "word-large": dict(file="large-document.docx", steps=["type", "save", "scroll", "jump", "export"],
                       click=(600, 172), before_type=["End"]),
    "sheet": dict(file="normal-sheet.xlsx", steps=["type", "save", "scroll", "jump", "export"],
                  click=(395, 161), after_type=["Return"]),
    "deck-normal": dict(file="normal-deck.pptx", steps=["switch", "export"], click=(140, 140)),
    "deck-large": dict(file="large-deck.pptx", steps=["switch"], click=(140, 140)),
    # Ctrl+End does nothing in either PDF view; End goes to the last page in both.
    "pdf-text": dict(file="text-300.pdf", steps=["scroll", "jump"], click=(640, 450), jump_key="End"),
    "pdf-scan": dict(file="scanned-40.pdf", steps=["scroll", "jump"], click=(640, 450), jump_key="End"),
    "markdown": dict(file="normal-notes.md", steps=["type", "save", "scroll"],
                     prep=["ctrl+alt+2"], before_type=["End"], scroll_at=(450, 450)),
    "photo": dict(file="photo-12mp.jpg", steps=[]),
}


class Tap:
    """One frametap process on the run's display."""

    def __init__(self, cpu):
        self.p = sp.Popen(["taskset", "-c", cpu, str(HERE / "frametap")], stdin=sp.PIPE, stdout=sp.PIPE,
                          text=True, env=dict(os.environ, DISPLAY=DISPLAY))
        self.info = json.loads(self.p.stdout.readline())

    def send(self, line):
        self.p.stdin.write(line + "\n")
        self.p.stdin.flush()

    def recv(self):
        return json.loads(self.p.stdout.readline())

    def call(self, line):
        self.send(line)
        return self.recv()

    def close(self):
        try:
            self.send("quit")
        except OSError:
            pass
        self.p.wait(timeout=5)


def tree(pid):
    try:
        root = psutil.Process(pid)
        return [root] + root.children(recursive=True)
    except psutil.Error:
        return []


def pss_kib(proc):
    try:
        with open(f"/proc/{proc.pid}/smaps_rollup") as f:
            for line in f:
                if line.startswith("Pss:"):
                    return int(line.split()[1])
    except OSError:
        pass
    return 0


class Sampler(threading.Thread):
    """Samples RSS of the app's tree every 50 ms and PSS every 250 ms."""

    def __init__(self, app_pid):
        super().__init__(daemon=True)
        self.app_pid = app_pid
        self.stop = threading.Event()
        self.rss = []  # (t_ns, bytes, process count)
        self.pss = []  # (t_ns, KiB)
        self.names = set()

    def run(self):
        last_pss = 0
        while not self.stop.is_set():
            procs = tree(self.app_pid)
            total = 0
            for p in procs:
                try:
                    total += p.memory_info().rss
                    self.names.add(p.name())
                except psutil.Error:
                    pass
            now = time.monotonic_ns()
            if procs:
                self.rss.append((now, total, len(procs)))
            if now - last_pss > 250e6 and procs:
                self.pss.append((now, sum(pss_kib(p) for p in procs)))
                last_pss = now
            self.stop.wait(0.05)

    def peak(self, start=0, end=None):
        vals = [b for t, b, _ in self.rss if t >= start and (end is None or t <= end)]
        return max(vals) if vals else None

    def peak_pss(self, start=0, end=None):
        vals = [k for t, k in self.pss if t >= start and (end is None or t <= end)]
        return max(vals) if vals else None


def cpu_seconds(pid):
    total = 0.0
    for p in tree(pid):
        try:
            c = p.cpu_times()
            total += c.user + c.system
        except psutil.Error:
            pass
    return total


def busy_fraction(cpus, seconds=0.5):
    """Share of time the given CPUs ran normal-priority work, and nice work, from /proc/stat.

    Builds that share the machine run under nice 19, which takes about 1.5% of
    a CPU from a nice-0 process that wants it, so only normal-priority work
    counts as busy."""
    def read():
        out = {}
        with open("/proc/stat") as f:
            for line in f:
                if line.startswith("cpu") and line[3].isdigit():
                    parts = line.split()
                    vals = list(map(int, parts[1:]))
                    out[int(parts[0][3:])] = (sum(vals), vals[3] + vals[4], vals[1])
        return out
    a = read()
    time.sleep(seconds)
    b = read()
    tot = sum(b[c][0] - a[c][0] for c in cpus)
    idle = sum(b[c][1] - a[c][1] for c in cpus)
    nice = sum(b[c][2] - a[c][2] for c in cpus)
    return (1 - (idle + nice) / tot, nice / tot) if tot else (0, 0)


def parse_cpus(spec):
    out = []
    for part in spec.split(","):
        a, _, b = part.partition("-")
        out += range(int(a), int(b or a) + 1)
    return out


def display(action, cpu):
    env = dict(os.environ, DISPLAY_CPU=cpu)
    sp.run(["taskset", "-c", cpu, str(HERE / "display.sh"), action, DISPLAY[1:]], env=env, check=False,
           stdout=sp.DEVNULL, stderr=sp.DEVNULL)


def xvfb_rss():
    for p in psutil.process_iter(["cmdline"]):
        cmd = p.info["cmdline"] or []
        if cmd[:2] == ["Xvfb", DISPLAY]:
            try:
                return p.memory_info().rss
            except psutil.Error:
                return None
    return None


def save_png(raw, png):
    try:
        from PIL import Image
        with open(raw, "rb") as f:
            _, w, h, stride = f.readline().split()
            data = f.read()
        Image.frombuffer("RGB", (int(w), int(h)), data, "raw", "BGRX", int(stride), 1).save(png)
        os.remove(raw)
    except Exception as e:  # The PNGs are only for checking runs by eye.
        print(f"  could not write {png}: {e}", file=sys.stderr)


def analyze_watch(w, t0):
    """First paint, visually complete (VC) and VC85 from a watch reply."""
    frames = w["frames"]
    ms = lambda t: round((t - t0) / 1e6, 2)
    first = next((f[0] for f in frames if f[1] > 0.01), None)
    # The first frame from which every later frame is within LIMIT of the last
    # frame's 8x8 blocks. 1% ("ready") leaves out a fading overlay scrollbar or
    # a word count that arrives late; 0.2% ("visually complete") does not.
    def settled(limit):
        for i in range(len(frames)):
            if all(f[3] <= limit for f in frames[i:]):
                return frames[i][0]
    vc, ready = settled(0.002), settled(0.01)
    base = frames[0][3] or 1
    vc85 = None
    for i in range(len(frames)):
        if all(1 - f[3] / base >= 0.85 for f in frames[i:]):
            vc85 = frames[i][0]
            break
    timeline = [[ms(f[0]), round(f[3], 4)] for f in frames if f[2] > 0.001 or f is frames[0]]
    return dict(firstPaint=ms(first) if first else None, ready=ms(ready) if ready else None,
                visuallyComplete=ms(vc) if vc else None,
                vc85=ms(vc85) if vc85 else None, frames=len(frames), timeline=timeline[:200])


def file_state(path):
    try:
        st = path.stat()
        return (st.st_ino, st.st_mtime_ns, st.st_size)
    except OSError:
        return None


def wait_file_change(path, before, t0, timeout=15):
    """Time from t0 until PATH changed and then stayed the same for 150 ms."""
    deadline = time.monotonic() + timeout
    last_change, state = None, before
    while time.monotonic() < deadline:
        s = file_state(path)
        now = time.monotonic_ns()
        if s != state:
            state, last_change = s, now
        elif last_change and now - last_change > 150e6:
            return round((last_change - t0) / 1e6, 2)
        time.sleep(0.001)
    return round((last_change - t0) / 1e6, 2) if last_change else None


def pdfs(dirs):
    out = {}
    for d in dirs:
        for p in d.glob("*.pdf"):
            out[p] = file_state(p)
    return out


def complete_pdf(path):
    try:
        with open(path, "rb") as f:
            head = f.read(5)
            f.seek(max(0, path.stat().st_size - 1024))
            return head == b"%PDF-" and b"%%EOF" in f.read()
    except OSError:
        return False


def windows_named(name):
    r = sp.run(["xdotool", "search", "--onlyvisible", "--name", name], capture_output=True, text=True,
               env=dict(os.environ, DISPLAY=DISPLAY))
    return r.stdout.split()


def wait_pdf(dirs, before, t0, timeout=20):
    """ms from t0 to the last write of a new, complete PDF in DIRS, or None."""
    deadline = time.monotonic() + timeout
    last_change, sizes = None, {}
    while time.monotonic() < deadline:
        now = time.monotonic_ns()
        for p, st in pdfs(dirs).items():
            if before.get(p) != st and sizes.get(p) != st:
                sizes[p], last_change = st, now
        if last_change and now - last_change > 200e6 and all(complete_pdf(p) for p in sizes):
            return round((last_change - t0) / 1e6, 2), sum(st[2] for st in sizes.values())
        time.sleep(0.002)
    return None, None


def export_pdf(tap, dirs):
    """Command palette, "export pdf", Enter.

    GPUI asks where to save in a GTK dialog, so the driver presses Enter there
    too and times from that Enter to a complete PDF on disk. Main converts the
    document and opens the PDF in a new, unsaved tab, so the driver times from
    the palette's Enter to that tab being drawn. These are different amounts
    of work, so the report shows export but no criterion uses it."""
    before = pdfs(dirs)
    tap.call("press ctrl+k")
    time.sleep(0.8)
    for ch in "export pdf":
        tap.call("press " + ("space" if ch == " " else ch))
        time.sleep(0.03)
    time.sleep(0.8)
    w = tap.call("keywatch Return 20000 1500")
    if windows_named("^Save File$"):
        time.sleep(0.5)
        before = pdfs(dirs)
        t0 = tap.call("press Return")["t0"]
        ms, size = wait_pdf(dirs, before, t0)
        return dict(export=ms, exportMode="file after save dialog", exportBytes=size)
    ms, size = wait_pdf(dirs, before, w["start"], timeout=1)
    if ms is not None:
        return dict(export=ms, exportMode="file", exportBytes=size)
    if not any(f[2] > 0.001 for f in w["frames"][1:]):
        # Enter changed nothing: this app has no "export pdf" command for this kind of file.
        return dict(export=None, exportMode="no Export PDF command in the palette")
    return dict(export=analyze_watch(w, w["start"])["ready"], exportMode="new tab drawn")


def unmount_portal(home):
    """xdg-document-portal mounts HOME/.cache/doc and leaves it behind when killed."""
    doc = home / ".cache" / "doc"
    if os.path.ismount(doc):
        sp.run(["fusermount3", "-uz", str(doc)], stderr=sp.DEVNULL)


def kill_tree(proc):
    procs = tree(proc.pid)
    try:
        os.killpg(proc.pid, signal.SIGKILL)
    except OSError:
        pass
    for p in procs:
        try:
            p.kill()
        except psutil.Error:
            pass
    try:
        proc.wait(timeout=10)
    except sp.TimeoutExpired:
        pass


def app_pid(launcher_pid, timeout=10):
    """The writan process under dbus-run-session."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        for p in tree(launcher_pid):
            try:
                if p.name() == "writan":
                    return p.pid
            except psutil.Error:
                pass
        time.sleep(0.002)
    return None


def run_once(args, app, binary, case, i, out):
    spec = CASES[case]
    root = out / "runs" / f"{case}-{app}-{i}"
    shutil.rmtree(root, ignore_errors=True)
    home, work = root / "home", root / "work"
    shutil.copytree(args.seeds / app, home)
    work.mkdir(parents=True)
    argv = [str(binary)]
    doc = None
    if spec["file"]:
        doc = work / spec["file"]
        shutil.copyfile(args.fixtures / spec["file"], doc)
        argv.append(str(doc))
    audit = i < args.audit_runs

    display("stop", args.x_cpu)
    time.sleep(0.3)
    display("start", args.x_cpu)
    # Wait until the measured CPUs are quiet, so a build elsewhere is less likely to land on a run.
    waited, (busy, nice) = 0.0, busy_fraction(args.cpu_list)
    while busy > 0.15 and waited < 20:
        time.sleep(1)
        waited += 1.5
        busy, nice = busy_fraction(args.cpu_list)
    row = dict(app=app, case=case, run=i, busyBefore=round(busy, 3), niceBefore=round(nice, 3),
               waitedForQuiet=waited, loadavg=os.getloadavg()[0])
    x_before = xvfb_rss()
    tap = Tap(args.tap_cpu)
    env = dict(os.environ, HOME=str(home), DISPLAY=DISPLAY, LANG="C.UTF-8")
    env.pop("DBUS_SESSION_BUS_ADDRESS", None)
    log = open(root / "app.log", "w")
    tap.send(f"watch 45000 2500 {root / 'open.raw'}")
    time.sleep(0.05)  # frametap has copied the empty screen.
    t_launch = time.monotonic_ns()
    proc = sp.Popen(["taskset", "-c", args.cpus, "dbus-run-session", "--"] + argv, env=env, stdout=log,
                    stderr=sp.STDOUT, start_new_session=True, cwd=work)
    pid = app_pid(proc.pid)
    if pid is None:
        tap.close()
        kill_tree(proc)
        return dict(row, error="no writan process")
    sampler = Sampler(pid)
    sampler.start()
    try:
        w = tap.recv()
        row.update(analyze_watch(w, t_launch))
        if row["firstPaint"] is None or proc.poll() is not None:
            return dict(row, error="the app drew nothing")
        if audit:
            save_png(root / "open.raw", root / "open.png")
        else:
            (root / "open.raw").unlink(missing_ok=True)
        t_open_end = time.monotonic_ns()
        row["openPeakRSSMiB"] = round((sampler.peak(end=t_open_end) or 0) / 2**20, 1)
        row["openPeakPSSMiB"] = round((sampler.peak_pss(end=t_open_end) or 0) / 1024, 1)
        # Settled memory and idle CPU: 2 s to settle, then 8 s with no input.
        time.sleep(2)
        c0, t0 = cpu_seconds(pid), time.monotonic()
        time.sleep(8)
        row["idleCPUPercent"] = round(100 * (cpu_seconds(pid) - c0) / (time.monotonic() - t0), 2)
        procs = tree(pid)
        row["settledRSSMiB"] = round(sum(p.memory_info().rss for p in procs if p.is_running()) / 2**20, 1)
        row["settledPSSMiB"] = round(sum(pss_kib(p) for p in procs) / 1024, 1)
        row["processes"] = len(procs)
        xa = xvfb_rss()
        if x_before and xa:
            row["xserverGrowthMiB"] = round((xa - x_before) / 2**20, 1)

        for key in spec.get("prep", []):
            tap.call("press " + key)
            time.sleep(1.5)
        if "click" in spec:
            tap.call("click %d %d" % spec["click"])
            time.sleep(0.6)
        # Park the pointer on the empty left panel, so no hover tooltip lands in a measurement.
        tap.call(PARK)
        time.sleep(0.3)
        steps = spec["steps"]
        if "type" in steps:
            for key in spec.get("before_type", []):
                tap.call("press " + key)
                time.sleep(0.3)
            lat, misses = [], 0
            for ch in TYPED:
                r = tap.call(f"key {ch} 2000")
                if r["hit"]:
                    lat.append((r["hit"] - r["t0"]) / 1e6)
                else:
                    misses += 1
                time.sleep(random.uniform(0.12, 0.22))
            row["typeKeys"] = [round(x, 2) for x in lat]
            row["typeMedian"] = round(statistics.median(lat), 2) if lat else None
            row["typeP95"] = round(sorted(lat)[int(0.95 * (len(lat) - 1))], 2) if lat else None
            row["typeMisses"] = misses
            for key in spec.get("after_type", []):
                tap.call("press " + key)
                time.sleep(0.3)
            if audit:
                tap.call(f"snap {root / 'typed.raw'}")
                save_png(root / "typed.raw", root / "typed.png")
        if "save" in steps:
            before = file_state(doc)
            t0 = tap.call("press ctrl+s")["t0"]
            row["save"] = wait_file_change(doc, before, t0)
            time.sleep(0.5)
        if "scroll" in steps:
            tap.call("move %d %d" % spec.get("scroll_at", (640, 450)))
            time.sleep(0.4)
            r = tap.call("wheel 5 30 33 800")
            row.update(analyze_wheel(r))
            tap.call(PARK)
            time.sleep(0.5)
        if "jump" in steps:
            w = tap.call(f"keywatch {spec.get('jump_key', 'ctrl+End')} 20000 2500 {root / 'jump.raw'}")
            a = analyze_watch(w, w["start"])
            row["jumpFirstChange"] = next((round((f[0] - w["start"]) / 1e6, 2) for f in w["frames"][1:] if f[2] > 0.001), None)
            row["jump"] = a["ready"]
            row["jumpComplete"] = a["visuallyComplete"]
            if audit:
                save_png(root / "jump.raw", root / "jump.png")
            else:
                (root / "jump.raw").unlink(missing_ok=True)
        if "switch" in steps:
            times = []
            for _ in range(5):
                w = tap.call("keywatch Down 10000 1000")
                a = analyze_watch(w, w["start"])
                if a["ready"] is not None:
                    times.append(a["ready"])
            row["switchEach"] = times
            row["switch"] = round(statistics.median(times), 2) if times else None
            if audit:
                tap.call(f"snap {root / 'switch.raw'}")
                save_png(root / "switch.raw", root / "switch.png")
        if "export" in steps:
            time.sleep(0.5)
            row.update(export_pdf(tap, [work, home]))
            if audit:
                time.sleep(0.5)
                tap.call(f"snap {root / 'export.raw'}")
                save_png(root / "export.raw", root / "export.png")
        row["peakRSSMiB"] = round((sampler.peak() or 0) / 2**20, 1)
        row["peakPSSMiB"] = round((sampler.peak_pss() or 0) / 1024, 1)
        row["processNames"] = sorted(sampler.names)
    finally:
        sampler.stop.set()
        tap.close()
        kill_tree(proc)
        time.sleep(0.3)
        unmount_portal(home)
        log.close()
    if not audit:
        shutil.rmtree(home, ignore_errors=True)
        shutil.rmtree(work, ignore_errors=True)
    return row


def analyze_wheel(r):
    sent = r["sent"]
    frames = [f for f in r["frames"] if f[1] > 0.001]
    if not sent or not frames:
        return dict(scrollFirst=None)
    first = next((f[0] for f in frames if f[0] >= sent[0]), None)
    end = sent[-1] + 100e6
    during = [f[0] for f in frames if sent[0] <= f[0] <= end]
    gaps = [b - a for a, b in zip([sent[0]] + during, during)]
    per = []
    for k, s in enumerate(sent):
        nxt = next((f[0] for f in frames if f[0] >= s), None)
        if nxt is not None:
            per.append((nxt - s) / 1e6)
    return dict(
        scrollFirst=round((first - sent[0]) / 1e6, 2) if first else None,
        scrollFPS=round(len(during) / ((end - sent[0]) / 1e9), 1),
        scrollMaxGap=round(max(gaps) / 1e6, 2) if gaps else None,
        scrollPerEvent=round(statistics.median(per), 2) if per else None,
        scrollSettle=round((frames[-1][0] - sent[-1]) / 1e6, 2),
    )


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out", type=Path)
    ap.add_argument("--main", type=Path, required=True)
    ap.add_argument("--gpui", type=Path, required=True)
    ap.add_argument("--fixtures", type=Path, required=True)
    ap.add_argument("--seeds", type=Path, required=True)
    ap.add_argument("--runs", type=int, default=7)
    ap.add_argument("--cases", default=",".join(CASES))
    ap.add_argument("--cpus", default="0-5", help="CPUs for the app")
    ap.add_argument("--x-cpu", default="6", help="CPU for Xvfb and Openbox")
    ap.add_argument("--tap-cpu", default="7", help="CPU for frametap")
    ap.add_argument("--audit-runs", type=int, default=1, help="keep screenshots and files of the first N runs")
    args = ap.parse_args()
    args.out, args.fixtures, args.seeds = args.out.resolve(), args.fixtures.resolve(), args.seeds.resolve()
    args.cpu_list = parse_cpus(args.cpus) + parse_cpus(args.x_cpu) + parse_cpus(args.tap_cpu)
    args.out.mkdir(parents=True, exist_ok=True)
    binaries = {"main": args.main.resolve(), "gpui": args.gpui.resolve()}
    cases = args.cases.split(",")
    results = args.out / "raw.json"
    rows = json.loads(results.read_text()) if results.exists() else []
    done = {(r["app"], r["case"], r["run"]) for r in rows if "error" not in r}
    for i in range(args.runs):
        for case in cases:
            order = ("main", "gpui") if i % 2 == 0 else ("gpui", "main")
            for app in order:
                if (app, case, i) in done:
                    continue
                t = time.monotonic()
                row = run_once(args, app, binaries[app], case, i, args.out)
                rows = [r for r in rows if (r["app"], r["case"], r["run"]) != (app, case, i)] + [row]
                results.write_text(json.dumps(rows, indent=1))
                brief = {k: row.get(k) for k in ("ready", "typeMedian", "save", "scrollFirst", "jump",
                                                  "switch", "export", "peakRSSMiB", "settledPSSMiB", "error")
                         if row.get(k) is not None}
                print(f"[{i}] {case:12} {app:5} {time.monotonic() - t:5.1f}s {brief}", flush=True)
    display("stop", args.x_cpu)


if __name__ == "__main__":
    main()
