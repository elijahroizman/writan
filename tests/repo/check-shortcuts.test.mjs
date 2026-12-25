import { test } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { checkRepo, checkSource } from '../../scripts/check-shortcuts.mjs'

const root = fileURLToPath(new URL('../..', import.meta.url))

test('the repo writes no Mac keys into text every platform sees', () => {
  assert.deepEqual(checkRepo(root), [])
})

const ok = {
  'keyLabel() in a template': "const t = `Undo (${keyLabel('Mod+Z')})`",
  'withKeys in a title': `const b = <button title={withKeys('Link', 'docx.link')} />`,
  'Hotkeys strings': `const items = [{ label: 'Copy', shortcut: 'Mod+C' }]`,
  'isMac ternary in JSX': `const b = <p>{platform.isMac ? '⌘' : 'Ctrl'}-click</p>`,
  'isMac && in a ternary': `const t = isMac && fancy ? '⌥ drag' : 'Alt drag'`,
  'key matching': `const a = keys.includes('⌃') && old === '⌘1–9' && /^⌘[1-9]$/.test(keys)`,
  'a regex': `const m = /^(⌃?)(⌥?)(⇧?)(⌘?)(.+)$/.exec(keys)`,
  'comments': `// ⌘K opens it\n/** ⇧⌘N */ const x = 1`,
  'a type': `type Glyph = '⌘' | '⇧'`,
}
const bad = {
  'JSX text': [`const b = <p>Press ⌘S</p>`, '"Press ⌘S"'],
  'a title attribute': [`const b = <button title="Bold (⌘B)" />`, '"Bold (⌘B)"'],
  'an IconButton label': [`const b = <IconButton label="Bold (⌘B)" />`, '"Bold (⌘B)"'],
  'a template in a title': ['const b = <button title={`Save (⌘S) ${n}`} />', '"Save (⌘S) …"'],
  'a string in JSX braces': [`const b = <span>{'⌘K'}</span>`, '"⌘K"'],
  'an escaped glyph': [`el.title = 'Undo (\\u2318Z)'`, '"Undo (⌘Z)"'],
  'a label held in a variable': [`const label = 'Bold (⌘B)'`, '"Bold (⌘B)"'],
  'the non-Mac branch': [`const b = <p>{isMac ? 'x' : '⌘'}</p>`, '"⌘"'],
  'Mac keys in a menu item': [`const items = [{ label: 'Copy', shortcut: '⌘C' }]`, '"⌘C"'],
  'Mac keys for <Kbd>': [`const b = <Kbd keys="⇧⌘K" />`, '"⇧⌘K"'],
}
