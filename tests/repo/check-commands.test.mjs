// Every native command the app calls by name is registered in src-tauri/src/lib.rs. A call to one
// that isn't only fails when it's made, and on one platform at that.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { execFileSync } from 'node:child_process'

const read = (file) => readFileSync(new URL(`../../${file}`, import.meta.url), 'utf8')

test('the app only calls native commands that are registered', () => {
  const handler = /generate_handler!\[([\s\S]*?)\n\s*\]\)/.exec(read('src-tauri/src/lib.rs'))[1]
  const registered = new Set([...handler.matchAll(/(\w+)\s*,/g)].map((m) => m[1]))
  const files = execFileSync('git', ['ls-files', 'src/*.ts', 'src/*.tsx'], { cwd: new URL('../..', import.meta.url), encoding: 'utf8' }).trim().split('\n')
  const calls = files.flatMap((file) => [...read(file).matchAll(/\binvoke(?:<[^\n]*?>)?\(\s*'(\w+)'/g)].map((m) => ({ file, command: m[1] })))
  assert.ok(calls.length > 100, `found only ${calls.length} calls`)
  assert.deepEqual(calls.filter((c) => !registered.has(c.command)), [])
})
