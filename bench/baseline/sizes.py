"""Collect binary and installer sizes for all six desktop targets.

Usage: python3 bench/baseline/sizes.py OUT_JSON --main-release TAG --main-run RUN_ID
           --gpui-run RUN_ID [--main-linux-binary PATH]

main: the installers on the GitHub release TAG (a nightly built from main),
plus the linux-X64 and linux-ARM64 artifacts of the Nightly run RUN_ID that
built it. Binaries come out of the .deb files and the macOS .app.tar.gz
update bundles. NSIS keeps the Windows binary compressed inside the
installer, and nothing here unpacks NSIS, so main's Windows binaries stay
unknown and only the installers are compared there.
GPUI: the gpui-<target> (bare binary) and gpui-installers-<target> artifacts
of a gpui-native.yml run.
--main-linux-binary adds the Linux x64 binary built from the exact main
commit under test, which the nightly may predate.
Only downloads and unpacks; it never compiles.
"""
import argparse
import json
import subprocess as sp
import tarfile
import tempfile
from pathlib import Path

REPO = "elijahroizman/writan"
TARGETS = {
    "x86_64-unknown-linux-gnu": dict(deb="amd64", linux="linux-X64"),
    "aarch64-unknown-linux-gnu": dict(deb="arm64", linux="linux-ARM64"),
    "x86_64-pc-windows-msvc": dict(exe="_x64-setup.exe"),
    "aarch64-pc-windows-msvc": dict(exe="_arm64-setup.exe"),
    "x86_64-apple-darwin": dict(dmg="_x64.dmg", app="Writan_x64.app.tar.gz"),
    "aarch64-apple-darwin": dict(dmg="_aarch64.dmg", app="Writan_aarch64.app.tar.gz"),
}


def kind(name):
    for ext in (".deb", ".rpm", ".pkg.tar.zst", "-setup.exe", ".dmg", ".app.tar.gz"):
        if name.endswith(ext):
            return ext.lstrip(".-")
    return None


def deb_binary(deb, tmp):
    d = Path(tempfile.mkdtemp(dir=tmp))
    sp.run(["dpkg-deb", "-x", str(deb), str(d)], check=True)
    b = d / "usr/bin/writan"
    return b.stat().st_size if b.exists() else None


def app_binary(tgz):
    with tarfile.open(tgz) as t:
        for m in t.getmembers():
            if m.name.endswith("Contents/MacOS/writan"):
                return m.size
    return None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out", type=Path)
    ap.add_argument("--main-release", required=True)
    ap.add_argument("--main-run", required=True)
    ap.add_argument("--gpui-run", required=True)
    ap.add_argument("--main-linux-binary", type=Path)
    args = ap.parse_args()
    tmp = Path(tempfile.mkdtemp(prefix="sizes-"))
    result = {t: dict(mainInstallers={}, gpuiInstallers={}) for t in TARGETS}

    rel = tmp / "release"
    sp.run(["gh", "release", "download", args.main_release, "-R", REPO, "-D", str(rel),
            "-p", "*.dmg", "-p", "*-setup.exe", "-p", "*.app.tar.gz"], check=True)
    for t, spec in TARGETS.items():
        for f in rel.iterdir():
            if ("exe" in spec and f.name.endswith(spec["exe"])) or ("dmg" in spec and f.name.endswith(spec["dmg"])):
                result[t]["mainInstallers"][kind(f.name)] = f.stat().st_size
            if "app" in spec and f.name == spec["app"]:
                result[t]["mainInstallers"]["app.tar.gz"] = f.stat().st_size
                result[t]["mainBinary"] = app_binary(f)
    for t, spec in TARGETS.items():
        if "linux" not in spec:
            continue
        d = tmp / spec["linux"]
        sp.run(["gh", "run", "download", args.main_run, "-R", REPO, "-n", spec["linux"], "-D", str(d)], check=True)
        for f in d.rglob("*"):
            k = kind(f.name)
            if k:
                result[t]["mainInstallers"][k] = f.stat().st_size
                if k == "deb":
                    result[t]["mainBinary"] = deb_binary(f, tmp)

    for t in TARGETS:
        d = tmp / f"gpui-{t}"
        sp.run(["gh", "run", "download", args.gpui_run, "-R", REPO, "-n", f"gpui-{t}", "-D", str(d)], check=False)
        for f in d.glob("writan*"):
            result[t]["gpuiBinary"] = f.stat().st_size
        d = tmp / f"gpui-installers-{t}"
        sp.run(["gh", "run", "download", args.gpui_run, "-R", REPO, "-n", f"gpui-installers-{t}", "-D", str(d)], check=False)
        for f in d.rglob("*"):
            k = kind(f.name)
            if k:
                result[t]["gpuiInstallers"][k] = f.stat().st_size

    note = (f"main's installers and binaries come from release {args.main_release} (Nightly run {args.main_run}); "
            f"GPUI's from gpui-native.yml run {args.gpui_run}. main's Windows binaries are packed inside NSIS and "
            "were not unpacked, so Windows compares installers only.")
    if args.main_linux_binary:
        x = result["x86_64-unknown-linux-gnu"]
        x["mainBinaryNightly"] = x.get("mainBinary")
        x["mainBinary"] = args.main_linux_binary.stat().st_size
        note += " The Linux x64 main binary is the one built from the commit under test."
    args.out.write_text(json.dumps(dict(note=note, targets=result), indent=1))
    print(json.dumps(result, indent=1))


if __name__ == "__main__":
    main()
