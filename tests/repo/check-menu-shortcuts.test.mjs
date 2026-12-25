import { test } from 'node:test'
import assert from 'node:assert/strict'
import { check } from '../../scripts/check-menu-shortcuts.mjs'

test('the repo gives every app shortcut a native menu item', () => {
  assert.deepEqual(check(process.cwd()), [])
})

