import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { checkDocs, MOST_WORDS } from '../../scripts/check-docs.mjs'

const REPO_ROOT = resolve(fileURLToPath(new URL('../..', import.meta.url)))

test('check-docs passes on the real repo', () => {
  assert.deepEqual(checkDocs({ root: REPO_ROOT }), [])
})


const repoWith = (files) => {
  const root = mkdtempSync(join(tmpdir(), 'check-docs-'))
  for (const [path, text] of Object.entries(files)) {
    mkdirSync(join(root, dirname(path)), { recursive: true })
    writeFileSync(join(root, path), text)
  }
  return { root, tracked: Object.keys(files) }
}

test('every page is in its index', () => {
  const repo = repoWith({
    'docs/user/README.md': '- [Word](./word.md)\n- [Excel](excel.md#sheets)\n',
    'docs/user/word.md': '# Word\n',
    'docs/user/excel.md': '# Excel\n\n## Sheets\n',
    'docs/user/lost.md': '# Lost\n',
  })
  assert.deepEqual(checkDocs(repo).map((e) => e.split(':')[0]), ['docs/user/lost.md'])
})

test('a paragraph has to be short enough to read, and a list or a code block is not one paragraph', () => {
  const words = (n) => 'word '.repeat(n)
  const long = MOST_WORDS + 1
  const page = [words(long), '', `- ${words(100)}`, `- ${words(100)}`, '', '```', words(long), '```', '', `- ${words(100)}`, `  ${words(30)}`]
  const repo = repoWith({ 'docs/user/README.md': '[Word](word.md)\n', 'docs/user/word.md': page.join('\n') })
  assert.deepEqual(checkDocs(repo).map((e) => e.split(':').slice(0, 2).join(':')), ['docs/user/word.md:1', 'docs/user/word.md:10'])
})
