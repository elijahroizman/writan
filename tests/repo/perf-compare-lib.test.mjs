import test from 'node:test'
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import {
  PEAK_MEM_METRIC,
  compare,
  createResults,
  formatReport,
  msMetric,
  runPairedScenarios,
} from '../../scripts/perf-compare-lib.mjs'
import { SCENARIOS as IOS_SCENARIOS } from '../../scripts/perf-compare-ios.mjs'

const root = resolve(fileURLToPath(new URL('../..', import.meta.url)))

test('perf-compare-lib alternates run order and repeats suspect scenarios', async () => {
  const scenarios = [
    { name: 'iOS normal Word document', metrics: [msMetric('openMs', 50, 1.25, true), PEAK_MEM_METRIC] },
  ]
  const results = createResults(scenarios)
  const order = []
  let pairIdx = 0
  await runPairedScenarios({
    results,
    firstPairs: 2,
    morePairs: 4,
    allowed: 0,
    log: () => {},
    measureRun: async (_scenario, isHead, { warmUp }) => {
      order.push(`${warmUp ? 'warm' : 'pair'}:${isHead ? 'head' : 'base'}`)
      if (warmUp) return { json: { openMs: 500, peakMb: 120 } }
      if (!isHead) return { json: { openMs: 500, peakMb: 120 } }
      pairIdx++
      // Only pair 1 regresses -> triggers 4 more pairs, ends 1 of 6 (within noise).
      return { json: { openMs: pairIdx === 1 ? 900 : 520, peakMb: 125 } }
    },
  })
  assert.deepEqual(order.slice(0, 6), [
    'warm:base',
    'warm:head',
    'pair:base',
    'pair:head',
    'pair:head',
    'pair:base',
  ])
  assert.equal(results[0].pairs.length, 6)
  const [open, mem] = compare(results[0])
  assert.equal(open.worsePairs, 1)
  assert.equal(open.worse, false)
  assert.equal(mem.worse, false)
  const { ok, report } = formatReport({ heading: 'Performance against main, iOS Simulator on macOS', results })
  assert.equal(ok, true)
  assert.match(report, /Nothing measured is worse than main\./)
})

test('perf-compare-lib fails when at least 2 of 3 pairs regress past ratio and floor', async () => {
  const scenarios = [
    { name: 'iOS normal Word document', metrics: [msMetric('openMs', 50, 1.25, true), PEAK_MEM_METRIC] },
  ]
  const results = createResults(scenarios)
  await runPairedScenarios({
    results,
    firstPairs: 2,
    morePairs: 4,
    allowed: 0,
    log: () => {},
    measureRun: async (_scenario, isHead) => ({
      json: { openMs: isHead ? 1100 : 500, peakMb: isHead ? 120 : 118 },
    }),
  })
  assert.equal(results[0].pairs.length, 6)
  const { ok, regressions, report } = formatReport({
    heading: 'Performance against main, iOS Simulator on macOS',
    results,
  })
  assert.equal(ok, false)
  assert.equal(regressions.length, 1)
  assert.match(regressions[0], /openMs/)
  assert.match(report, /\*\*\+120%, worse\*\*/)
  assert.match(report, /6 of 6/)
})

test('iOS simulator scenarios list every required phone metric', () => {
  assert.equal(IOS_SCENARIOS.length >= 1, true)
  const keys = IOS_SCENARIOS[0].metrics.map((m) => m.key)
  for (const required of ['launchMs', 'openMs', 'typingMs', 'scrollMs', 'saveMs', 'peakMb']) {
    assert.ok(keys.includes(required), `missing iOS metric ${required}`)
  }
})

const hasBash = process.platform !== 'win32' && spawnSync('bash', ['--version'], { stdio: 'ignore' }).status === 0

test('sim-cache-key.sh produces deterministic keys sensitive to toolchain inputs', { skip: !hasBash }, () => {
  const dir = mkdtempSync(join(tmpdir(), 'writan-sim-key-'))
  try {
    const fakeXcode = join(dir, 'xcodebuild')
    writeFileSync(fakeXcode, '#!/bin/sh\necho "Xcode 26.6"\necho "Build version 17F113"\n')
    chmodSync(fakeXcode, 0o755)
    const run = (nodeVer, webRust, coreRust) => {
      const res = spawnSync('bash', ['scripts/ios/sim-cache-key.sh', 'HEAD', 'ARM64', nodeVer, webRust, coreRust], {
        cwd: root,
        encoding: 'utf8',
        env: { ...process.env, PATH: `${dir}:${process.env.PATH}` },
      })
      assert.equal(res.status, 0, res.stderr)
      return Object.fromEntries(
        res.stdout
          .trim()
          .split('\n')
          .map((l) => l.split('=', 2)),
      )
    }
    const a = run('24', '20261201abcd', '20261201efgh')
    const b = run('24', '20261201abcd', '20261201efgh')
    const diffWeb = run('24', '20261202zzzz', '20261201efgh')
    const diffCore = run('24', '20261201abcd', '20261202zzzz')
    assert.equal(a['app-key'], b['app-key'])
    assert.notEqual(a['app-key'], diffWeb['app-key'])
    assert.notEqual(a['app-key'], diffCore['app-key'])
    assert.ok(a['native-hash'] && a['core-hash'] && a.xcode)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})
