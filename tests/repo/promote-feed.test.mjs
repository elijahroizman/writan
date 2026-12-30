import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'

const SCRIPT = resolve(fileURLToPath(new URL('../../scripts/promote-feed.sh', import.meta.url)))

const hasTool = (cmd) => spawnSync(cmd, ['--version'], { stdio: 'ignore' }).status === 0
const canRun = process.platform !== 'win32' && hasTool('bash') && hasTool('jq')

/** Runs the script for `tag`, whose latest.json has `version`, against a fake gh whose nightly feed has `current`. */
function run(tag, version, current) {
  const dir = mkdtempSync(join(tmpdir(), 'writan-promote-feed-'))
  try {
    const bin = join(dir, 'bin')
    mkdirSync(bin)
    const log = join(dir, 'calls')
    writeFileSync(log, '')
    const assets = (id) => JSON.stringify({ assets: [{ id, name: 'latest.json', state: 'uploaded' }] })
    writeFileSync(
      join(bin, 'gh'),
      `#!/usr/bin/env bash
echo "$*" >> "${log}"
case "$*" in
  "api repos/o/r/releases/tags/${tag}") echo '${assets(1)}' ;;
  "api repos/o/r/releases/tags/nightly") echo '${assets(2)}' ;;
  *releases/assets/1) echo '${JSON.stringify({ version })}' ;;
  *releases/assets/2) echo '${JSON.stringify({ version: current })}' ;;
  "release upload nightly "*) ;;
  *) echo "unexpected gh $*" >&2; exit 1 ;;
esac
`,
    )
    chmodSync(join(bin, 'gh'), 0o755)
    const res = spawnSync('bash', [SCRIPT, tag], {
      env: { ...process.env, PATH: `${bin}:${process.env.PATH ?? ''}`, GITHUB_REPOSITORY: 'o/r', GH_TOKEN: 'test', PROMOTE_FEED_PAUSE: '0' },
      encoding: 'utf8',
    })
    return { status: res.status, stderr: res.stderr, uploaded: readFileSync(log, 'utf8').includes('release upload nightly') }
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

test('a newer nightly goes in the feed, also over the stable release an old workflow put there', { skip: !canRun }, () => {
  for (const current of ['1.3.0-nightly.202612300930', '1.2.0']) {
    const res = run('v1.3.0-nightly-2026-12-31-0930', '1.3.0-nightly.202612310930', current)
    assert.equal(res.status, 0, res.stderr)
    assert.equal(res.uploaded, true)
  }
})

test('an older nightly leaves the feed alone', { skip: !canRun }, () => {
  const res = run('v1.3.0-nightly-2026-12-30-0930', '1.3.0-nightly.202612300930', '1.3.0-nightly.202612310930')
  assert.equal(res.status, 0, res.stderr)
  assert.equal(res.uploaded, false)
})

test('a stable release never goes in the feed', { skip: !canRun }, () => {
  const res = run('v1.2.0', '1.2.0', '1.2.0-nightly.202612291344')
  assert.equal(res.status, 1)
  assert.match(res.stderr, /isn't a nightly/)
  assert.equal(res.uploaded, false)
})
