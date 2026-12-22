import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'

const ROOT = resolve(import.meta.dirname, '../..')

function listShards(n) {
  const out = execFileSync(process.execPath, ['scripts/perf-compare.mjs', `--list-shards=${n}`], {
    cwd: ROOT,
    encoding: 'utf8',
  })
  return out
    .trim()
    .split('\n')
    .map((line) => {
      const m = /^Shard (\d+)\/(\d+) \((\d+) scenarios, weight (\d+)\): (.+)$/.exec(line)
      assert.ok(m, `unexpected --list-shards line: ${line}`)
      return { index: Number(m[1]), total: Number(m[2]), count: Number(m[3]), weight: Number(m[4]), names: m[5] }
    })
}

test('perf-compare shards partition all scenarios with balanced weights', () => {
  const one = listShards(1)
  assert.equal(one.length, 1)
  const totalScenarios = one[0].count
  const totalWeight = one[0].weight
  assert.ok(totalScenarios >= 40, `expected expanded desktop corpus (>= 40 scenarios), got ${totalScenarios}`)

  for (const n of [5, 6]) {
    const shards = listShards(n)
    assert.equal(shards.length, n)
    assert.equal(
      shards.reduce((sum, s) => sum + s.count, 0),
      totalScenarios,
      `all ${totalScenarios} scenarios must be covered across ${n} shards`,
    )
    assert.equal(
      shards.reduce((sum, s) => sum + s.weight, 0),
      totalWeight,
      `total weight must be conserved across ${n} shards`,
    )
    const weights = shards.map((s) => s.weight)
    assert.ok(Math.max(...weights) - Math.min(...weights) <= 3, `shard weights should stay balanced for ${n} shards: ${weights.join(', ')}`)
  }
})

test('ci.yml perf-compare and perf-compare-webkit shard matrices match their --shard flags', () => {
  const ci = readFileSync(resolve(ROOT, '.github/workflows/ci.yml'), 'utf8')
  const linuxMatch = /perf-compare:[\s\S]*?shard:\s*\[([^\]]+)\][\s\S]*?--shard=\$\{\{\s*matrix\.shard\s*\}\}\/(\d+)/.exec(ci)
  assert.ok(linuxMatch, 'missing perf-compare matrix shard configuration in ci.yml')
  const linuxShards = linuxMatch[1].split(',').map((s) => Number(s.trim()))
  assert.deepEqual(linuxShards, Array.from({ length: Number(linuxMatch[2]) }, (_, i) => i + 1))

  const webkitMatch = /perf-compare-webkit:[\s\S]*?shard:\s*\[([^\]]+)\][\s\S]*?--webkit --shard=\$\{\{\s*matrix\.shard\s*\}\}\/(\d+)/.exec(ci)
  assert.ok(webkitMatch, 'missing perf-compare-webkit matrix shard configuration in ci.yml')
  const webkitShards = webkitMatch[1].split(',').map((s) => Number(s.trim()))
  assert.deepEqual(webkitShards, Array.from({ length: Number(webkitMatch[2]) }, (_, i) => i + 1))

  // The `ci` job blocks merging unless this many shards passed.
  assert.equal(Number(/SHARDS: (\d+)/.exec(ci)?.[1]), linuxShards.length + webkitShards.length)
})
