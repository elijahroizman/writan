"""Finishes the Xcode project that `tauri ios init` generates (src-tauri/gen/apple), before
`xcodegen generate`. Used by .github/workflows/mobile.yml and testflight.yml.

- Links SystemConfiguration and libresolv: sharing (iroh) reads the network setup and the DNS
  servers through them, and the generated project doesn't link them.
- Adds the privacy manifest (src-tauri/ios/PrivacyInfo.xcprivacy).
- Adds the app's native code (src-tauri/ios/Native): no bar above the keyboard, no black behind it.
- Adds the Controls widget extension (src-tauri/ios/Controls): Scan in Control Centre and on the
  Action button. It needs iOS 18; the app itself still runs on older versions without it. Its
  action (src-tauri/ios/Shared) is built into the app as well, where iOS runs it.
- Makes the app icon the one 1024 px opaque square iOS wants (src-tauri/icons/ios/AppIcon-1024.png).
"""
import json
import os
import plistlib
import shutil
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parent.parent
APPLE = ROOT / 'src-tauri' / 'gen' / 'apple'
PROJECT = APPLE / 'project.yml'
ICON = ROOT / 'src-tauri' / 'icons' / 'ios' / 'AppIcon-1024.png'
CONTROLS = 'WritanControls'

project = yaml.safe_load(PROJECT.read_text())


def add_source(target, path, **extra):
    sources = target.setdefault('sources', [])
    if not any((s if isinstance(s, str) else s.get('path')) == path for s in sources):
        sources.append({'path': path, **extra})


def team():
    """The signing team the app uses, so the extension signs the same way."""
    for group in (project.get('settingGroups') or {}).values():
        found = ((group or {}).get('base') or {}).get('DEVELOPMENT_TEAM')
        if found:
            return found
    return os.environ.get('APPLE_DEVELOPMENT_TEAM')


app_name = next(name for name in project['targets'] if name.endswith('_iOS'))
app = project['targets'][app_name]

deps = app.setdefault('dependencies', [])
if not any(d.get('sdk') == 'SystemConfiguration.framework' for d in deps):
    deps.append({'sdk': 'SystemConfiguration.framework'})
base = app.setdefault('settings', {}).setdefault('base', {})
flags = base.get('OTHER_LDFLAGS', ['$(inherited)'])
if isinstance(flags, str):
    flags = flags.split()
if '-lresolv' not in flags:
    flags.append('-lresolv')
base['OTHER_LDFLAGS'] = flags

add_source(app, '../../ios/PrivacyInfo.xcprivacy', buildPhase='resources')
add_source(app, '../../ios/Native')
# Scan's action runs in the app when the control opens it, so the app builds it too.
add_source(app, '../../ios/Shared')
base.setdefault('SWIFT_VERSION', '5.0')

# The extension's versions must match the app's, or App Store Connect refuses the upload.
app_info = (app.get('info') or {}).get('properties') or {}
plist = APPLE / ((app.get('info') or {}).get('path') or f'{app_name}/Info.plist')
if plist.exists():
    app_info = {**plistlib.loads(plist.read_bytes()), **app_info}
version = str(app_info.get('CFBundleShortVersionString', '1.0.0'))
build = str(app_info.get('CFBundleVersion', version))
bundle_id = ((project.get('settingGroups') or {}).get('app', {}).get('base') or {}).get('PRODUCT_BUNDLE_IDENTIFIER') or 'com.eliroizman.writan'
controls_settings = {
    'PRODUCT_BUNDLE_IDENTIFIER': f'{bundle_id}.controls',
    'PRODUCT_NAME': CONTROLS,
    'SWIFT_VERSION': '5.0',
    'TARGETED_DEVICE_FAMILY': '1,2',
    'CODE_SIGN_STYLE': 'Automatic',
    'SKIP_INSTALL': 'YES',
    'APPLICATION_EXTENSION_API_ONLY': 'YES',
    'ENABLE_BITCODE': 'NO',
}
if team():
    controls_settings['DEVELOPMENT_TEAM'] = team()
project['targets'][CONTROLS] = {
    'type': 'app-extension',
    'platform': 'iOS',
    'deploymentTarget': '18.0',
    'sources': [{'path': '../../ios/Controls'}, {'path': '../../ios/Shared'}],
    'info': {
        'path': f'{CONTROLS}/Info.plist',
        'properties': {
            'CFBundleDisplayName': 'Writan',
            'CFBundleShortVersionString': version,
            'CFBundleVersion': build,
            'NSExtension': {'NSExtensionPointIdentifier': 'com.apple.widgetkit-extension'},
        },
    },
    'settings': {'base': controls_settings},
}
if not any(d.get('target') == CONTROLS for d in deps):
    deps.append({'target': CONTROLS, 'embed': True, 'codeSign': True})

print(f'{app_name}: links SystemConfiguration and -lresolv, privacy manifest, native code; embeds {CONTROLS} {version} ({build}) as {bundle_id}.controls')
PROJECT.write_text(yaml.safe_dump(project, sort_keys=False))
print(PROJECT.read_text())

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
