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

// Typing in a text box, which main can't do yet: its output has no figure and says so.
const boxes = { ...metric('boxKeyMs'), mainCannot: (main) => main.inBox === null }
const both = (main, here, pairs = 3) => ({ metrics: [boxes], pairs: Array.from({ length: pairs }, () => [main, here]), runs: pairs, replaced: 0, problems: [], baseProblems: [] })
const cannot = { boxKeyMs: null, inBox: null }

test('what main can’t do yet is new, not missing, and shows this build’s figure', () => {
  const [m] = compare(both(cannot, { boxKeyMs: 3.2, inBox: true }))
  assert.equal(m.missing, false)
  assert.equal(m.worse, false)
  assert.equal(m.isNew, true)
  assert.equal(m.head, 3.2)
  assert.equal(m.base, null)
})

test('mainCannot skips comparing unlike memory metrics even when main still reports a number', () => {
  const mem = { key: 'peakMb', unit: 'MB', ratio: 1.12, floor: 30, subtleRatio: 1.06, subtleFloor: 20, mainCannot: (main) => main.kindsMs === null }
  const r = {
    metrics: [mem],
    pairs: Array.from({ length: 3 }, () => [{ kindsMs: null, peakMb: 90 }, { kindsMs: 12, peakMb: 180 }]),
    runs: 3,
    replaced: 0,
    problems: [],
    baseProblems: [],
  }
  const [m] = compare(r)
  assert.equal(m.missing, false)
  assert.equal(m.worse, false)
  assert.equal(m.isNew, true)
  assert.equal(m.base, null)
  assert.equal(m.head, 180)
  assert.equal(m.pairs, 0)
})

