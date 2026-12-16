"""Drive the native workspace in a fresh process with disposable fixtures."""
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import zlib


def chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))


with tempfile.TemporaryDirectory() as tmp:
    folder = Path(tmp)
    for name in ["normal-sheet.xlsx", "normal-deck.pptx", "normal-notes.md", "normal-paper.pdf"]:
        shutil.copyfile(Path(sys.argv[2]) / name, folder / name)
    # Red pixel on the left and blue on the right. Check after flipping and reopening.
    (folder / "pixel.png").write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">2I5B", 2, 1, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(bytes([0, 255, 0, 0, 0, 0, 255])))
        + chunk(b"IEND", b"")
    )
    subprocess.run([str(Path(sys.argv[1]).resolve())], check=True, timeout=90,
                   env=dict(os.environ, WRITAN_GPUI_CHECK=tmp, RUST_BACKTRACE="1"))
    print("Edited, saved and reopened", json.loads((folder / "passed.json").read_text()))
