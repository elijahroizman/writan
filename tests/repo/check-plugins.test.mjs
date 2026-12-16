// Each plugin in plugins/<id>/ is described in several places that must agree: its plugin.json, its catalog entry
// in src/plugins/catalog.ts, the npm script that builds it, the accent color in src/styles/app.css and the file
// associations in desktop/services/desktop.json. These tests check they do, and the plugin rules that a grep can check.

import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../..', import.meta.url))
const read = (p) => readFileSync(join(root, p), 'utf8')

const catalog = read('src/plugins/catalog.ts')
const scripts = JSON.parse(read('package.json')).scripts
const css = read('src/styles/app.css')
const associations = new Set(JSON.parse(read('desktop/services/desktop.json')).bundle.fileAssociations.flatMap((a) => a.ext))

const ids = readdirSync(join(root, 'plugins')).filter((d) => d !== 'template' && d !== 'shared' && statSync(join(root, 'plugins', d)).isDirectory())

/** A plugin's entry in PLUGINS: from its `id:` to the next plugin's. */
function entryOf(id) {
  const start = catalog.indexOf(`\n  {\n    id: '${id}',`)
  assert.ok(start >= 0, `src/plugins/catalog.ts has no entry with id '${id}'`)
  const next = catalog.indexOf('\n  {\n    id: ', start + 1)
  return catalog.slice(start, next < 0 ? undefined : next)
}

for (const id of ids) {
  test(`plugin ${id} agrees with the catalog, the build scripts, app.css and desktop.json`, () => {
    const json = JSON.parse(read(`plugins/${id}/plugin.json`))
    assert.equal(json.id, id, `plugins/${id}/plugin.json has id ${json.id}`)
    const imported = new RegExp(`import (\\w+) from '\\.\\./\\.\\./plugins/${id}/plugin\\.json'`).exec(catalog)
    assert.ok(imported, `src/plugins/catalog.ts doesn't import plugins/${id}/plugin.json`)
    const name = imported[1]
    const entry = entryOf(id)

    assert.ok(!json.bundled, `${id} should not be bundled; built-in editors live in src/editors/`)
    const config = `--config plugins/${id}/vite.config.ts`
    assert.match(entry, new RegExp(`source: \\{ type: 'download', version: ${name}\\.version, size: ${name}\\.size \\}`), `${id} is downloaded, so its catalog source must take version and size from plugin.json`)
    assert.ok(scripts.plugins.includes(config), `${id} is downloaded, so the plugins script must build it`)
    assert.ok(json.size > 0, `plugins/${id}/plugin.json needs the zip's size`)

    for (const [, kind] of entry.matchAll(/color: 'var\(--kind-([\w-]+)\)'/g)) {
      assert.match(css, new RegExp(`--kind-${kind}:`), `src/styles/app.css has no --kind-${kind}`)
    }
    const extensions = []
    for (const [, list] of entry.matchAll(/extensions: (\[[^\]]*\]|\w+\.extensions)/g)) {
      extensions.push(...(list.startsWith('[') ? [...list.matchAll(/'([^']+)'/g)].map((m) => m[1]) : json.extensions))
    }
    assert.ok(extensions.length, `${id}'s catalog entry has no extensions`)
    for (const ext of extensions) assert.ok(associations.has(ext), `desktop/services/desktop.json has no file association for .${ext}`)
  })
}

test('every built-in kind has a loader in editorLoader.ts and a color in app.css', () => {
  const loader = read('src/components/editorLoader.ts')
  for (const [, id] of catalog.matchAll(/\n  \{\n    id: '([\w-]+)',/g)) {
    const entry = entryOf(id)
    if (!/source: \{ type: 'builtin' \}/.test(entry)) continue
    for (const [, kind] of entry.matchAll(/color: 'var\(--kind-([\w-]+)\)'/g)) {
      assert.match(css, new RegExp(`--kind-${kind}:`), `src/styles/app.css has no --kind-${kind}`)
    }
    for (const [, kindId] of entry.matchAll(/\n      \{\n        id: '([\w-]+)',/g)) {
      assert.match(loader, new RegExp(`\\b${kindId}:\\s*\\(\\) => import\\(`), `src/components/editorLoader.ts has no loader for built-in kind '${kindId}'`)
    }
    if (id === 'images') {
      const extensions = [...entry.matchAll(/extensions: (\[[^\]]*\])/g)].flatMap(([, list]) => [...list.matchAll(/'([^']+)'/g)].map((m) => m[1]))
      assert.ok(extensions.length, `built-in ${id}'s catalog entry has no extensions`)
      for (const ext of extensions) assert.ok(associations.has(ext), `desktop/services/desktop.json has no file association for .${ext}`)
    }
  }
})

test('src/plugins/api.ts has no imports, so plugins can compile against it', () => {
  assert.doesNotMatch(read('src/plugins/api.ts'), /^\s*import\s/m)
})

function* sources(dir) {
  for (const e of readdirSync(join(root, dir), { withFileTypes: true })) {
    if (e.name === 'node_modules' || e.name === 'dist') continue
    const p = `${dir}/${e.name}`
    if (e.isDirectory()) yield* sources(p)
    else if (/\.tsx?$/.test(e.name)) yield p
  }
}

test('plugins use no innerHTML and no new URL(\'./\', import.meta.url)', () => {
  const bad = []
  for (const p of sources('plugins')) {
    // Comments may name what's forbidden.
    const code = read(p).replace(/\/\*[\s\S]*?\*\/|\/\/.*$/gm, '')
    if (/\.innerHTML\s*=|\.outerHTML\s*=|insertAdjacentHTML/.test(code)) bad.push(`${p}: put file contents in with textContent, never innerHTML`)
    if (/new URL\(\s*['"]\.\/['"]\s*,\s*import\.meta\.url\s*\)/.test(code)) bad.push(`${p}: Vite inlines new URL('./', import.meta.url) as a data: asset; use import.meta.url.replace(/[^/]*$/, '')`)
  }
  assert.deepEqual(bad, [])
})
