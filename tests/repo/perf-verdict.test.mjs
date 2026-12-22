import test from 'node:test'
import assert from 'node:assert/strict'
import { compare, settled } from '../../scripts/perf-verdict.mjs'

// One metric fails at +15% (primary) or, consistently, at +7.5% (subtle).
const metric = (key) => ({ key, unit: 'ms', ratio: 1.15, floor: 10, subtleRatio: 1.075, subtleFloor: 5 })
const HEAD = { fine: 100, subtle: 111, worse: 130, missing: undefined }

const record = (keys) => ({ metrics: keys.map(metric), pairs: [], runs: 0, replaced: 0, problems: [], baseProblems: [] })
/** Adds one planned pair: each metric's outcome, or 'main failed' for a run main's build failed. */
function add(r, step) {
  r.runs++
  if (step === 'main failed') return r.baseProblems.push('failed')
  const side = (pick) => Object.fromEntries(r.metrics.map((m, i) => [m.key, pick(step[i])]))
  r.pairs.push([side(() => 100), side((outcome) => HEAD[outcome])])
}
const failing = (r) => compare(r).map((m) => m.worse || m.missing)

/** Runs the plan's 8 steps in full, and again stopping when settled. Returns the pairs saved. */
function replay(keys, plan) {
  const full = record(keys)
  const early = record(keys)
  for (const step of plan) add(full, step)
  let done = 0
  while (done < 3 || (done < plan.length && !settled(early, plan.length - done))) add(early, plan[done++])
  assert.deepEqual(failing(early), failing(full), JSON.stringify(plan))
  return plan.length - done
}

function* sequences(outcomes, length) {
  if (!length) return yield []
  for (const rest of sequences(outcomes, length - 1)) for (const o of outcomes) yield [...rest, o]
}

test('stopping early never changes a verdict, for every order of 8 pairs', () => {
  let saved = 0
  for (const plan of sequences(['fine', 'subtle', 'worse'], 8)) saved += replay(['a'], plan.map((o) => [o]))
  assert.ok(saved > 0)
})

test('one metric that can still fail keeps the whole scenario running', () => {
  const plan = Array.from({ length: 8 }, (_, i) => ['fine', i < 2 ? 'fine' : 'worse'])
  assert.equal(replay(['a', 'b'], plan), 0)
  assert.equal(failing(plan.reduce((r, step) => (add(r, step), r), record(['a', 'b'])))[1], true)
})

test('a failed run or a missing value so far means every pair is measured', () => {
  for (const plan of sequences(['fine', 'missing', 'worse'], 8)) {
    if (plan.slice(0, 3).includes('missing')) assert.equal(replay(['a'], plan.map((o) => [o])), 0)
  }
  assert.equal(replay(['a'], ['main failed', ...Array(7).fill(['fine'])]), 0)
})
