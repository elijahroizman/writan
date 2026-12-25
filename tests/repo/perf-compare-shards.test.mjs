import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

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

/** Two builds that differ in `changed`, by path. */
function builds(t, changed) {
  return [0, 1].map((build) => {
    const dir = mkdtempSync(join(tmpdir(), 'writan-perf-size-'))
    t.after(() => rmSync(dir, { recursive: true, force: true }))
    mkdirSync(join(dir, 'assets'))
    const files = { 'index.html': '', 'assets/main-AAAAAAAA.js': 'app', 'assets/office_sheets_wasm_bg-AAAAAAAA.wasm': 'excel', 'assets/office_word_wasm_bg-AAAAAAAA.wasm': 'word' }
    for (const [path, content] of Object.entries(files)) {
      const other = build && changed.includes(path)
      writeFileSync(join(dir, other ? path.replace('AAAAAAAA', 'BBBBBBBB') : path), other ? `${content} changed` : content)
    }
    return dir
  })
}
const jobs = (...args) => JSON.parse(execFileSync(process.execPath, ['scripts/perf-compare.mjs', '--jobs', ...args], { cwd: ROOT, encoding: 'utf8' }))

test('CI starts more performance jobs the more a pull request can have changed', (t) => {
  const none = builds(t, [])
  const excel = builds(t, ['assets/office_sheets_wasm_bg-AAAAAAAA.wasm'])
  const app = builds(t, ['assets/main-AAAAAAAA.js'])
  for (const [most, ...flags] of [[10], [14, '--webkit']]) {
    const sizes = [none, excel, app].map((dirs) => jobs(...flags, ...dirs))
    for (const list of sizes) assert.deepEqual(list, list.map((_, i) => i + 1))
    assert.ok(sizes[0].length >= 1 && sizes[0].length < sizes[1].length && sizes[1].length < most, `sizes: ${sizes.map((s) => s.length)}`)
    assert.equal(sizes[2].length, most)
    assert.equal(jobs('--all', ...flags, ...none).length, most)
  }
})

test('ci.yml measures in the jobs the script chose, and waits for all of them', () => {
  const ci = readFileSync(resolve(ROOT, '.github/workflows/ci.yml'), 'utf8')
  for (const [job, browser, flag] of [['perf-compare', 'chromium', ''], ['perf-compare-webkit', 'webkit', '--webkit ']]) {
    const body = ci.split(`\n  ${job}:\n`)[1].split(/\n  [a-z-]+:\n/)[0]
    assert.ok(body.includes(`shard: \${{ fromJSON(needs.perf-builds.outputs.${browser}) }}`), `${job} matrix`)
    assert.ok(body.includes(`perf-compare.mjs ${flag}--shard=\${{ matrix.shard }}/\${{ strategy.job-total }} `), `${job} --shard`)
    // The `ci` job counts the shards that passed by this name.
    assert.match(body, /^ {4}name: Performance against main \(/m)
    assert.ok(ci.includes(`${browser.toUpperCase()}: \${{ needs.perf-builds.outputs.${browser} }}`), `ci counts ${browser}`)
  }
})
