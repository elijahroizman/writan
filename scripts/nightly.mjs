#!/usr/bin/env node
// Version and release notes for a nightly build (.github/workflows/nightly.yml), and SemVer order
// for the Release workflow's nightly feed. Run from the repository root with the tags fetched.
//
//   node scripts/nightly.mjs version          1.0.1-nightly.202611280930: the latest stable tag's
//                                             next patch release, with the UTC date and time.
//   node scripts/nightly.mjs notes            The pre-release's notes, in Markdown: the NOTES
//                                             environment variable, then each feat PR merged since
//                                             the previous nightly as a highlight, and a count of
//                                             the rest.
//   node scripts/nightly.mjs newer <a> <b>    Exits 0 when version a is newer than b.
//
// A nightly sorts after the stable release it follows and before the next one, and nightlies
// sort by their build time. The stamp is a single number, since SemVer forbids leading zeros in
// a numeric identifier (0930 alone would be invalid).

import { execFileSync } from 'node:child_process'

const git = (...args) => execFileSync('git', args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).trim()

/** SemVer order: negative, zero or positive as `a` is older, equal or newer. */
export function compareVersions(a, b) {
  const split = (v) => {
    const core = v.split('+')[0]
    const dash = core.indexOf('-')
    const release = (dash < 0 ? core : core.slice(0, dash)).split('.').map((n) => BigInt(/^\d+$/.test(n) ? n : 0))
    return { release, pre: dash < 0 ? null : core.slice(dash + 1).split('.') }
  }
  const pa = split(a)
  const pb = split(b)
  for (let i = 0; i < Math.max(pa.release.length, pb.release.length); i++) {
    const x = pa.release[i] ?? 0n
    const y = pb.release[i] ?? 0n
    if (x !== y) return x > y ? 1 : -1
  }
  if (!pa.pre || !pb.pre) return pa.pre ? -1 : pb.pre ? 1 : 0
  for (let i = 0; i < Math.max(pa.pre.length, pb.pre.length); i++) {
    const x = pa.pre[i]
    const y = pb.pre[i]
    if (x === undefined) return -1
    if (y === undefined) return 1
    const nx = /^\d+$/.test(x)
    const ny = /^\d+$/.test(y)
    if (nx && ny) {
      if (BigInt(x) !== BigInt(y)) return BigInt(x) > BigInt(y) ? 1 : -1
    } else if (nx !== ny) {
      return nx ? -1 : 1
    } else if (x !== y) {
      return x > y ? 1 : -1
    }
  }
  return 0
}

const STABLE_TAG = /^v(\d+)\.(\d+)\.(\d+)$/

function latestStable() {
  const versions = git('tag', '--list', 'v*')
    .split('\n')
    .filter((tag) => STABLE_TAG.test(tag))
    .map((tag) => tag.slice(1))
    .sort(compareVersions)
  const latest = versions.at(-1)
  if (!latest) throw new Error('No stable vX.Y.Z tag. Fetch the tags (fetch-depth: 0).')
  return latest
}

export function nightlyVersion(stable, now = new Date()) {
  const [major, minor, patch] = stable.split('.').map(Number)
  const pad = (n) => String(n).padStart(2, '0')
  const stamp = `${now.getUTCFullYear()}${pad(now.getUTCMonth() + 1)}${pad(now.getUTCDate())}${pad(now.getUTCHours())}${pad(now.getUTCMinutes())}`
  return `${major}.${minor}.${patch + 1}-nightly.${stamp}`
}

// PR titles follow Conventional Commits (.github/workflows/pr-checks.yml), and squash merges make
// them the commit subjects.
const TITLE = /^(\w+)(?:\(([a-z0-9][a-z0-9-]*)\))?(!)?: (.+?)(?: \(#\d+\))?$/

// Scopes that aren't written as a capitalised word.
const LABELS = { ai: 'AI', mcp: 'MCP', ocr: 'OCR', pdf: 'PDF', latex: 'LaTeX', ui: 'UI', cli: 'CLI', macos: 'macOS' }

const sentence = (text) => {
  const s = text.trim().replace(/[.\s]+$/, '')
  return `${s.charAt(0).toUpperCase()}${s.slice(1)}.`
}

/**
 * The release-notes body for a list of commit subjects, the way T3 Code writes its releases: each
 * `feat` PR as a bold-labelled highlight, then one line counting everything else.
 */
export function summarise(subjects) {
  const highlights = []
  for (const subject of subjects) {
    const m = TITLE.exec(subject)
    if (!m || m[1] !== 'feat') continue
    const [, , scope, breaking, summary] = m
    const label = scope ? `**${LABELS[scope] ?? sentence(scope).slice(0, -1)}.** ` : ''
    highlights.push(`- ${label}${breaking ? 'Breaking: ' : ''}${sentence(summary)}`)
  }
  const rest = subjects.length - highlights.length
  const out = []
  if (highlights.length) out.push(highlights.join('\n'))
  if (rest) {
    const what = `${rest} ${highlights.length ? 'more ' : ''}${rest === 1 ? 'fix or improvement' : 'fixes and improvements'}`
    out.push(`### ${highlights.length ? 'Plus ' : ''}${what}.`)
  }
  return out
}

function notes() {
  // The previous nightly's tag, even when a stable release came out after it. A failed nightly
  // stays a draft, and a draft has no tag, so its changes show up in the next one. Before the
  // first nightly, the latest stable tag.
  let since = ''
  let label = ''
  try {
    since = git('describe', '--tags', '--abbrev=0', '--match', 'v*-nightly.*', 'HEAD')
    label = 'the previous nightly'
  } catch {
    try {
      since = git('describe', '--tags', '--abbrev=0', '--match', 'v[0-9]*', '--exclude', 'v*-*', 'HEAD')
      label = since
    } catch {
      // No tag yet: every commit is new.
    }
  }
  const range = since ? [`${since}..HEAD`] : ['HEAD']
  const subjects = git('log', '--no-merges', '--format=%s', ...range)
    .split('\n')
    .filter(Boolean)
  const sha = git('rev-parse', 'HEAD')
  const repo = process.env.GITHUB_REPOSITORY || 'elijahroizman/writan'
  const count = `${subjects.length} ${subjects.length === 1 ? 'change' : 'changes'}`
  const out = [
    `Nightly build of \`main\` at [\`${sha.slice(0, 7)}\`](https://github.com/${repo}/commit/${sha}) · ${count}${since ? ` since [${label}](https://github.com/${repo}/releases/tag/${since})` : ''}.`,
  ]
  const extra = (process.env.NOTES || '').trim()
  if (extra) out.push(extra)
  if (subjects.length) out.push(...summarise(subjects))
  else out.push('No changes since the previous build.')
  if (since && subjects.length) out.push(`[All changes since ${label}](https://github.com/${repo}/compare/${since}...${sha})`)
  return out.join('\n\n') + '\n'
}

const [command, ...args] = process.argv.slice(2)
if (command === 'version') {
  process.stdout.write(nightlyVersion(latestStable()) + '\n')
} else if (command === 'notes') {
  process.stdout.write(notes())
} else if (command === 'newer' && args.length === 2) {
  process.exit(compareVersions(args[0], args[1]) > 0 ? 0 : 1)
} else if (command !== undefined) {
  console.error('usage: node scripts/nightly.mjs version | notes | newer <a> <b>')
  process.exit(2)
}
