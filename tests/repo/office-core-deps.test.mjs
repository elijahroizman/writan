import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../..', import.meta.url))

function workspaceMembers() {
  const toml = readFileSync(join(root, 'crates/Cargo.toml'), 'utf8')
  const match = toml.match(/members\s*=\s*\[([\s\S]*?)\]/)
  assert.ok(match, 'Could not find workspace members in crates/Cargo.toml')
  return [...match[1].matchAll(/"([^"]+)"/g)].map((m) => m[1])
}

function coreDependencies() {
  const toml = readFileSync(join(root, 'crates/office-core/Cargo.toml'), 'utf8')
  const deps = new Set()
  let inDeps = false
  for (const rawLine of toml.split('\n')) {
    const line = rawLine.replace(/#.*/, '').trim()
    if (!line) continue
    const section = line.match(/^\[(.+)\]$/)
    if (section) {
      inDeps = section[1] === 'dependencies' || section[1] === 'dev-dependencies' || section[1] === 'build-dependencies'
      continue
    }
    if (!inDeps) continue
    const key = line.match(/^([A-Za-z0-9_-]+)\s*(?:\.workspace)?\s*=/)
    if (key) deps.add(key[1])
  }
  return deps
}

test('office-core does not depend on any format layer, engine, or wasm crate', () => {
  const forbidden = workspaceMembers().filter((name) => name !== 'office-core')
  assert.ok(forbidden.length > 0, 'Expected sibling crates in crates/Cargo.toml')

  const deps = coreDependencies()
  const violations = forbidden.filter((name) => deps.has(name))
  assert.deepEqual(
    violations,
    [],
    `crates/office-core/Cargo.toml must not depend on sibling layer/engine/wasm crates: ${violations.join(', ')}`,
  )
})
