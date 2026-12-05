import { test } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { checkRepo, checkSource } from '../../scripts/check-shortcuts.mjs'

const root = fileURLToPath(new URL('../..', import.meta.url))

test('the repo shows every Mac shortcut through shortcut()', () => {
  assert.deepEqual(checkRepo(root), [])
})

const ok = {
  'shortcut() call': `const t = shortcut('Save with ⌘S.')`,
  'platform.shortcut() in a template': 'const t = `${platform.shortcut(`Undo (⌘Z)`)} now`',
  'IconButton label': `const b = <IconButton label="Bold (⌘B)" />`,
  'CommandButton label': `const b = <CommandButton slot="x" label={'Italic (⌘I)'} />`,
  'Kbd keys': `const b = <Kbd keys="⇧⌘K" />`,
  'ZoomControls resetLabel': `const b = <ZoomControls resetLabel="Actual size (⌘0)" />`,
  'resetLabel default': `function Z({ resetLabel = 'Fit (⌘0)' }) {}`,
  'Segmented option title': `const b = <Segmented options={[{ value: 'a', title: withKeys('Read', 'view-read') }]} />`,
  'menu item shortcut': `const items = [{ label: 'Copy', shortcut: '⌘C' }]`,
  'registry keys behind isMac': `const s = { id: 'x', keys: isMac ? '⇧⌘]' : '⌘⇥' }`,
  'isMac ternary in JSX': `const b = <p>{platform.isMac ? '⌘' : 'Ctrl'}-click</p>`,
  'key matching': `const a = keys.includes('⌃') && defKeys === '⌘1–9' && /^⌘[1-9]$/.test(keys)`,
  'keysFromEvent': 'function keysFromEvent(e) { return `${e.shiftKey ? "⇧" : ""}${key}` }',
  'withKeys in IconButton': `const b = <IconButton label={on ? 'Hide' : withKeys('Replace', 'replace')} />`,
  'withKeys in shortcut()': `const b = <button title={shortcut(withKeys('Link', 'docx.link'))} />`,
  'plugin keyLabel()': `const b = keyLabel('Redo', isMac ? '\\u21e7\\u2318Z' : '\\u2318Y')`,
  'comments': `// ⌘K opens it\n/** ⇧⌘N */ const x = 1`,
}
for (const [name, code] of Object.entries(ok)) {
  test(`allows ${name}`, () => assert.deepEqual(checkSource(code, 'x.tsx'), []))
}

const bad = {
  'JSX text': [`const b = <p>Press ⌘S</p>`, '"Press ⌘S"'],
  'a title attribute': [`const b = <button title="Bold (⌘B)" />`, '"Bold (⌘B)"'],
  'a template in a title': ['const b = <button title={`Save (⌘S) ${n}`} />', '"Save (⌘S) …"'],
  'a string in JSX braces': [`const b = <span>{'⌘K'}</span>`, '"⌘K"'],
  'an escaped glyph': [`el.title = 'Undo (\\u2318Z)'`, '"Undo (⌘Z)"'],
  'a label held in a variable': [`const label = 'Bold (⌘B)'`, '"Bold (⌘B)"'],
  'the non-Mac branch': [`const b = <p>{isMac ? 'x' : '⌘'}</p>`, '"⌘"'],
  'a non-sink prop': [`const b = <Button label="Bold (⌘B)" />`, '"Bold (⌘B)"'],
  'a Segmented label': [`const b = <Segmented options={[{ label: 'Read (⌘1)' }]} />`, '"Read (⌘1)"'],
  'withKeys() in a title': [`const b = <button title={withKeys('Link', 'docx.link')} />`, 'withKeys()'],
}
for (const [name, [code, quoted]] of Object.entries(bad)) {
  test(`flags ${name}`, () => {
    const problems = checkSource(code, 'src/x.tsx')
    assert.equal(problems.length, 1, problems.join('\n'))
    assert.match(problems[0], /^src\/x\.tsx:\d+: /)
    assert.ok(problems[0].includes(quoted), problems[0])
    assert.match(problems[0], /shows (a )?Mac keys? on Windows\. Pass it through shortcut\(\)/)
  })
}

test('reports the line of the offending text', () => {
  assert.deepEqual(checkSource(`const a = 1\n\nconst b = <p>⌥⌘\\ hides it</p>`, 'src/y.tsx'), [
    'src/y.tsx:3: "⌥⌘\\\\ hides it" shows a Mac key on Windows. Pass it through shortcut() or <Kbd>.',
  ])
})

test('flags a file it cannot parse', () => {
  assert.deepEqual(checkSource(`const a = <p>\n</div>`, 'src/z.tsx').length, 1)
  assert.match(checkSource(`const a = <p>\n</div>`, 'src/z.tsx')[0], /^src\/z\.tsx:\d+: doesn't parse/)
})
