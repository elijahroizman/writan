"""Measure key-to-screen latency of GPUI release builds on Windows.

Usage: python keyboard.py OUTPUT FIXTURE BUILD [BUILD ...] [--pairs N] [--rounds N]

Requires Python 3.13, dxcam==0.3.0, one 1280x800 desktop at 100%, US layout,
and the normal-document.docx from tests/stress/perf/generate.py. Each trial
starts a fresh process with WRITAN_GPUI_PROBE, waits for the probe to finish,
then types letters and Backspace into the editor. Timing starts just before
the key is injected and ends at the DXGI desktop timestamp of the first frame
that changes a strip of text away from the caret. Each trial also types a
30-letter burst, saves with Ctrl+S and checks the saved prefix.

Every round runs each order of the builds once. This drives the foreground
desktop. Do not interact with it during the run.

--cases runs sustained-input cases instead, each in a fresh process, and
records every visible update of a larger page region:

  held        hold M for 10 s at the system's repeat delay and rate
  drag        drag-select across a line for 10 s, one move per millisecond
  scroll      turn the wheel a fifth of a notch per millisecond for 10 s,
              reversing every 300 ms
  background  type 12 letters a second for 10 s while a thread in the probe
              sends a change every --tick-ms, 16 by default, and the
              workspace renders again for each (WRITAN_GPUI_PROBE_TICK_MS)
  heldbg      held, with the background changes
  flood       type as in background while another thread posts WM_NULL to
              the window as fast as it can
  idle        sit for 10 s after startup and record the process's CPU time

Each case reports the longest stall, from an input to the next visible
update, between the first input and the first update after the last one,
and, for keys, the time from each key to the next visible update. With
WRITAN_PAINT_LOG, the app also logs each WM_PAINT, and the case reports the
longest gap between paints (paintGapMs) and how many the app forced.
--hog N runs N busy processes during each case, as a loaded machine would.
A build may carry environment variables for its process:
writan.exe;NAME=value;NAME=value.
"""
import argparse
import bisect
import ctypes
from ctypes import wintypes
import hashlib
import itertools
import json
import os
from pathlib import Path
import platform
import random
import shutil
import statistics
import subprocess
import sys
import threading
import time
import zlib
from zipfile import ZipFile, BadZipFile
from xml.etree import ElementTree

import dxcam

user = ctypes.windll.user32
user.GetForegroundWindow.restype = wintypes.HWND
user.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]
user.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user.SetProcessDPIAware()
# After Ctrl+Home, the first line shifts under this strip in both apps.
# Exclude caret, cursor, chrome and the taskbar.
REGION = (480, 43, 660, 208)
# The first page's text, below the toolbar and left of the scroll bar.
PAGE = (330, 80, 950, 560)
LETTER, BACKSPACE = 0x4D, 8
KEYS = ('held', 'background', 'heldbg', 'flood')
CASES = ('held', 'drag', 'scroll', 'background', 'heldbg', 'flood', 'idle')
kernel = ctypes.windll.kernel32
kernel.OpenProcess.restype = wintypes.HANDLE


def key(vk):
    user.keybd_event(vk, 0, 0, 0)
    user.keybd_event(vk, 0, 2, 0)


def focused(process):
    pid = wintypes.DWORD()
    user.GetWindowThreadProcessId(user.GetForegroundWindow(), ctypes.byref(pid))
    if process.poll() is not None or pid.value != process.pid:
        raise RuntimeError("Lost foreground editor")


def frame(camera, region=REGION):
    pixels = camera.grab(region=region)
    if pixels is None:
        return None
    # One-shot grab bypasses the camera's threaded frame buffer. This is
    # DXGI LastPresentTime in seconds on the same QPC clock as perf_counter.
    return zlib.crc32(pixels.tobytes()), camera._duplicator.latest_frame_time


