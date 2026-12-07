import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'

test('agent add_picture disposal regression', () => {
  const file = fileURLToPath(new URL('./agent-picture-disposal.case.mjs', import.meta.url))
  const env = { ...process.env }
  delete env.NODE_TEST_CONTEXT
  delete env.NODE_TEST_WORKER_ID
  const result = spawnSync(process.execPath, ['--experimental-transform-types', '--test', file], { stdio: 'inherit', env })
  assert.equal(result.status, 0)
})
