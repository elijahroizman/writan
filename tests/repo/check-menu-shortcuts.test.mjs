import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { check, normalize } from '../../scripts/check-menu-shortcuts.mjs'

function fixture(shortcuts, menu) {
  const dir = mkdtempSync(join(tmpdir(), 'menu-check-'))
  mkdirSync(join(dir, 'src/state'), { recursive: true })
  mkdirSync(join(dir, 'src-tauri/src'), { recursive: true })
  writeFileSync(join(dir, 'src/state/shortcuts.ts'), shortcuts.join('\n'))
  writeFileSync(join(dir, 'src-tauri/src/menu.rs'), menu)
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
    [line('copy-path', "'⌥⇧⌘C'"), line('palette', "'⌘K'"), line('revert', "isTauri ? '⌘R' : ''"), line('replace', "isMac ? '⌃H' : '⌘H'")],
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

test('skips shortcuts with no keys, fixed keys, editor scopes and Windows-only ones', () => {
  const dir = fixture(
    [
      line('blank', "''"),
      line('undo', "'⌘Z'", ', fixed: true'),
      line('fullscreen', "'F11'", ", platform: 'windows'"),
      "  { id: 'docx.bold', label: 'Bold', group: 'G', scope: 'docx', keys: '⌘B' },",
    ],
    '',
  )
  assert.deepEqual(check(dir), [])
})

test('flags a shortcut with no menu item', () => {
  const [problem] = check(fixture([line('copy-path', "'⌥⇧⌘C'")], 'Item("other", "Other", None),'))
  assert.match(problem, /src\/state\/shortcuts\.ts:1: "copy-path" has keys but no menu item.*does nothing on a Mac/)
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
