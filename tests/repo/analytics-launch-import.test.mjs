import { test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../..', import.meta.url))

test('src/main.tsx imports ./lib/analytics/launch before any other module', () => {
  assert.ok(
    existsSync(join(root, 'src/lib/analytics/launch.ts')),
    'src/lib/analytics/launch.ts must exist',
  )

  const text = readFileSync(join(root, 'src/main.tsx'), 'utf8')
  // Strip leading comments and whitespace to find the very first statement.
  const stripped = text.replace(/^(?:\s|\/\/[^\n]*\n|\/\*[\s\S]*?\*\/)*/u, '')
  assert.match(
    stripped,
    /^import\s+['"]\.\/lib\/analytics\/launch['"]\s*(?:;|\r?\n)/,
    'src/main.tsx must import ./lib/analytics/launch first so it reads prior-launch state before any module writes to storage',
  )
})
