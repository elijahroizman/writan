#!/usr/bin/env node
// Tests scripts/nightly.mjs in scratch git repositories: which stable release a nightly's version
// follows, and where its list of changes starts. CI runs it (.github/workflows/ci.yml).
//
//   node scripts/check-nightly.mjs

import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const script = fileURLToPath(new URL('./nightly.mjs', import.meta.url))

// The scratch repositories ignore the user's and the system's git config (signing, hooks).
const env = {
  ...process.env,
  GIT_CONFIG_GLOBAL: '/dev/null',
  GIT_CONFIG_NOSYSTEM: '1',
  GIT_AUTHOR_NAME: 'Test',
  GIT_AUTHOR_EMAIL: 'test@example.com',
  GIT_COMMITTER_NAME: 'Test',
  GIT_COMMITTER_EMAIL: 'test@example.com',
}
delete env.STABLE_RELEASES
delete env.GITHUB_ACTIONS
delete env.NOTES
delete env.TAG

let failures = 0
function test(name, fn) {
  const dir = mkdtempSync(join(tmpdir(), 'writan-nightly-'))
  const git = (...args) => execFileSync('git', args, { cwd: dir, env, encoding: 'utf8' }).trim()
  const commit = (subject) => git('commit', '--allow-empty', '-q', '-m', subject)
  const run = (args, extra = {}) => {
    const r = spawnSync(process.execPath, [script, ...args], { cwd: dir, env: { ...env, ...extra }, encoding: 'utf8' })
    return { status: r.status, stdout: r.stdout, stderr: r.stderr }
  }
  try {
    git('init', '-q', '-b', 'main')
    fn({ dir, git, commit, run })
    console.log(`ok - ${name}`)
  } catch (err) {
    failures++
    console.log(`not ok - ${name}\n${err.stack ?? err}`)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

test('the version follows the latest published stable release, not an unpublished tag', ({ git, commit, run }) => {
  commit('feat: first')
  git('tag', 'v1.0.0')
  commit('feat: second')
  // v1.1.0 is tagged, but its release build failed: it's still a draft.
  git('tag', 'v1.1.0')
  const r = run(['version'], { STABLE_RELEASES: 'v0.19.0\nv1.0.0\nnightly\napt' })
  assert.equal(r.status, 0, r.stderr)
  assert.match(r.stdout, /^1\.1\.0-nightly\.\d{12}\n$/)
  // A dry run reads the tags, which include the unpublished one.
  const dry = run(['version'])
  assert.equal(dry.status, 0, dry.stderr)
  assert.match(dry.stdout, /^1\.2\.0-nightly\.\d{12}\n$/)
  assert.match(dry.stderr, /Dry run/)
})

test('no published stable release is an error', ({ git, commit, run }) => {
  commit('feat: first')
  git('tag', 'v1.0.0')
  for (const published of ['', 'nightly\nv1.1.0-nightly-2026-11-27-0930']) {
    const r = run(['names'], { STABLE_RELEASES: published })
    assert.equal(r.status, 1)
    assert.equal(r.stdout, '')
    assert.match(r.stderr, /No published stable release/)
  }
  // In GitHub Actions the published releases have to be given.
  const ci = run(['version'], { GITHUB_ACTIONS: 'true' })
  assert.equal(ci.status, 1)
  assert.match(ci.stderr, /Set STABLE_RELEASES/)
})

test("a hotfix tagged after a nightly stays in the next nightly's notes", ({ git, commit, run }) => {
  commit('feat: first')
  git('tag', 'v1.0.0')
  commit('feat(editor): before the nightly')
  git('tag', 'v1.1.0-nightly-2026-11-26-0930')
  commit('feat: in the last nightly')
  git('tag', 'v1.1.0-nightly-2026-11-27-0930')
  commit('fix(updates): the hotfix')
  git('tag', 'v1.0.1')
  commit('feat: after the hotfix')
  const r = run(['notes'], { STABLE_RELEASES: 'v1.0.0 v1.0.1', GITHUB_REPOSITORY: 'owner/repo' })
  assert.equal(r.status, 0, r.stderr)
  assert.match(r.stdout, /^\*\*1 bug fix or performance improvement\.\*\*\n/)
  assert.match(r.stdout, /\[2 changes\]\(https:\/\/github\.com\/owner\/repo\/compare\/v1\.1\.0-nightly-2026-11-27-0930\.\.\.[0-9a-f]{40}\) since the last nightly\n$/)
})

test("the first nightly of a minor version starts at the last minor's last nightly, not the stable release", ({ git, commit, run }) => {
  commit('feat: first')
  git('tag', 'v1.0.0')
  commit('feat: in a 1.1.0 nightly')
  git('tag', 'v1.1.0-nightly-2026-11-27-0930')
  // The nightly tagged the old way, before nightlies were the next minor version.
  git('tag', 'v1.0.1-nightly.202611270930')
  commit('feat: in 1.1.0')
  git('tag', 'v1.1.0')
  commit('fix: after 1.1.0')
  const r = run(['notes'], { STABLE_RELEASES: 'v1.0.0\nv1.1.0' })
  assert.equal(r.status, 0, r.stderr)
  assert.match(r.stdout, /\[2 changes\]\(.*\/compare\/v1\.1\.0-nightly-2026-11-27-0930\.\.\..*\) since the last nightly\n$/)
})

test('the first new-style nightly starts at the last old-style one', ({ git, commit, run }) => {
  commit('feat: first')
  git('tag', 'v1.0.0')
  commit('feat: in the old nightly')
  git('tag', 'v1.0.1-nightly.202611291133')
  commit('feat: after it')
  const r = run(['notes'], { STABLE_RELEASES: 'v1.0.0' })
  assert.equal(r.status, 0, r.stderr)
  assert.match(r.stdout, /^\[1 change\]\(.*\/compare\/v1\.0\.1-nightly\.202611291133\.\.\..*\) since the last nightly\n$/)
})

test('a nightly on another branch is not a baseline', ({ git, commit, run }) => {
  commit('feat: first')
  git('tag', 'v1.0.0')
  git('checkout', '-q', '-b', 'side')
  commit('feat: only on the side branch')
  git('tag', 'v1.1.0-nightly-2026-11-27-0930')
  git('checkout', '-q', 'main')
  commit('feat: on main')
  const r = run(['notes'], { STABLE_RELEASES: 'v1.0.0' })
  assert.equal(r.status, 0, r.stderr)
  assert.match(r.stdout, /^\[1 change\]\(.*\/compare\/v1\.0\.0\.\.\..*\) since v1\.0\.0\n$/)
})

test('without a tag for the stable release every commit counts', ({ commit, run }) => {
  commit('feat: first')
  commit('fix: second')
  const r = run(['notes'], { STABLE_RELEASES: 'v1.0.0' })
  assert.equal(r.status, 0, r.stderr)
  assert.equal(r.stdout, '**1 bug fix or performance improvement.**\n\n2 changes\n')
})

const HIGHLIGHT = '- **Slide animations.** Add, reorder and play them.'

test('the notes are the highlights, a count of the fixes and a link to every change', ({ git, commit, run }) => {
  commit('feat: first')
  git('tag', 'v1.0.0')
  for (const subject of ['feat(slides): animations', 'fix(slides): one', 'perf!: two', 'fix(app)!: three', 'fixture: not a fix', 'test: four']) commit(subject)
  const r = run(['notes'], { STABLE_RELEASES: 'v1.0.0', GITHUB_REPOSITORY: 'owner/repo', TAG: 'v1.1.0-nightly-2026-11-28-0930', NOTES: `${HIGHLIGHT}\n` })
  assert.equal(r.status, 0, r.stderr)
  assert.equal(
    r.stdout,
    `${HIGHLIGHT}\n\n**Plus 3 more bug fixes and performance improvements.**\n\n[6 changes](https://github.com/owner/repo/compare/v1.0.0...v1.1.0-nightly-2026-11-28-0930) since v1.0.0\n`,
  )
})

test('highlights that are too many, too long or in another form stop the nightly', ({ git, commit, run }) => {
  commit('feat: first')
  git('tag', 'v1.0.0')
  commit('feat: second')
  const long = `- **Long.** ${'word '.repeat(40)}`
  for (const [notes, why] of [[Array(7).fill(HIGHLIGHT).join('\n'), /7 highlights/], [long, /At most 35 words/], [`Try this:\n${HIGHLIGHT}`, /this one doesn't: Try this:/], [`${HIGHLIGHT}\rAnd this.`, /this one doesn't: And this\./]]) {
    const r = run(['notes'], { STABLE_RELEASES: 'v1.0.0', NOTES: notes })
    assert.equal(r.status, 1)
    assert.match(r.stderr, why)
  }
})

test("changes lists what changed in the app, and exits 3 when nothing did", ({ dir, git, commit, run }) => {
  const change = (path, subject) => {
    mkdirSync(dirname(join(dir, path)), { recursive: true })
    writeFileSync(join(dir, path), subject)
    git('add', '-A')
    git('commit', '-q', '-m', subject)
  }
  commit('feat: first')
  git('tag', 'v1.0.0')
  change('docs/user/word.md', 'docs: a page')
  const none = run(['changes'], { STABLE_RELEASES: 'v1.0.0' })
  assert.equal(none.status, 3, none.stderr)
  change('src/App.tsx', 'fix(app): the app')
  const r = run(['changes'], { STABLE_RELEASES: 'v1.0.0' })
  assert.equal(r.status, 0, r.stderr)
  assert.match(r.stdout, /^1 change to the app since v1\.0\.0\n\n[0-9a-f]+ fix\(app\): the app\n$/)
})

if (failures) {
  console.log(`${failures} failed`)
  process.exit(1)
}
