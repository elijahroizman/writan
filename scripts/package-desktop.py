"""Build native installers around an already built Writan release executable."""
import argparse
import base64
import json
import os
from pathlib import Path
import platform
import plistlib
import secrets
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
SERVICE = ROOT / 'desktop/services'
APP = ROOT / 'desktop/app'
CONFIG = json.loads((SERVICE / 'desktop.json').read_text())
BUNDLE = CONFIG['bundle']
VERSION = CONFIG['version']
ASSOCIATIONS = BUNDLE['fileAssociations']


def run(*args, **kw):
    subprocess.run(args, check=True, **kw)


def copy(src, dest, mode=0o644):
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(src, dest)
    dest.chmod(mode)


def sign(path):
    run('node', ROOT / 'scripts/sign.mjs', path)


def linux(release, work, arch, packages):
    for kind in packages:
        config = BUNDLE['linux'][kind]
        stage = work / kind
        out = release / 'bundle' / kind
        out.mkdir(parents=True, exist_ok=True)
        copy(release / 'writan', stage / 'usr/bin/writan', 0o755)
        copy(SERVICE / 'linux/workspace', stage / 'usr/bin/workspace', 0o755)
        for name, source in config['files'].items():
            copy(SERVICE / source, stage / name.lstrip('/'), 0o755 if '/servicemenus/' in name else 0o644)
        for size, file in [(32,'32x32'),(128,'128x128'),(256,'128x128@2x'),(512,'icon')]:
            copy(SERVICE / f'icons/{file}.png', stage / f'usr/share/icons/hicolor/{size}x{size}/apps/writan.png')
        mime = sorted({item['mimeType'] for item in ASSOCIATIONS if item.get('mimeType')})
        entry = stage / 'usr/share/applications/Writan.desktop'
        entry.parent.mkdir(exist_ok=True, parents=True)
        template = (SERVICE / 'linux/main.desktop').read_text()
        entry.write_text(template.replace('{{exec}}', 'writan').replace('{{icon}}', 'writan')
                         .replace('{{categories}}', 'Office;WordProcessor;')
                         .replace('{{comment}}', BUNDLE['shortDescription'])
                         .replace('{{mime_type}}', ';'.join(mime) + ';'))
        if kind == 'deb':
            cpu = 'arm64' if arch == 'aarch64' else 'amd64'
            control = stage / 'DEBIAN/control'
            control.parent.mkdir()
            control.write_text(f"""Package: writan
Version: {VERSION}
Architecture: {cpu}
Section: editors
Priority: optional
Maintainer: Writan <elijah.roizman@gmail.com>
Depends: {', '.join(config['depends'])}
Provides: workspace
Replaces: workspace
Description: {BUNDLE['shortDescription']}
""")
            for key, name in [('postInstallScript','postinst'),('postRemoveScript','postrm')]:
                copy(SERVICE / config[key], control.parent / name, 0o755)
            run('dpkg-deb', '--root-owner-group', '-b', stage, out / f'Writan_{VERSION}_{cpu}.deb')
        else:
            base = VERSION.split('-')[0]
            rel = '0.nightly.' + VERSION.split('.')[-1] if '-nightly.' in VERSION else '1'
            spec = work / 'writan.spec'
            spec.write_text(f"""Name: writan
Version: {base}
Release: {rel}
Summary: {BUNDLE['shortDescription']}
License: MIT
Requires: {', '.join(config['depends'])}
Provides: workspace
Obsoletes: workspace < 0.10.0
%description
{BUNDLE['shortDescription']}
%install
mkdir -p "%{{buildroot}}"
cp -a "{stage}/usr" "{stage}/etc" "%{{buildroot}}/"
%post
{(SERVICE / config['postInstallScript']).read_text()}
%postun
{(SERVICE / config['postRemoveScript']).read_text()}
%files
/usr/bin/writan
/usr/bin/workspace
/etc/pki/rpm-gpg/RPM-GPG-KEY-writan
/usr/share/*
""")
            run('rpmbuild', '-bb', '--define', f'_topdir {work}/rpm-build', '--target', arch, spec)
            rpm, = (work / 'rpm-build/RPMS').glob('*/*.rpm')
            copy(rpm, out / f'Writan-{base}-{rel}.{arch}.rpm')