def measure(camera, process, count, seed):
    # A fresh WebView can finish loading behind the launcher's console.
    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def activate(handle, unused):
        pid = wintypes.DWORD()
        hwnd = wintypes.HWND(handle)
        user.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
        bounds = wintypes.RECT()
        if (pid.value == process.pid and user.IsWindowVisible(hwnd)
                and user.GetClientRect(hwnd, ctypes.byref(bounds)) and bounds.right > 900):
            user.SetForegroundWindow(hwnd)
            return False
        return True

    user.EnumWindows(activate, 0)
    time.sleep(.25)
    user.WindowFromPoint.restype = wintypes.HWND
    at = user.WindowFromPoint(wintypes.POINT(610, 339))
    user.GetAncestor.restype = wintypes.HWND
    owner = user.GetAncestor(wintypes.HWND(at), 2)
    pid = wintypes.DWORD()
    user.GetWindowThreadProcessId(owner, ctypes.byref(pid))
    if pid.value != process.pid:
        raise RuntimeError("Editor is covered")
    user.SetCursorPos(610, 339)
    user.mouse_event(2, 0, 0, 0, 0)
    user.mouse_event(4, 0, 0, 0, 0)
    time.sleep(.15)
    focused(process)
    user.keybd_event(17, 0, 0, 0)
    key(36)
    user.keybd_event(17, 0, 2, 0)
    user.SetCursorPos(971, 630)
    time.sleep(.6)
    original, _ = frame(camera)
    expected = {BACKSPACE: original}
    rng = random.Random(seed)
    samples = []
    previous = original
    for i in range(count + 2):
        for vk in (LETTER, BACKSPACE):
            time.sleep(rng.uniform(.08, .19))
            focused(process)
            t = time.perf_counter()
            key(vk)
            while time.perf_counter() - t < 1:
                captured = frame(camera)
                if captured:
                    crc, stamp = captured
                    if crc != previous and stamp >= t:
                        break
                time.sleep(.001)
            else:
                raise RuntimeError(f"No visible response to {vk} on pair {i}")
            if crc != expected.setdefault(vk, crc) or stamp > time.perf_counter():
                raise RuntimeError(f"Unexpected pixels or desktop timestamp for {vk} on pair {i}")
            previous = crc
            if i >= 2:
                samples.append(round(1000 * (stamp - t), 3))
    return samples


def burst(camera, process, path):
    # Approximately one second at keyboard repeat rate. Confirm the actual
    # document contents with Ctrl+S, independently of the captured pixels.
    letters = "abcdefghijklmnopqrstuvwxyzabcd"
    frames = []
    sent = []
    previous = None
    start = time.perf_counter()
    for letter in letters:
        focused(process)
        sent.append(time.perf_counter() - start)
        key(ord(letter.upper()))
        deadline = start + len(sent) / 30
        while time.perf_counter() < deadline:
            captured = frame(camera)
            if captured:
                crc, stamp = captured
                if crc != previous and stamp >= start:
                    frames.append(stamp - start)
                    previous = crc
            time.sleep(.001)
    time.sleep(.4)
    focused(process)
    user.keybd_event(17, 0, 0, 0)
    key(ord("S"))
    user.keybd_event(17, 0, 2, 0)
    deadline = time.monotonic() + 6
    while time.monotonic() < deadline:
        time.sleep(.1)
        try:
            with ZipFile(path) as doc:
                root = ElementTree.fromstring(doc.read("word/document.xml"))
        except (OSError, BadZipFile):
            continue
        text = "".join(node.text or "" for node in root.findall(".//{*}t"))
        if text.startswith(letters + "Unsaved draft "):
            return dict(sentMs=[round(v * 1000, 2) for v in sent],
                        changedMs=[round(v * 1000, 2) for v in frames])
    raise RuntimeError("Saved document did not reproduce the typed prefix")


def launch(root, fixture, build, extra=None):
    root.mkdir()
    stem = root / 'word'
    shutil.copyfile(fixture, stem.with_suffix('.docx'))
    binary, *pairs = str(build).split(';')
    env = dict(os.environ, WRITAN_GPUI_PROBE=str(stem), WRITAN_PAINT_LOG=str(root / 'paints.log'),
               **dict(p.split('=', 1) for p in pairs), **(extra or {}))
    process = subprocess.Popen([binary], env=env)
    deadline = time.monotonic() + 45
    while not stem.with_suffix('.json').exists():
        if process.poll() is not None or time.monotonic() > deadline:
            stop(process)
            raise RuntimeError("Benchmark startup failed")
        time.sleep(.05)
    time.sleep(.5)
    if json.loads(stem.with_suffix('.json').read_bytes()).get('pages') != 7:
        stop(process)
        raise RuntimeError("Unexpected document")
    return process, stem


