// A job of ci.yml without a time limit can hold a runner for six hours when it hangs.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

test('every job in ci.yml has a time limit', () => {
  const ci = readFileSync(new URL('../../.github/workflows/ci.yml', import.meta.url), 'utf8')
  const jobs = ci.slice(ci.indexOf('\njobs:\n')).split(/^ {2}(?=[a-z-]+:$)/m).slice(1)
  assert.ok(jobs.length > 20)
  const without = jobs.filter((job) => !/^ {4}timeout-minutes: \d+$/m.test(job)).map((job) => job.slice(0, job.indexOf(':')))
  assert.deepEqual(without, [])
})