def mac(release, work, arch):
    bundle = release / 'bundle'
    app = bundle / 'macos/Writan.app'
    info = plistlib.loads((SERVICE / 'Info.plist').read_bytes())
    info.update(CFBundleIdentifier=CONFIG['identifier'], CFBundleName='Writan',
                CFBundleDisplayName='Writan', CFBundleExecutable='writan',
                CFBundleShortVersionString=VERSION.split('-')[0], CFBundleVersion=VERSION.split('-')[0],
                CFBundlePackageType='APPL', CFBundleIconFile='icon.icns', NSHighResolutionCapable=True,
                LSMinimumSystemVersion=BUNDLE['macOS']['minimumSystemVersion'])
    info['CFBundleDocumentTypes'] = [
        {'CFBundleTypeName':item['name'], 'CFBundleTypeRole':item.get('role','Editor'),
         'LSHandlerRank':item.get('rank','Alternate'),
         **({'CFBundleTypeExtensions':item['ext']} if item['ext'] else {}),
         **({'LSItemContentTypes':item['contentTypes']} if 'contentTypes' in item else {})}
        for item in ASSOCIATIONS]
    copy(release / 'writan', app / 'Contents/MacOS/writan', 0o755)
    copy(SERVICE / 'icons/icon.icns', app / 'Contents/Resources/icon.icns')
    (app / 'Contents/Info.plist').write_bytes(plistlib.dumps(info))
    identity = os.environ.get('APPLE_SIGNING_IDENTITY') or '-'
    signed = identity != '-'
    if signed:
        keychain = str(work / 'signing.keychain-db')
        password = secrets.token_hex(32)
        cert = work / 'cert.p12'
        cert.write_bytes(base64.b64decode(os.environ['APPLE_CERTIFICATE']))
        run('security','create-keychain','-p',password,keychain)
        run('security','unlock-keychain','-p',password,keychain)
        run('security','import',cert,'-k',keychain,'-P',os.environ['APPLE_CERTIFICATE_PASSWORD'],'-T','/usr/bin/codesign')
        run('security','set-key-partition-list','-S','apple-tool:,apple:,codesign:','-s','-k',password,keychain)
    def codesign(file):
        options = ['--keychain',keychain,'--timestamp','--options','runtime'] if signed else []
        run('codesign','--force','--sign',identity,*options,file)
    try:
        codesign(app)
        if signed:
            archive = work / 'Writan.zip'
            run('ditto','-c','-k','--keepParent',app,archive)
            run('xcrun','notarytool','submit',archive,'--key',os.environ['APPLE_API_KEY_PATH'],
                '--key-id',os.environ['APPLE_API_KEY'],'--issuer',os.environ['APPLE_API_ISSUER'],'--wait')
            run('xcrun','stapler','staple',app)
        cpu = 'aarch64' if arch == 'aarch64' else 'x64'
        tarball = app.parent / f'Writan_{cpu}.app.tar.gz'
        run('tar','-czf',tarball,'-C',app.parent,app.name)
        if signed:
            sign(tarball)
        disk = work / 'disk'
        run('ditto',app,disk / app.name)
        (disk / 'Applications').symlink_to('/Applications')
        dmg = bundle / f'dmg/Writan_{VERSION}_{cpu}.dmg'
        dmg.parent.mkdir(parents=True, exist_ok=True)
        run('hdiutil','create','-ov','-format','UDZO','-volname','Writan','-srcfolder',disk,dmg)
        if signed:
            codesign(dmg)
    finally:
        if signed:
            run('security','delete-keychain',keychain)


def windows(release, arch):
    cpu = 'arm64' if arch == 'aarch64' else 'x64'
    installer = release / f'bundle/nsis/Writan_{VERSION}_{cpu}-setup.exe'
    installer.parent.mkdir(parents=True,exist_ok=True)
    nsis = shutil.which('makensis') or Path(os.environ['ProgramFiles(x86)']) / 'NSIS/makensis.exe'
    run(nsis,f'/DARCH={cpu}',f'/DVERSION={VERSION}',f'/DOUTPUT={installer}',
        f'/DBINARY={release / "writan.exe"}',SERVICE / 'windows/installer.nsi')
    if os.environ.get('WRITAN_SIGNING_PRIVATE_KEY'):
        sign(installer)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target')
    parser.add_argument('--linux',nargs='+',choices=['deb','rpm'],default=['deb','rpm'])
    args = parser.parse_args()
    target = args.target or ''
    cpu = (target.split('-')[0] or platform.machine()).lower()
    if cpu not in ('x86_64','amd64','arm64','aarch64'):
        parser.error(f'Unsupported architecture {cpu}')
    arch = 'aarch64' if cpu in ('arm64','aarch64') else 'x86_64'
    release = APP / 'target' / target / 'release'
    with tempfile.TemporaryDirectory() as tmp:
        if sys.platform == 'darwin':
            mac(release,Path(tmp),arch)
        elif sys.platform == 'win32':
            windows(release,arch)
        elif sys.platform.startswith('linux'):
            linux(release,Path(tmp),arch,args.linux)
        else:
            parser.error(f'Unsupported operating system {sys.platform}')


if __name__ == '__main__':
    main()