def stop(process):
    if process.poll() is None:
        subprocess.run(['taskkill', '/T', '/F', '/PID', str(process.pid)],
                       stdout=subprocess.DEVNULL, check=True)
        process.wait(timeout=10)


def trial(camera, root, fixture, binary, count, seed):
    process, stem = launch(root, fixture, binary)
    try:
        times = measure(camera, process, count, seed)
        time.sleep(.3)
        # The probe's save leaves the tab on the saved copy, so Ctrl+S writes there.
        return times, burst(camera, process, stem.with_suffix('.saved.docx'))
    finally:
        stop(process)


def cpu_seconds(process):
    handle = kernel.OpenProcess(0x1000, False, process.pid)
    times = [wintypes.FILETIME() for _ in range(4)]
    kernel.GetProcessTimes(handle, *map(ctypes.byref, times))
    kernel.CloseHandle(handle)
    return sum((t.dwHighDateTime << 32 | t.dwLowDateTime) for t in times[2:]) / 1e7


def repeat():
    # SPI_GETKEYBOARDDELAY is 0 to 3 for 250 ms to 1 s. SPI_GETKEYBOARDSPEED
    # is 0 to 31 for about 2.5 to 30 repeats a second.
    delay, speed = wintypes.DWORD(), wintypes.DWORD()
    user.SystemParametersInfoW(0x16, 0, ctypes.byref(delay), 0)
    user.SystemParametersInfoW(0x0A, 0, ctypes.byref(speed), 0)
    return .25 * (delay.value + 1), 1 / (2.5 + speed.value * 27.5 / 31)


