#!/usr/bin/env python3
"""Run all Z3 formal verification suites for Writan."""
from __future__ import annotations

import pathlib
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
SCRIPTS = [
    "verify_sheets_and_core.py",
    "verify_word_pdf_and_app.py",
    "verify_slides_and_security.py",
]


def main() -> int:
    failed = 0
    for name in SCRIPTS:
        script = HERE / name
        print(f"\n>>> Running {name}")
        proc = subprocess.run([sys.executable, "-u", str(script)], check=False)
        if proc.returncode != 0:
            failed += 1
    if failed:
        print(f"\nFAILED: {failed}/{len(SCRIPTS)} formal suites failed.")
        return 1
    print(f"\nALL {len(SCRIPTS)} Z3 FORMAL VERIFICATION SUITES PASSED.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
