// Which checks `npm run check:changed` runs (scripts/check-changed.mjs).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { checksFor } from '../../scripts/check-changed.mjs'

const names = (...paths) => checksFor(paths).map((c) => c.name)

test('each kind of change runs its own checks', () => {
  assert.deepEqual(names(), [])
  assert.deepEqual(names('docs/a.md'), ['Repo checks'])
  assert.deepEqual(names('src/App.tsx'), ['Repo checks', 'Types', 'Property tests'])
  assert.deepEqual(names('worker/writan-join/index.js'), ['Repo checks', 'Worker tests'])
  assert.deepEqual(names('src-tauri/src/lib.rs'), ['Repo checks', 'App format', 'App lint'])
})

test('the engine lint covers the changed crates, and all of them when the workspace changed', () => {
  const lint = (...paths) => checksFor(paths).find((c) => c.name === 'Engine lint').cmd.join(' ')
  assert.match(lint('crates/office-word/src/a.rs', 'crates/office-core/src/b.rs'), /clippy -p office-core -p office-word --all-targets/)
  assert.match(lint('crates/office-word/src/a.rs', 'crates/Cargo.lock'), /clippy --workspace --all-targets/)
})
