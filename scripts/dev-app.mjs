#!/usr/bin/env node
// Builds a branch as Writan Dev on GitHub and downloads the installers
// (.github/workflows/dev-app.yml). Nothing is released, and the branch doesn't have to be merged or
// have a pull request. It does have to be pushed.
//
//   node scripts/dev-app.mjs                                this branch, for Macs with Apple silicon
//   node scripts/dev-app.mjs windows-x64 linux-x64          for those instead
//   node scripts/dev-app.mjs all --branch fix/some-branch   another branch, for every platform
//   node scripts/dev-app.mjs --run 123456                   an earlier build's installers
//
// Saves each installer as soon as its platform is built, and prints its path and the link that
// downloads it in a browser signed in to GitHub. Prints why a platform failed. All of it takes about
// 10 minutes, so run it in the background.
//
//   --out <folder>   where the installers go (default: a new temporary folder)
//
// `node scripts/dev-app.mjs matrix "<platforms>"` prints the workflow's build matrix.
import { execFileSync } from 'node:child_process'
import { closeSync, mkdirSync, mkdtempSync, openSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseArgs } from 'node:util'

const WORKFLOW = 'dev-app.yml'

/** What each platform builds on, as in build.yml, and what it builds. */
export const PLATFORMS = {
  'mac-arm64': { os: 'macos-latest', target: 'aarch64-apple-darwin', args: '--target aarch64-apple-darwin --bundles app,dmg' },
  'mac-x64': { os: 'macos-latest', target: 'x86_64-apple-darwin', args: '--target x86_64-apple-darwin --bundles app,dmg' },
  'windows-x64': { os: 'windows-latest', args: '--bundles nsis' },
  'windows-arm64': { os: 'windows-11-arm', args: '--bundles nsis' },
  'linux-x64': { os: 'ubuntu-22.04', args: '--bundles deb,rpm' },
  'linux-arm64': { os: 'ubuntu-22.04-arm', args: '--bundles deb,rpm' },
}
const DEFAULT = 'mac-arm64'

/** The platforms `text` names, separated by commas or spaces: `all`, or any of PLATFORMS. */
export function platforms(text) {
  const names = text.toLowerCase().split(/[\s,]+/).filter(Boolean)
  if (!names.length) return [DEFAULT]
  if (names.includes('all')) return Object.keys(PLATFORMS)
  const unknown = names.filter((n) => !Object.hasOwn(PLATFORMS, n))
  if (unknown.length) throw new Error(`Not a platform: ${unknown.join(', ')}. Use all, or any of ${Object.keys(PLATFORMS).join(', ')}.`)
  return [...new Set(names)]
}

export const matrix = (text) => ({ include: platforms(text).map((platform) => ({ platform, target: '', ...PLATFORMS[platform] })) })

// What a command says beside its output shows only when it fails: gh gives advice on every call. A
// job's log can be tens of megabytes.
const run = (bin, ...args) => execFileSync(bin, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], maxBuffer: 2 ** 28 }).trim()
const succeeds = (bin, ...args) => {
  try {
    execFileSync(bin, args, { stdio: 'ignore' })
    return true
  } catch {
    return false
  }
}

/** The branch whose workflow builds `branch`: itself if it has the workflow, or else main or this one. */
function workflowBranch(branch, current) {
  const has = (b) => b && succeeds('git', 'cat-file', '-e', `refs/remotes/origin/${b}:scripts/dev-app.mjs`)
  const found = [branch, 'main', current].find(has)
  if (!found) throw new Error('No pushed branch here has the Dev app workflow. Run this from one that does.')
  return found
}

function start(names, branch) {
  const current = run('git', 'branch', '--show-current')
  branch ??= current
  if (!branch) throw new Error('No branch is checked out here. Name one with --branch.')
  run('git', 'fetch', '--quiet', 'origin')
  if (!succeeds('git', 'rev-parse', '--verify', '--quiet', `refs/remotes/origin/${branch}`)) throw new Error(`${branch} isn't on GitHub. Push it first.`)
  if (branch === current && run('git', 'rev-parse', 'HEAD') !== run('git', 'rev-parse', `refs/remotes/origin/${branch}`)) {
    console.error(`${branch} differs from GitHub's. Building what's on GitHub.`)
  }
  const ref = workflowBranch(branch, current)
  const said = run('gh', 'workflow', 'run', WORKFLOW, '--ref', ref, '-f', `platforms=${names.join(',')}`, '-f', `branch=${branch === ref ? '' : branch}`)
  const id = /\/actions\/runs\/(\d+)/.exec(said)?.[1]
  if (!id) throw new Error(`The build started, but gh didn't say which run it is. Update gh, or find it with: gh run list --workflow ${WORKFLOW}`)
  return id
}

