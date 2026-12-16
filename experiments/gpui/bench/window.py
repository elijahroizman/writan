"""Exercise the native window. A successful cross-compile alone proves no GPU support."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time
from zipfile import ZipFile

out = Path("desktop-report").resolve()
out.mkdir(exist_ok=True)
shutil.copyfile(sys.argv[2], out / "word.docx")
report = out / "word.json"
with (out / "launch.log").open("w") as log:
    p = subprocess.Popen(
        [str(Path(sys.argv[1]).resolve())],
        stdout=log, stderr=subprocess.STDOUT,
        env=dict(os.environ, WRITAN_GPUI_PROBE=str(out / "word")),
    )
    try:
        deadline = time.monotonic() + 45
        while not report.exists() and p.poll() is None and time.monotonic() < deadline:
            time.sleep(0.1)
    finally:
        if p.poll() is None:
            p.terminate()
            p.wait(timeout=10)
print((out / "launch.log").read_text(errors="replace"))
if not report.exists():
    sys.exit(f"No rendered Word result on this runner (exit {p.returncode})")
result = json.loads(report.read_bytes())
if "error" in result:
    sys.exit(result["error"])
assert result["pages"] == 7
assert "Unsaved draft" in (out / "word.txt").read_text(encoding="utf8")
with ZipFile(out / "word.saved.docx") as doc:
    assert b"Unsaved draft" in doc.read("word/document.xml")
print("Rendered seven pages, scrolled, and verified both exports")
