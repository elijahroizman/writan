import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../..', import.meta.url))

function readIntConst(relPath, name) {
  const text = readFileSync(join(root, relPath), 'utf8')
  const match = text.match(new RegExp(`export\\s+const\\s+${name}\\s*=\\s*(\\d+)\\b`))
  assert.ok(match, `Could not find \`export const ${name} = <int>\` in ${relPath}`)
  return Number.parseInt(match[1], 10)
}

test('REPORT_RETENTION_DAYS in frontend matches RETENTION_DAYS in worker', () => {
  const frontendDays = readIntConst('src/lib/renderReport.ts', 'REPORT_RETENTION_DAYS')
  const workerDays = readIntConst('worker/writan-report/src/index.js', 'RETENTION_DAYS')
  assert.ok(frontendDays > 0, `REPORT_RETENTION_DAYS must be positive, got ${frontendDays}`)
  assert.equal(
    frontendDays,
    workerDays,
    `src/lib/renderReport.ts REPORT_RETENTION_DAYS (${frontendDays}) !== worker/writan-report/src/index.js RETENTION_DAYS (${workerDays})`,
  )
})
