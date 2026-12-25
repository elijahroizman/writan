// Waiting for a job somewhere else (scripts/wait.mjs): it returns soon after the job is done, and
// doesn't wait for one that has stopped.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { duration, waitFor } from '../../scripts/wait.mjs'

const node = (code) => `"${process.execPath}" -e "${code}"`
function file(t) {
  const dir = mkdtempSync(join(tmpdir(), 'writan-wait-'))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  return join(dir, 'done.txt').replaceAll('\\', '/')
}

test('it returns what the command prints once it succeeds', async (t) => {
  const done = file(t)
  setTimeout(() => writeFileSync(done, 'built'), 300)
  const { how, output } = await waitFor(node(`process.stdout.write(require('fs').readFileSync('${done}'))`), { every: 50, timeout: 20_000 })
  assert.equal(how, 'done')
  assert.equal(output.toString(), 'built')
})

test('a job that stopped without finishing ends the wait', async () => {
  const { how, output } = await waitFor(node("console.log('half');process.exit(1)"), { running: node('process.exit(1)'), every: 50, timeout: 20_000 })
  assert.equal(how, 'stopped')
  assert.equal(output.toString().trim(), 'half')
})

test('a job that finished and stopped is done', async () => {
  assert.equal((await waitFor(node(''), { running: node('process.exit(1)'), timeout: 20_000 })).how, 'done')
})

test('the time limit also stops a command that hangs', async () => {
  const started = performance.now()
  assert.equal((await waitFor(node('setTimeout(()=>{},60000)'), { timeout: 500 })).how, 'timeout')
  assert.ok(performance.now() - started < 10_000)
})

test('lengths of time', () => {
  assert.deepEqual(['90', '90s', '9m', '1h'].map(duration), [90_000, 90_000, 540_000, 3_600_000])
  assert.throws(() => duration('soon'))
})
