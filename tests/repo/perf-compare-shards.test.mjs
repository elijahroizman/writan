import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'

const ROOT = resolve(import.meta.dirname, '../..')

function listShards(n, ...flags) {
  const out = execFileSync(process.execPath, ['scripts/perf-compare.mjs', ...flags, `--list-shards=${n}`], {
    cwd: ROOT,
    encoding: 'utf8',
  })
  return out
    .trim()
    .split('\n')
    .map((line) => {
      const m = /^Shard (\d+)\/(\d+) \((\d+) scenarios, (\d+) s\): (.+)$/.exec(line)
      assert.ok(m, `unexpected --list-shards line: ${line}`)
      return { index: Number(m[1]), total: Number(m[2]), count: Number(m[3]), seconds: Number(m[4]), names: m[5] }
    })
}

test('every scenario is in exactly one shard, and the shards take about as long', () => {
  for (const [n, ...flags] of [[10], [14, '--webkit']]) {
    const [all] = listShards(1, ...flags)
    const shards = listShards(n, ...flags)
    assert.equal(shards.length, n)
    assert.deepEqual(shards.flatMap((s) => s.names.split(', ')).sort(), all.names.split(', ').sort())
    const seconds = shards.map((s) => s.seconds)
    assert.ok(Math.max(...seconds) <= Math.min(...seconds) * 1.1, `uneven shards: ${seconds.join(', ')}`)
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
