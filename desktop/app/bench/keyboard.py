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
"""
import argparse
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
import time
import zlib
from zipfile import ZipFile, BadZipFile
from xml.etree import ElementTree

import dxcam

user = ctypes.windll.user32
user.GetForegroundWindow.restype = wintypes.HWND
user.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]
user.SetProcessDPIAware()
# After Ctrl+Home, the first line shifts under this strip in both apps.
# Exclude caret, cursor, chrome and the taskbar.
REGION = (480, 43, 660, 208)
LETTER, BACKSPACE = 0x4D, 8


def key(vk):
    user.keybd_event(vk, 0, 0, 0)
    user.keybd_event(vk, 0, 2, 0)


def focused(process):
    pid = wintypes.DWORD()
    user.GetWindowThreadProcessId(user.GetForegroundWindow(), ctypes.byref(pid))
    if process.poll() is not None or pid.value != process.pid:
        raise RuntimeError("Lost foreground editor")


def frame(camera):
    pixels = camera.grab(region=REGION)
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


def trial(camera, root, fixture, binary, count, seed):
    root.mkdir()
    stem = root / 'word'
    shutil.copyfile(fixture, stem.with_suffix('.docx'))
    env = dict(os.environ, WRITAN_GPUI_PROBE=str(stem))
    process = subprocess.Popen([str(binary)], env=env)
    try:
        deadline = time.monotonic() + 45
        while not stem.with_suffix('.json').exists():
            if process.poll() is not None or time.monotonic() > deadline:
                raise RuntimeError("Benchmark startup failed")
            time.sleep(.05)
        time.sleep(.5)
        if json.loads(stem.with_suffix('.json').read_bytes()).get('pages') != 7:
            raise RuntimeError("Unexpected document")
        times = measure(camera, process, count, seed)
        time.sleep(.3)
        # The probe's save leaves the tab on the saved copy, so Ctrl+S writes there.
        return times, burst(camera, process, stem.with_suffix('.saved.docx'))
    finally:
        if process.poll() is None:
            subprocess.run(['taskkill', '/T', '/F', '/PID', str(process.pid)],
                           stdout=subprocess.DEVNULL, check=True)
            process.wait(timeout=10)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('output', type=Path)
    parser.add_argument('fixture', type=Path)
    parser.add_argument('builds', type=Path, nargs='+')
    parser.add_argument('--pairs', type=int, default=12)
    parser.add_argument('--rounds', type=int, default=3)
    args = parser.parse_args()
    if (user.GetSystemMetrics(0), user.GetSystemMetrics(1), user.GetDpiForSystem()) != (1280, 800, 96):
        raise SystemExit("Expected 1280x800 at 100%")
    root = args.output.resolve()
    root.mkdir()
    kinds = [f'{i}-{path.stem}' for i, path in enumerate(args.builds)]
    builds = dict(zip(kinds, (path.resolve() for path in args.builds)))
    data = dict(platform=platform.platform(), device=dxcam.device_info().strip(),
                sha256={name: hashlib.sha256(path.read_bytes()).hexdigest()
                        for name, path in [('fixture', args.fixture), *builds.items()]}, trials=[])
    orders = list(itertools.permutations(kinds)) * args.rounds
    camera = dxcam.create(output_color='BGRA')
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
