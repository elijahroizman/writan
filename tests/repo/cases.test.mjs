import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import module from 'node:module'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'

// The cases load TypeScript through module.registerHooks (Node 22.15+); older supported Node versions skip them.
for (const [name, file] of [
  ['agent add_picture disposal regression', 'agent-picture-disposal.case.mjs'],
  ['PDF crash recovery WAL unit tests', 'pdf-recovery-wal.case.mjs'],
  ['PDF font scan unit tests', 'pdf-font-scan.case.mjs'],
]) {
  test(name, { skip: !('registerHooks' in module) }, () => {
    const path = fileURLToPath(new URL(`./${file}`, import.meta.url))
    const env = { ...process.env }
    delete env.NODE_TEST_CONTEXT
    delete env.NODE_TEST_WORKER_ID
    const result = spawnSync(process.execPath, ['--experimental-transform-types', '--test', path], { stdio: 'inherit', env })
    assert.equal(result.status, 0)
  })
}
