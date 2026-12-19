import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'

const REPO_ROOT = resolve(fileURLToPath(new URL('../..', import.meta.url)))
const SCRIPT = join(REPO_ROOT, 'scripts/hide-unfinished-nightly.sh')

const hasTool = (cmd) => spawnSync(cmd, ['--version'], { stdio: 'ignore' }).status === 0
const canRun = process.platform !== 'win32' && hasTool('bash') && hasTool('jq')

const TAG = 'v1.2.0-nightly-2026-12-16-0138'
const latest = (extra = {}) => ({ id: 9, name: 'latest.json', state: 'uploaded', size: 6015, ...extra })
const dmg = { id: 1, name: 'Writan_1.2.0-nightly-2026-12-16-0138_x64.dmg', state: 'uploaded', size: 21803940 }

/** Runs the script against a fake gh that serves `release` and logs every call. */
function run(release, { tagExists = true } = {}) {
  const dir = mkdtempSync(join(tmpdir(), 'writan-hide-nightly-'))
  try {
    const bin = join(dir, 'bin')
    mkdirSync(bin)
    const log = join(dir, 'calls')
    writeFileSync(log, '')
    writeFileSync(join(dir, 'release.json'), JSON.stringify({ tag_name: TAG, ...release }))
    writeFileSync(
      join(bin, 'gh'),
      `#!/usr/bin/env bash
echo "$*" >> "${log}"
case "$*" in
  "api repos/o/r/releases/42") cat "${join(dir, 'release.json')}" ;;
  "api repos/o/r/git/ref/tags/${TAG} --silent") ${tagExists ? 'exit 0' : 'echo "HTTP 404" >&2; exit 1'} ;;
  "api -X PATCH repos/o/r/releases/42 -F draft=true --silent") ;;
  "api -X DELETE repos/o/r/git/refs/tags/${TAG} --silent") ;;
  "api -X DELETE repos/o/r/releases/assets/9 --silent") ;;
  *) echo "unexpected gh $*" >&2; exit 1 ;;
esac
`,
    )
    chmodSync(join(bin, 'gh'), 0o755)
    const res = spawnSync('bash', [SCRIPT, '42'], {
      env: { ...process.env, PATH: `${bin}:${process.env.PATH ?? ''}`, GITHUB_REPOSITORY: 'o/r', GH_TOKEN: 'test' },
      encoding: 'utf8',
    })
    const calls = readFileSync(log, 'utf8').trim().split('\n').slice(1)
    return { status: res.status, out: res.stdout.trim(), stderr: res.stderr, calls }
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

test('a public nightly with its latest.json is finished and left alone', { skip: !canRun }, () => {
  const res = run({ draft: false, assets: [dmg, latest()] })
  assert.equal(res.status, 0, res.stderr)
  assert.equal(res.out, 'finished')
  assert.deepEqual(res.calls, [])
})

test('a public nightly without latest.json goes back to a draft without its tag', { skip: !canRun }, () => {
  const res = run({ draft: false, assets: [dmg] })
  assert.equal(res.status, 0, res.stderr)
  assert.equal(res.out, 'draft')
  assert.deepEqual(res.calls, [
    'api -X PATCH repos/o/r/releases/42 -F draft=true --silent',
    `api repos/o/r/git/ref/tags/${TAG} --silent`,
    `api -X DELETE repos/o/r/git/refs/tags/${TAG} --silent`,
  ])
})

test('a latest.json whose upload failed or is empty is not finished', { skip: !canRun }, () => {
  for (const marker of [latest({ state: 'starter' }), latest({ size: 0 })]) {
    const res = run({ draft: false, assets: [dmg, marker] }, { tagExists: false })
    assert.equal(res.status, 0, res.stderr)
    assert.equal(res.out, 'draft')
    assert.deepEqual(res.calls, [
      'api -X PATCH repos/o/r/releases/42 -F draft=true --silent',
      `api repos/o/r/git/ref/tags/${TAG} --silent`,
      'api -X DELETE repos/o/r/releases/assets/9 --silent',
    ])
  }
})

test("a draft keeps its state, and a latest.json from a failed publish goes", { skip: !canRun }, () => {
  const res = run({ draft: true, assets: [dmg, latest()] })
  assert.equal(res.status, 0, res.stderr)
  assert.equal(res.out, 'draft')
  assert.deepEqual(res.calls, ['api -X DELETE repos/o/r/releases/assets/9 --silent'])
})
