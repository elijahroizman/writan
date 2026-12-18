"""Check that the update files scripts/package-desktop.py made are what the Tauri app's updater installs.

Copies of the Tauri app read latest.json and install its files: the NSIS installer on Windows, and
on macOS Writan_<arch>.app.tar.gz, whose first folder the updater drops before it puts the rest in
place of the running app. This compares the Mac bundle with the one in the latest release, and
checks each signature beside a file against the updater key in desktop/services/desktop.json.

Usage: python scripts/check-update-bundle.py desktop/app/target/<target>/release/bundle
"""
import io
import json
from pathlib import Path
import plistlib
import re
import subprocess
import sys
import tarfile
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
CONFIG = json.loads((ROOT / 'desktop/services/desktop.json').read_text())
LATEST = 'https://github.com/elijahroizman/writan/releases/latest/download/'


def fail(message):
    sys.exit(f'check-update-bundle: {message}')


def verify(path):
    sig = Path(f'{path}.sig')
    if not sig.exists():
        print(f'{path.name}: unsigned, signature not checked')
        return
    subprocess.run(['node', ROOT / 'scripts/sign.mjs', '--verify', path], check=True)


def app_layout(data):
    """The entries under the app folder, the executable's mode and Info.plist, from a .app.tar.gz."""
    with tarfile.open(fileobj=io.BytesIO(data), mode='r:gz') as tar:
        members = tar.getmembers()
        roots = {m.name.split('/')[0] for m in members}
        if roots != {'Writan.app'}:
            fail(f'the archive should hold Writan.app alone, not {sorted(roots)}')
        names = {m.name for m in members}
        info = plistlib.loads(tar.extractfile('Writan.app/Contents/Info.plist').read())
        exe = f"Writan.app/Contents/MacOS/{info['CFBundleExecutable']}"
        if exe not in names:
            fail(f'{exe} is missing')
        if not tar.getmember(exe).mode & 0o111:
            fail(f'{exe} is not executable')
    return info


def mac(bundle):
    files = list((bundle / 'macos').glob('*.app.tar.gz'))
    if len(files) != 1 or not re.fullmatch(r'Writan_(aarch64|x64)\.app\.tar\.gz', files[0].name):
        fail(f'expected one Writan_<aarch64|x64>.app.tar.gz, found {[f.name for f in files]}')
    path = files[0]
    ours = app_layout(path.read_bytes())
    with urllib.request.urlopen(LATEST + path.name) as reply:
        theirs = app_layout(reply.read())
    for key in ('CFBundleIdentifier', 'CFBundleExecutable', 'CFBundleName', 'CFBundlePackageType'):
        if ours.get(key) != theirs.get(key):
            fail(f'{key} is {ours.get(key)!r}, the released app has {theirs.get(key)!r}')
    if ours['CFBundleIdentifier'] != CONFIG['identifier']:
        fail('the bundle identifier is not the one in desktop.json')
    print(f"{path.name}: same layout, identifier and executable as the released app")
    verify(path)


def windows(bundle):
    version = CONFIG['version']
    files = list((bundle / 'nsis').glob('*-setup.exe'))
    pattern = rf'Writan_{re.escape(version)}_(x64|arm64)-setup\.exe'
    if len(files) != 1 or not re.fullmatch(pattern, files[0].name):
        fail(f'expected one installer named like Writan_{version}_x64-setup.exe, found {[f.name for f in files]}')
    print(f'{files[0].name}: named as scripts/update-feed.sh expects')
    verify(files[0])


def main():
    bundle = Path(sys.argv[1])
    if (bundle / 'macos').exists():
        mac(bundle)
    elif (bundle / 'nsis').exists():
        windows(bundle)
    else:
        fail(f'no macos or nsis folder in {bundle}')


if __name__ == '__main__':
    main()
