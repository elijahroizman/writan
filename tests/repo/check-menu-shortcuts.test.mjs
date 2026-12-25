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

