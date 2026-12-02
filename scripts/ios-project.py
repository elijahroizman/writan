"""Finishes the Xcode project that `tauri ios init` generates (src-tauri/gen/apple), before
`xcodegen generate`. Used by .github/workflows/mobile.yml and testflight.yml.

- Links SystemConfiguration and libresolv: sharing (iroh) reads the network setup and the DNS
  servers through them, and the generated project doesn't link them.
- Adds the privacy manifest (src-tauri/ios/PrivacyInfo.xcprivacy).
- Makes the app icon the one 1024 px opaque square iOS wants (src-tauri/icons/ios/AppIcon-1024.png).
"""
import json
import shutil
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parent.parent
APPLE = ROOT / 'src-tauri' / 'gen' / 'apple'
PROJECT = APPLE / 'project.yml'
ICON = ROOT / 'src-tauri' / 'icons' / 'ios' / 'AppIcon-1024.png'

project = yaml.safe_load(PROJECT.read_text())
for name, target in project['targets'].items():
    if not name.endswith('_iOS'):
        continue
    deps = target.setdefault('dependencies', [])
    if not any(d.get('sdk') == 'SystemConfiguration.framework' for d in deps):
        deps.append({'sdk': 'SystemConfiguration.framework'})
    base = target.setdefault('settings', {}).setdefault('base', {})
    flags = base.get('OTHER_LDFLAGS', ['$(inherited)'])
    if isinstance(flags, str):
        flags = flags.split()
    if '-lresolv' not in flags:
        flags.append('-lresolv')
    base['OTHER_LDFLAGS'] = flags

    sources = target.setdefault('sources', [])
    manifest = '../../ios/PrivacyInfo.xcprivacy'
    if not any((s if isinstance(s, str) else s.get('path')) == manifest for s in sources):
        sources.append({'path': manifest, 'buildPhase': 'resources'})
    print(f'{name}: links {[d.get("sdk") for d in deps if "sdk" in d]} {flags}, privacy manifest added')
PROJECT.write_text(yaml.safe_dump(project, sort_keys=False))

catalogs = sorted(APPLE.glob('**/Assets.xcassets'))
if not catalogs:
    raise SystemExit(f'No Assets.xcassets in {APPLE}, so the app would have no icon.')
icon_set = catalogs[0] / 'AppIcon.appiconset'
if icon_set.exists():
    shutil.rmtree(icon_set)
icon_set.mkdir(parents=True)
shutil.copy(ICON, icon_set / ICON.name)
(icon_set / 'Contents.json').write_text(json.dumps({
    'images': [{'filename': ICON.name, 'idiom': 'universal', 'platform': 'ios', 'size': '1024x1024'}],
    'info': {'author': 'xcode', 'version': 1},
}, indent=2))
print(f'icon: {icon_set.relative_to(ROOT)}')