/** The errors in a job's log, or its last lines when it names none. */
export function errorsIn(log) {
  const lines = log.split('\n').map((line) => line.replace(/^\uFEFF?\S+Z /, '').replace(/\x1b\[[\d;]*m/g, '').trimEnd()).filter(Boolean)
  const errors = lines.filter((line) => /^(##\[error\]|error(\[\w+\])?:)/.test(line) && !/Process completed with exit code/.test(line))
  const found = [...new Set(errors.map((line) => line.replace('##[error]', '')))]
  if (!found.length) return lines.slice(-15)
  return found.length > 10 ? [...found.slice(0, 10), `and ${found.length - 10} more`] : found
}

/** `gh run view --log` has nothing until the whole run is over. */
const logOf = (job) => run('gh', 'api', '--allow-escape-sequences', `repos/{owner}/{repo}/actions/jobs/${job}/logs`)

function sayWhyFailed({ databaseId, name, conclusion, url }) {
  console.error(`${name} ended with ${conclusion}: ${url}`)
  if (conclusion !== 'failure') return
  try {
    for (const line of errorsIn(logOf(databaseId))) console.error(`  ${line}`)
  } catch {
    // The link has them. An older gh can't print a log with colors in it.
  }
}

/** Saves an installer in `out`. `gh run download` takes only zips, and these aren't in one. */
function download({ id, name }, url, out) {
  const path = join(out, name)
  const file = openSync(path, 'w')
  try {
    execFileSync('gh', ['api', `repos/{owner}/{repo}/actions/artifacts/${id}/zip`], { stdio: ['ignore', file, 'pipe'] })
  } finally {
    closeSync(file)
  }
  console.log(path)
  console.error(`${url}/artifacts/${id}`)
}

/** Waits for a run, saving each installer in `out` and saying why a job failed as soon as it can. */
async function follow(id, out) {
  const done = new Set()
  const once = (key, act) => {
    if (done.has(key)) return
    act()
    done.add(key)
  }
  for (let failures = 0; ; ) {
    try {
      const { status, conclusion, url, jobs } = JSON.parse(run('gh', 'run', 'view', id, '--json', 'status,conclusion,url,jobs'))
      const { artifacts } = JSON.parse(run('gh', 'api', `repos/{owner}/{repo}/actions/runs/${id}/artifacts`))
      const installers = artifacts.filter((a) => /\.(dmg|exe|deb|rpm)$/.test(a.name) && !a.expired)
      for (const installer of installers) once(installer.id, () => download(installer, url, out))
      for (const job of jobs) if (job.status === 'completed' && !['success', 'skipped'].includes(job.conclusion)) once(job.databaseId, () => sayWhyFailed(job))
      if (status === 'completed') {
        if (conclusion === 'success' && !installers.length) throw new Error(`Run ${id} has no installers left. They're kept for 14 days.`)
        return conclusion === 'success'
      }
      failures = 0
    } catch (error) {
      // GitHub doesn't always answer.
      if (++failures === 5) throw error
    }
    await new Promise((done) => setTimeout(done, 10_000))
  }
}

async function main() {
  const { values, positionals } = parseArgs({ allowPositionals: true, options: { branch: { type: 'string' }, out: { type: 'string' }, run: { type: 'string' } } })
  if (positionals[0] === 'matrix') {
    console.log(JSON.stringify(matrix(positionals.slice(1).join(' '))))
    return
  }
  const id = values.run ?? start(platforms(positionals.join(' ')), values.branch)
  console.error(`Building: ${run('gh', 'run', 'view', id, '--json', 'url', '--jq', '.url')}\nIf this stops, get the installers with: node scripts/dev-app.mjs --run ${id}`)
  const out = values.out ? resolve(values.out) : mkdtempSync(join(tmpdir(), 'writan-dev-'))
  mkdirSync(out, { recursive: true })
  if (!(await follow(id, out))) process.exitCode = 1
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(error.message)
    process.exitCode = 1
  })
}
