// Each document type in src/lib/kinds.ts needs its editor, its color and its file associations elsewhere.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const kinds = read('src/lib/kinds.ts').split(/\n  \{\n/).slice(1).map((entry) => ({
  id: /^ {4}id: '([\w-]+)',$/m.exec(entry)[1],
  color: /color: 'var\((--kind-[\w-]+)\)'/.exec(entry)[1],
  extensions: [.../ extensions: \[([^\]]*)\]/.exec(entry)[1].matchAll(/'([^']+)'/g)].map((m) => m[1]),
}))

test('every kind has an editor and a color', () => {
  assert.ok(kinds.length >= 9)
  const loader = read('src/components/editorLoader.ts')
  const css = read('src/styles/app.css')
  for (const { id, color } of kinds) {
    assert.match(loader, new RegExp(`\\b${id}: \\(\\) => import\\(`), `src/components/editorLoader.ts has no loader for ${id}`)
    assert.match(css, new RegExp(`${color}:`), `src/styles/app.css has no ${color}`)
  }
})

test('every kind is associated with its files', () => {
  const associations = new Set(JSON.parse(read('src-tauri/tauri.conf.json')).bundle.fileAssociations.flatMap((a) => a.ext))
  // Opened from Writan, but not offered in the system's file manager.
  const inside = new Set(['tsv', 'bib', 'sty', 'cls'])
  for (const { id, extensions } of kinds) for (const ext of extensions.filter((e) => !inside.has(e))) assert.ok(associations.has(ext), `src-tauri/tauri.conf.json has no file association for .${ext} (${id})`)
})

test('the LaTeX editor puts file contents in with textContent, never as HTML', () => {
  for (const file of readdirSync(new URL('../../src/editors/latex', import.meta.url)).filter((f) => /\.tsx?$/.test(f))) {
    assert.doesNotMatch(read(`src/editors/latex/${file}`), /\.innerHTML\s*=|\.outerHTML\s*=|insertAdjacentHTML/, file)
  }
})
