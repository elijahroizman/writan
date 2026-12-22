// The engine id: which code decides what an edit made while sharing does to a document. Every copy
// applies everyone's edits with its own engine, so two copies may only edit together when theirs
// are the same (docs/internals/collaboration.md, "One engine for everyone").
//
// It's a hash of the engines' source, not a number to raise by hand, which someone would forget.
// Line endings don't count, so a checkout on Windows gives the same id, and neither does the app's
// version, so the app and the web build of one commit agree.
//
//   node scripts/engine-id.mjs    prints this checkout's

import { createHash } from 'node:crypto'
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { join, relative, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

/** The modules the editors of documents people share load (scripts/engine.mjs). */
export const EDITORS = ['office-word-wasm', 'office-slides-wasm', 'office-sheets-wasm']

/** Those crates and every crate of ours they're built from. */
function engineCrates(crates) {
  const found = new Set()
  const add = (name) => {
    if (found.has(name)) return
    found.add(name)
    // Not [dev-dependencies]: only tests use those.
    const toml = /^\[dependencies\]$([^]*?)(?=^\[|(?![^]))/m.exec(readFileSync(join(crates, name, 'Cargo.toml'), 'utf8').replaceAll('\r\n', '\n'))?.[1] ?? ''
    for (const [, dep] of toml.matchAll(/^\s*(office-[a-z-]+)\s*(?:\.|=)/gm)) if (existsSync(join(crates, dep, 'Cargo.toml'))) add(dep)
  }
  EDITORS.forEach(add)
  return [...found]
}

function filesIn(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    // Files tests read aren't in the engine; dot files are the editor's or the system's.
    if (e.name.startsWith('.') || e.name === 'test_data') return []
    return e.isDirectory() ? filesIn(join(dir, e.name)) : [join(dir, e.name)]
  })
}

/** The files the id is made from, by their path in crates/ with forward slashes. */
export function engineFiles(root) {
  const crates = join(root, 'crates')
  const files = [join(crates, 'Cargo.toml'), join(crates, 'Cargo.lock')]
  for (const name of engineCrates(crates)) files.push(join(crates, name, 'Cargo.toml'), ...filesIn(join(crates, name, 'src')))
  return files.map((f) => relative(crates, f).split(sep).join('/')).sort()
}

/** The engine id of the source at `root`: 16 hex digits. `read` gets a file by its path in crates/. */
export function engineId(root, read = (file) => readFileSync(join(root, 'crates', file))) {
  const hash = createHash('sha256')
  for (const file of engineFiles(root)) {
    const text = read(file).toString('latin1').replaceAll('\r\n', '\n')
    hash.update(`${file}\0${text.length}\0`).update(text, 'latin1')
  }
  return hash.digest('hex').slice(0, 16)
}

if (process.argv[1] === fileURLToPath(import.meta.url)) console.log(engineId(join(import.meta.dirname, '..')))
