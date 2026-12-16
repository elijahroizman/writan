import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { check, normalize } from '../../scripts/check-menu-shortcuts.mjs'

function fixture(shortcuts, menu) {
  const dir = mkdtempSync(join(tmpdir(), 'menu-check-'))
  mkdirSync(join(dir, 'src/state'), { recursive: true })
  mkdirSync(join(dir, 'desktop/app/src'), { recursive: true })
  writeFileSync(join(dir, 'src/state/shortcuts.ts'), shortcuts.join('\n'))
  writeFileSync(join(dir, 'desktop/app/src/menus.rs'), menu)
  return dir
}

const line = (id, keys, extra = '') => `  { id: '${id}', label: 'X', group: 'G', scope: 'app', keys: ${keys}${extra} },`

test('the repo gives every app shortcut a native menu item', () => {
  assert.deepEqual(check(process.cwd()), [])
})

test('normalize matches Mac glyphs and accelerators in any order', () => {
  assert.equal(normalize('⌥⇧⌘C'), normalize('CmdOrCtrl+Alt+Shift+C'))
  assert.equal(normalize('⌥⌘O'), normalize('Alt+CmdOrCtrl+O'))
  assert.notEqual(normalize('⇧⌘C'), normalize('CmdOrCtrl+Alt+Shift+C'))
  assert.equal(normalize('⌘↩'), normalize('CmdOrCtrl+Enter'))
  assert.equal(normalize('⌘Esc'), normalize('CmdOrCtrl+Escape'))
  assert.equal(normalize('⌘←'), normalize('CmdOrCtrl+Left'))
})

test('passes Item entries, item() calls, computed keys and accelerators', () => {
  const dir = fixture(
    [line('copy-path', "'⌥⇧⌘C'"), line('palette', "'⌘K'"), line('revert', "hasHost ? '⌘R' : ''"), line('replace', "isMac ? '⌃H' : '⌘H'")],
    `Item("copy-path", "Copy Path", Some("CmdOrCtrl+Alt+Shift+C")),
     .item(&item(
         app,
         keys,
         "palette",
         "Palette",
         Some("CmdOrCtrl+K"),
     )?)
     Item("revert", "Reload", Some("CmdOrCtrl+R")),
     Item("replace", "Replace", Some(replace_accel)),`,
  )
  assert.deepEqual(check(dir), [])
})

test('passes a shortcut with no default keys when its menu item has no accelerator', () => {
  const dir = fixture([line('blank', "''")], 'Item("blank", "Blank", None),')
  assert.deepEqual(check(dir), [])
})

test('skips fixed keys, editor scopes and Windows-only ones', () => {
  const dir = fixture(
    [
      line('system-owned', "'⌘X'", ', fixed: true'),
      line('fullscreen', "'F11'", ", platform: 'windows'"),
      "  { id: 'docx.bold', label: 'Bold', group: 'G', scope: 'docx', keys: '⌘B' },",
    ],
    '',
  )
  assert.deepEqual(check(dir), [])
})

test('exempts the predefined and specially handled shortcuts without custom menu items', () => {
  const dir = fixture(
    [
      line('tab-number', "'⌘1–9'"),
      line('fullscreen-mac', "'⌃⌘F'"),
      line('undo', "'⌘Z'"),
      line('redo', "'⇧⌘Z'"),
      line('cut', "'⌘X'"),
      line('copy', "'⌘C'"),
      line('paste', "'⌘V'"),
      line('select-all', "'⌘A'"),
    ],
    '',
  )
  assert.deepEqual(check(dir), [])
})

test('flags a shortcut with no menu item', () => {
  const [problem] = check(fixture([line('copy-path', "'⌥⇧⌘C'")], 'Item("other", "Other", None),'))
  assert.match(problem, /src\/state\/shortcuts\.ts:1: "copy-path" has keys but no menu item.*does nothing on a Mac/)
})

test('flags a shortcut with no default keys and no menu item', () => {
  const [problem] = check(fixture([line('share', "''")], 'Item("other", "Other", None),'))
  assert.match(problem, /src\/state\/shortcuts\.ts:1: "share" can be given keys in Settings but has no menu item.*do nothing on a Mac/)
})

test('flags a default accelerator where the shortcut has no default keys', () => {
  const [problem] = check(fixture([line('share', "''")], 'Item("share", "Share", Some("CmdOrCtrl+Alt+S")),'))
  assert.match(problem, /"share" has no default keys here but CmdOrCtrl\+Alt\+S.*Make the accelerator None/)
})

test('flags a menu item with no accelerator', () => {
  const [problem] = check(fixture([line('copy-path', "'⌥⇧⌘C'")], 'Item("copy-path", "Copy Path", None),'))
  assert.match(problem, /no accelerator \(None\)/)
})

test('flags different keys', () => {
  const [problem] = check(fixture([line('copy-path', "'⌥⇧⌘C'")], 'Item("copy-path", "Copy Path", Some("CmdOrCtrl+Shift+C")),'))
  assert.match(problem, /is ⌥⇧⌘C here but CmdOrCtrl\+Shift\+C/)
})

test('accepts any of several items for one id (Exit on Windows, Quit on a Mac)', () => {
  const dir = fixture(
    [line('quit', "'⌘Q'", ", platform: 'mac'")],
    `Item("quit", "Exit", Some("Alt+F4")),
     .item(&item(app, keys, "quit", "Quit Writan", Some("CmdOrCtrl+Q"))?)`,
  )
  assert.deepEqual(check(dir), [])
})

test('flags an item that only the Windows branch of the menu builds', () => {
  const dir = fixture(
    [line('join-shared', "''")],
    `let menus = if cfg!(target_os = "macos") {
         let help_menu = append_entries(SubmenuBuilder::new(app, "Help"), app, keys, &[])?.build()?;
         vec![help_menu]
     } else {
         let help_menu = append_entries(
             SubmenuBuilder::new(app, "Help"),
             app,
             keys,
             &[Item("join-shared", "Join a Shared Document…", None)],
         )?
         .build()?;
         vec![help_menu]
     };`,
  )
  const [problem] = check(dir)
  assert.match(problem, /"join-shared" can be given keys in Settings but has no menu item/)
})

test('flags an item that only a cfg leaving out macOS builds', () => {
  const dir = fixture(
    [line('settings', "'⌘,'")],
    `#[cfg(not(target_os = "macos"))]
     let file_menu = append_entries(file_menu, app, keys, &[Item("settings", "Settings…", Some("CmdOrCtrl+,"))])?;`,
  )
  const [problem] = check(dir)
  assert.match(problem, /"settings" has keys but no menu item/)
})

test('passes an item that the macOS branch of the menu builds', () => {
  const dir = fixture(
    [line('join-shared', "''")],
    `let menus = if cfg!(target_os = "macos") {
         let help_menu = append_entries(SubmenuBuilder::new(app, "Help"), app, keys, &[Item("join-shared", "Join a Shared Document…", None)])?.build()?;
         vec![help_menu]
     } else {
         vec![]
     };`,
  )
  assert.deepEqual(check(dir), [])
})
