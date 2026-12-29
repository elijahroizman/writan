import { test } from 'node:test'
import assert from 'node:assert/strict'
import { check } from '../../scripts/check-menu-shortcuts.mjs'

test('every app shortcut has a native menu item or is left to the page', () => {
  assert.deepEqual(check(process.cwd()), [])
})

