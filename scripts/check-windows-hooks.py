#!/usr/bin/env python3
"""Compile installer and uninstaller hooks with the system NSIS, without a Windows build."""
from pathlib import Path
import subprocess
import tempfile

installer = Path(__file__).resolve().parents[1] / "desktop/services/windows/installer.nsi"
with tempfile.TemporaryDirectory(prefix="writan-nsis-") as directory:
    for arch in ("x64", "arm64"):
        output = Path(directory) / f"{arch}-setup.exe"
        subprocess.run(["makensis", "-V2", f"-DARCH={arch}", "-DVERSION=1.1.0",
                        f"-DOUTPUT={output}", f"-DBINARY={installer}", str(installer)], check=True)
        assert output.stat().st_size > 0
print("Both native installer and uninstaller targets compile.")