def drive(case, process):
    """Sends a case's input on the current thread. Returns the key times."""
    keys = []
    sends = []
    start = time.perf_counter()
    if case in ('held', 'heldbg'):
        delay, interval = repeat()
        user.keybd_event(LETTER, 0, 0, 0)
        keys.append(start)
        due = start + delay
        while due < start + 10:
            while time.perf_counter() < due:
                time.sleep(.0005)
            keys.append(time.perf_counter())
            # A second key-down while the key is down is an auto-repeat.
            user.keybd_event(LETTER, 0, 0, 0)
            due += interval
        user.keybd_event(LETTER, 0, 2, 0)
    elif case in ('background', 'flood'):
        if case == 'flood':
            threading.Thread(target=flood, args=(window_of(process), start + 10), daemon=True).start()
        rng = random.Random(7)
        while time.perf_counter() < start + 10:
            keys.append(time.perf_counter())
            key(ord("abcdefghijklmnopqrstuvwxyz"[len(keys) % 26].upper()))
            time.sleep(rng.uniform(.06, .107))
    elif case in ('drag', 'scroll'):
        user.SetCursorPos(400, 311)
        if case == 'drag':
            user.mouse_event(2, 0, 0, 0, 0)
        sent = 0
        while (now := time.perf_counter()) < start + 10:
            # Catch up if the thread slept long, so the rate stays 1 kHz.
            for _ in range(min(8, int((now - start) * 1000) - sent)):
                sends.append(time.perf_counter())
                if case == 'drag':
                    # 2 px a move along 280 px of the line, then back.
                    step = sent % 280
                    user.SetCursorPos(400 + 2 * (step if step < 140 else 280 - step), 311)
                else:
                    user.mouse_event(0x800, 0, 0, -24 if (sent // 300) % 2 == 0 else 24, 0)
                sent += 1
            time.sleep(.0005)
        if case == 'drag':
            user.mouse_event(4, 0, 0, 0, 0)
        keys.append(sent)
    sends = sends or keys
    late = max((b - a for a, b in zip(sends[1:], sends[2:])), default=0)
    return start, keys, late


def stall(camera, root, fixture, build, case, tick, hog):
    extra = {'WRITAN_GPUI_PROBE_TICK_MS': str(tick)} if case in ('background', 'heldbg') else None
    process, _ = launch(root, fixture, build, extra)
    # Busy processes stand in for a loaded machine, which makes a queue that
    # never drains far more likely.
    hogs = [subprocess.Popen([sys.executable, '-c', 'while True: pass']) for _ in range(hog)]
    try:
        focus_editor(process)
        if case == 'idle':
            time.sleep(3)
            before = cpu_seconds(process)
            time.sleep(10)
            return dict(case=case, cpuPercent=round(10 * (cpu_seconds(process) - before), 2))
        result = {}
        thread = threading.Thread(target=lambda: result.update(sent=drive(case, process)))
        updates = []
        previous, _ = frame(camera, PAGE)
        thread.start()
        end = None
        while True:
            captured = frame(camera, PAGE)
            if captured and captured[0] != previous:
                previous = captured[0]
                updates.append(captured[1])
            if end is None and not thread.is_alive():
                start, keys, late = result['sent']
                end = keys[-1] if case in KEYS else time.perf_counter()
                finish = time.perf_counter() + 3
            # Wait for the update after the last input, which ends a stall.
            if end is not None and (updates and updates[-1] > end or time.perf_counter() > finish):
                break
            time.sleep(.001)
        focused(process)
        shown = [u for u in updates if u >= start]
        after = [u for u in shown if u > end][:1]
        window = [start] + [u for u in shown if u <= end] + after
        if not after:
            window.append(time.perf_counter())
        gaps = [b - a for a, b in zip(window, window[1:])]
        # A stall runs from the first input after an update to the next
        # update. Mouse input never pauses. A held key pauses for its repeat
        # delay, which is no stall.
        stalls = gaps
        if case in KEYS:
            stalls = []
            for a, b in zip(window, window[1:]):
                pending = keys[bisect.bisect_left(keys, a):bisect.bisect_left(keys, b)]
                stalls.append(b - pending[0] if pending else 0)
        out = dict(case=case, updates=len(window) - 1 - (not after),
                   inputGapMs=round(1000 * late, 1),
                   longestStallMs=round(1000 * max(stalls), 1),
                   medianGapMs=round(1000 * statistics.median(gaps), 1))
        if case in KEYS:
            latency = []
            for t in keys:
                later = [u for u in shown if u >= t]
                latency.append(1000 * (later[0] - t) if later else float('inf'))
            latency.sort()
            out.update(keys=len(keys), p95Ms=round(latency[int(.95 * (len(latency) - 1))], 1),
                       medianMs=round(statistics.median(latency), 1),
                       maxMs=round(latency[-1], 1))
        else:
            out.update(events=keys[0], eventsPerSecond=round(keys[0] / 10))
        log = root / 'paints.log'
        if log.exists():
            freq = ctypes.c_int64()
            kernel.QueryPerformanceFrequency(ctypes.byref(freq))
            paints = [tuple(int(v) for v in line.split()) for line in log.read_text().split('\n') if line]
            began = [b / freq.value for b, _, _ in paints if start <= b / freq.value <= end]
            marks = [start] + began + [end]
            out.update(paintGapMs=round(1000 * max(b - a for a, b in zip(marks, marks[1:])), 1),
                       paints=len(began), forced=sum(f for b, _, f in paints if start <= b / freq.value <= end))
        return out
    finally:
        for h in hogs:
            h.kill()
        stop(process)


def flood(hwnd, until):
    # Posted messages outrank input and WM_PAINT, so a queue that never
    # drains holds back synthesized paints (zed-industries/zed#63489).
    while time.perf_counter() < until:
        for _ in range(16):
            user.PostMessageW(hwnd, 0, 0, 0)
        time.sleep(0)


def window_of(process):
    found = []

    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def visit(handle, unused):
        pid = wintypes.DWORD()
        user.GetWindowThreadProcessId(wintypes.HWND(handle), ctypes.byref(pid))
        if pid.value == process.pid and user.IsWindowVisible(wintypes.HWND(handle)):
            found.append(handle)
            return False
        return True

    user.EnumWindows(visit, 0)
    return found[0]


def focus_editor(process):
    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def activate(handle, unused):
        pid = wintypes.DWORD()
        user.GetWindowThreadProcessId(wintypes.HWND(handle), ctypes.byref(pid))
        if pid.value == process.pid and user.IsWindowVisible(wintypes.HWND(handle)):
            user.SetForegroundWindow(wintypes.HWND(handle))
            return False
        return True

    user.EnumWindows(activate, 0)
    time.sleep(.25)
    user.SetCursorPos(610, 339)
    user.mouse_event(2, 0, 0, 0, 0)
    user.mouse_event(4, 0, 0, 0, 0)
    time.sleep(.15)
    focused(process)
    user.keybd_event(17, 0, 0, 0)
    key(36)
    user.keybd_event(17, 0, 2, 0)
    user.SetCursorPos(1200, 780)
    time.sleep(.6)


def stalls(args, camera, root, kinds, builds, data):
    cases = args.cases.split(',')
    if not set(cases) <= set(CASES):
        raise SystemExit(f"Cases are {', '.join(CASES)}")
    data['repeat'] = repeat()
    data['stalls'] = []
    for block in range(args.rounds):
        # Rotate the order of builds each round.
        order = kinds[block % len(kinds):] + kinds[:block % len(kinds)]
        for case in cases:
            for kind in order:
                row = stall(camera, root / f'{kind}-{case}-{block}', args.fixture, builds[kind], case,
                            args.tick_ms, args.hog)
                row.update(block=block, kind=kind)
                data['stalls'].append(row)
                (root / 'keyboard.json').write_text(json.dumps(data, indent=2))
                print(json.dumps(row), flush=True)
                time.sleep(.5)
    for case in cases:
        for kind in kinds:
            rows = [r for r in data['stalls'] if r['kind'] == kind and r['case'] == case]
            fields = [f for f in ('longestStallMs', 'medianGapMs', 'p95Ms', 'medianMs', 'maxMs', 'paintGapMs', 'inputGapMs',
                                  'eventsPerSecond', 'cpuPercent') if f in rows[0]]
            print(case, kind, ' '.join(f"{f} {statistics.median(r[f] for r in rows)}" for f in fields))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('output', type=Path)
    parser.add_argument('fixture', type=Path)
    parser.add_argument('builds', type=Path, nargs='+')
    parser.add_argument('--pairs', type=int, default=12)
    parser.add_argument('--rounds', type=int, default=3)
    parser.add_argument('--cases', help=f"comma-separated, from {','.join(CASES)}")
    parser.add_argument('--tick-ms', type=int, default=16, help="background render interval")
    parser.add_argument('--hog', type=int, default=0, help="busy processes during each case")
    args = parser.parse_args()
    if (user.GetSystemMetrics(0), user.GetSystemMetrics(1), user.GetDpiForSystem()) != (1280, 800, 96):
        raise SystemExit("Expected 1280x800 at 100%")
    root = args.output.resolve()
    root.mkdir()
    kinds = [f'{i}-{Path(str(path).split(";")[0]).stem}' for i, path in enumerate(args.builds)]
    builds = dict(zip(kinds, args.builds))
    data = dict(platform=platform.platform(), device=dxcam.device_info().strip(),
                builds={kind: str(build) for kind, build in builds.items()},
                sha256={name: hashlib.sha256(Path(str(path).split(';')[0]).read_bytes()).hexdigest()
                        for name, path in [('fixture', args.fixture), *builds.items()]}, trials=[])
    orders = list(itertools.permutations(kinds)) * args.rounds
    camera = dxcam.create(output_color='BGRA')
    if args.cases:
        try:
            return stalls(args, camera, root, kinds, builds, data)
        finally:
            camera.release()
    try:
        for block, order in enumerate(orders):
            for kind in order:
                times, stream = trial(camera, root / f'{kind}-{block}', args.fixture,
                                      builds[kind], args.pairs, block + 42)
                data['trials'].append(dict(block=block, kind=kind, insert=times[::2],
                                           backspace=times[1::2], burst=stream))
                (root / 'keyboard.json').write_text(json.dumps(data, indent=2))
                print(block, kind, statistics.median(times[::2]), statistics.median(times[1::2]), flush=True)
                time.sleep(.5)
    finally:
        camera.release()
    for kind in kinds:
        rows = [t for t in data['trials'] if t['kind'] == kind]
        print(kind, 'insert median', statistics.median(v for t in rows for v in t['insert']),
              'backspace median', statistics.median(v for t in rows for v in t['backspace']))


if __name__ == '__main__':
    main()
