"""Make each app's seed profile: onboarding finished, analytics off.

Usage: python3 bench/baseline/seed.py SEEDS_DIR main BIN
       python3 bench/baseline/seed.py SEEDS_DIR gpui BIN

Starts the app on the baseline display with an empty HOME, clicks Continue
through the four onboarding steps (the button sits at the same place in both
apps), quits, and keeps only the saved setting: WebKit's localStorage for
main, workspace.json for GPUI. Both then get analytics turned off, so no run
sends usage data. Everything else in the profile, including caches, is left
out, so each run still starts cold.
"""
import json
import os
import shutil
import signal
import sqlite3
import subprocess as sp
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
DISPLAY = ":77"
STORE = ".local/share/com.eliroizman.workspace"


def main():
    seeds, app, binary = Path(sys.argv[1]), sys.argv[2], Path(sys.argv[3]).resolve()
    sp.run([HERE / "display.sh", "start", DISPLAY[1:]], check=True)
    home = Path(tempfile.mkdtemp(prefix=f"seed-{app}-"))
    env = dict(os.environ, HOME=str(home), DISPLAY=DISPLAY, LANG="C.UTF-8")
    env.pop("DBUS_SESSION_BUS_ADDRESS", None)
    p = sp.Popen(["dbus-run-session", "--", binary], env=env, stdout=sp.DEVNULL, stderr=sp.DEVNULL,
                 start_new_session=True)
    time.sleep(8)
    for _ in range(4):
        sp.run(["xdotool", "mousemove", "930", "664", "click", "1"], env=env, check=True)
        time.sleep(2)
    time.sleep(3)  # Let WebKit write localStorage.
    for c in sp.run(["pgrep", "-s", str(p.pid), "-x", "writan"], capture_output=True, text=True).stdout.split():
        os.kill(int(c), signal.SIGTERM)
    time.sleep(3)
    try:
        os.killpg(p.pid, signal.SIGKILL)
    except OSError:
        pass
    p.wait()
    time.sleep(0.3)
    sp.run(["fusermount3", "-uz", str(home / ".cache/doc")], stderr=sp.DEVNULL)
    out = seeds / app
    shutil.rmtree(out, ignore_errors=True)
    if app == "main":
        db = home / STORE / "localstorage/tauri_localhost_0.localstorage"
        c = sqlite3.connect(db)
        c.execute("PRAGMA wal_checkpoint(TRUNCATE)")
        keys = dict(c.execute("select key, value from ItemTable"))
        if keys.get("workspace.setupDone", b"").decode("utf-16-le") != "2":
            sys.exit(f"main: onboarding did not finish, see {home}")
        c.execute("update ItemTable set value=? where key='workspace.analytics'", ("false".encode("utf-16-le"),))
        c.commit()
        c.execute("PRAGMA journal_mode=DELETE")
        c.close()
        (out / STORE / "localstorage").mkdir(parents=True)
        shutil.copy(db, out / STORE / "localstorage")
    else:
        prefs = json.loads((home / STORE / "workspace.json").read_text())
        if not prefs.get("setup_done"):
            sys.exit(f"gpui: onboarding did not finish, see {home}")
        prefs["analytics"] = False
        (out / STORE).mkdir(parents=True)
        (out / STORE / "workspace.json").write_text(json.dumps(prefs))
    shutil.rmtree(home, ignore_errors=True)
    print(f"{app} seed in {out}")


if __name__ == "__main__":
    main()
