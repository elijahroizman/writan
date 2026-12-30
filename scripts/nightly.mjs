#!/usr/bin/env node
// Version and release notes for a nightly build (.github/workflows/nightly.yml), and SemVer order
// for the Release workflow's nightly feed. Run from the repository root with the tags fetched.
//
//   node scripts/nightly.mjs version          1.1.0-nightly.202611280930: the next minor release
//                                             after the latest published stable release, with
//                                             the UTC date and time.
//   node scripts/nightly.mjs names [version]  The names a nightly goes by, as key=value lines for
//                                             $GITHUB_OUTPUT: version, tag, label (the tag without
//                                             its v, which the file names use) and title. Without
//                                             a version, for a nightly built now.
//   node scripts/nightly.mjs tag-version <tag>
//                                             The version a release tag stands for: v1.0.0 is
//                                             1.0.0, v1.1.0-nightly-2026-11-28-0930 is
//                                             1.1.0-nightly.202611280930.
//   node scripts/nightly.mjs changes          What's new for whoever writes the highlights: each
//                                             commit since the previous nightly since the latest
//                                             published stable minor release, or else that stable
//                                             release, that changes the app. Exits 3 when none do,
//                                             so there's nothing to build a nightly for.
//   node scripts/nightly.mjs notes [file]     The pre-release's notes, in Markdown: the highlights
//                                             in the file, or else in the NOTES environment
//                                             variable, then a count of the fixes and a link to
//                                             every change. Fails when the highlights are too many
//                                             or too long. docs/internals/releasing.md says how to
//                                             write them.
//   node scripts/nightly.mjs newer <a> <b>    Exits 0 when version a is newer than b.
//
// The latest published stable release comes from STABLE_RELEASES: the tags of the GitHub
// releases that are public and not pre-releases, which the workflow reads with gh. A stable tag
// whose release never published doesn't count, so a nightly built while v1.1.0's build is failing
// stays a 1.1.0 nightly, and 1.1.0 still replaces it in the nightly feed once it's out. Without
// STABLE_RELEASES, outside GitHub Actions, the commands use the git tags instead, for a dry run.
//
// A nightly is a pre-release of the next minor version: after 1.0.0, and after a 1.0.1 hotfix
// too, it's 1.1.0-nightly.<stamp>. It sorts after the stable release it follows and before the
// next minor one, and nightlies sort by their build time. The stamp is a single number, since
// SemVer forbids leading zeros in a numeric identifier (0930 alone would be invalid).
//
// That SemVer version is what the updaters compare, and it goes into tauri.conf.json, latest.json
// and the packages. People see one name built from it, everywhere else:
//
//   tag         v1.1.0-nightly-2026-11-28-0930   (a tag can't hold a space or a colon)
//   title       Writan Nightly v1.1.0 2026-11-28 09:30 UTC
//   in the app  Nightly v1.1.0 2026-11-28 09:30 UTC   (displayVersion in src/lib/versions.ts)
//   files       Writan_1.1.0-nightly-2026-11-28-0930_x64.dmg
//
// The tag maps one to one back to the version (tagVersion here, version_from_tag in
// src-tauri/src/update.rs, versionFromTag in src/lib/versions.ts). scripts/check-nightly.mjs
// tests this script.

import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'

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

/** The highest stable version among `tags`, or undefined. */
const highestStable = (tags) =>
  tags
    .filter((tag) => STABLE_TAG.test(tag))
    .map((tag) => tag.slice(1))
    .sort(compareVersions)
    .at(-1)

/** The latest published stable release, which the next nightly is the next minor version after. */
function latestStable() {
  const published = process.env.STABLE_RELEASES
  if (published !== undefined) {
    const latest = highestStable(published.split(/\s+/))
    if (!latest) throw new Error('No published stable release: STABLE_RELEASES has no vX.Y.Z tag.')
    return latest
  }
  if (process.env.GITHUB_ACTIONS === 'true') {
    throw new Error("Set STABLE_RELEASES to the published stable releases' tags (gh api repos/<owner>/<repo>/releases).")
  }
  const latest = highestStable(git('tag', '--list', 'v*').split('\n'))
  if (!latest) throw new Error('No stable vX.Y.Z tag. Fetch the tags (git fetch --tags).')
  console.error(`Dry run: using the highest stable git tag, v${latest}, which may not be published. STABLE_RELEASES sets the published ones.`)
  return latest
}

/** The nightly built at `now` after the stable release `stable`: the next minor version's pre-release. */
export function nightlyVersion(stable, now = new Date()) {
  const [major, minor] = stable.split('.').map(Number)
  const pad = (n) => String(n).padStart(2, '0')
  const stamp = `${now.getUTCFullYear()}${pad(now.getUTCMonth() + 1)}${pad(now.getUTCDate())}${pad(now.getUTCHours())}${pad(now.getUTCMinutes())}`
  return `${major}.${minor + 1}.0-nightly.${stamp}`
}

const NIGHTLY_VERSION = /^(\d+\.\d+\.\d+)-nightly\.(\d{4})(\d{2})(\d{2})(\d{2})(\d{2})$/
const NIGHTLY_TAG = /^v(\d+\.\d+\.\d+)-nightly-(\d{4})-(\d{2})-(\d{2})-(\d{2})(\d{2})$/
// How nightlies were tagged before they were the next minor version: v1.0.1-nightly.202611291133.
const OLD_NIGHTLY_TAG = /^v\d+\.\d+\.\d+-nightly\.\d{12}$/

/** The names a nightly version goes by. Throws for anything that isn't a nightly version. */
export function nightlyNames(version) {
  const m = NIGHTLY_VERSION.exec(version)
  if (!m) throw new Error(`not a nightly version: ${version}`)
  const [, base, y, mo, d, h, mi] = m
  const label = `${base}-nightly-${y}-${mo}-${d}-${h}${mi}`
  return { version, tag: `v${label}`, label, title: `Writan Nightly v${base} ${y}-${mo}-${d} ${h}:${mi} UTC` }
}

/** The version a release tag stands for: the tag without its v, with a nightly's date put back into one stamp. */
export function tagVersion(tag) {
  const m = NIGHTLY_TAG.exec(tag)
  if (m) return `${m[1]}-nightly.${m.slice(2).join('')}`
  return /^v\d/.test(tag) ? tag.slice(1) : tag
}

/** Most highlights in a nightly's notes, and most words in each: they show in the app's update panel. */
export const MOST_HIGHLIGHTS = 6
export const MOST_WORDS = 35

/** What's wrong with the highlights someone wrote for a nightly, or null. */
export function highlightsProblem(text) {
  const lines = text.split('\n').filter((line) => line.trim())
  const odd = lines.find((line) => !/^- \*\*[^*]+[.!?]\*\* \S/.test(line))
  if (odd) return `Every line has to look like "- **PDF tables that stay tables.** Converting a PDF to Word now keeps them.", and this one doesn't: ${odd}`
  if (lines.length > MOST_HIGHLIGHTS) return `${lines.length} highlights, and at most ${MOST_HIGHLIGHTS} fit. Keep the most useful and leave out the rest, which the notes link to. Don't join different features to fit them in.`
  const long = lines.find((line) => line.split(/\s+/).length - 1 > MOST_WORDS)
  if (long) return `At most ${MOST_WORDS} words in a highlight: ${long}`
  return null
}

/** What the app is built from. A nightly with changes only elsewhere would be the same app again. */
const APP = [
  ...['src', 'crates', 'src-tauri', 'public', 'assets', 'index.html', 'headless.html', 'vite.config.ts', 'package.json', 'package-lock.json'],
  ...['engine.mjs', 'wasm-tools.mjs', 'licenses.mjs', 'debian-repack.sh', 'arch-package.sh'].map((script) => `scripts/${script}`),
]

/**
 * Where a nightly's list of changes starts: the newest earlier nightly this commit has since the
 * minor release `stable` belongs to, or else the stable release itself. A stable hotfix tagged
 * after a nightly doesn't reset it: a v1.0.1 hotfix tagged on main after a 1.1.0 nightly would be
 * the newest tag, and the hotfix's changes would be left out of the next 1.1.0 nightly, whose
 * readers never see 1.0.1's notes, as it's older than their nightly. Nightlies tagged the old way
 * (v1.0.1-nightly.202611291133) count too, so the first new-style one starts where they ended. A
 * failed nightly stays a draft, and a draft has no tag, so its changes show up in the next one.
 */
function notesBaseline(stable) {
  const [major, minor] = stable.split('.')
  const minorRelease = `${major}.${minor}.0`
  const nightlies = git('tag', '--merged', 'HEAD', '--list', 'v*-nightly*')
    .split('\n')
    .filter((tag) => NIGHTLY_TAG.test(tag) || OLD_NIGHTLY_TAG.test(tag))
    .filter((tag) => compareVersions(tagVersion(tag), minorRelease) > 0)
    .sort((a, b) => compareVersions(tagVersion(a), tagVersion(b)))
  if (nightlies.length) return { since: nightlies.at(-1), label: 'the last nightly' }
  try {
    git('rev-parse', '--quiet', '--verify', `refs/tags/v${stable}`)
    return { since: `v${stable}`, label: `v${stable}` }
  } catch {
    // No tag for it here: every commit is new.
    return { since: '', label: '' }
  }
}

/** The commits since the last nightly, newest first, without merges: all of them, or those that change `paths`. */
function commitsSince(since, paths = []) {
  const range = since ? `${since}..HEAD` : 'HEAD'
  return git('log', '--no-merges', '--format=%h %s', range, '--', ...paths)
    .split('\n')
    .filter(Boolean)
}

const plural = (n, one, more) => `${n} ${n === 1 ? one : more}`

function changes() {
  const { since, label } = notesBaseline(latestStable())
  const commits = commitsSince(since, APP)
  if (!commits.length) return null
  return `${plural(commits.length, 'change', 'changes')} to the app${since ? ` since ${since}` : ''}\n\n${commits.join('\n')}\n`
}

function notes(file) {
  const { since, label } = notesBaseline(latestStable())
  const commits = commitsSince(since)
  const repo = process.env.GITHUB_REPOSITORY || 'elijahroizman/writan'
  // Markdown ends a line at a lone carriage return too.
  const highlights = (file ? readFileSync(file, 'utf8') : process.env.NOTES || '').replace(/\r\n?/g, '\n').trim()
  const problem = highlights && highlightsProblem(highlights)
  if (problem) throw new Error(problem)
  const out = highlights ? [highlights] : []
  const fixes = commits.filter((commit) => /^\S+ (?:fix|perf)(?:\([^)]*\))?!?:/.test(commit)).length
  if (fixes) out.push(`**${highlights ? 'Plus ' : ''}${fixes} ${highlights ? 'more ' : ''}bug ${fixes === 1 ? 'fix or performance improvement' : 'fixes and performance improvements'}.**`)
  const all = plural(commits.length, 'change', 'changes')
  const tag = process.env.TAG
  out.push(since ? `[${all}](https://github.com/${repo}/compare/${since}...${tag || git('rev-parse', 'HEAD')}) since ${label}` : all)
  return out.join('\n\n') + '\n'
}

const [command, ...args] = process.argv.slice(2)
try {
  if (command === 'version') {
    process.stdout.write(nightlyVersion(latestStable()) + '\n')
  } else if (command === 'names' && args.length <= 1) {
    const names = nightlyNames(args[0] ?? nightlyVersion(latestStable()))
    process.stdout.write(Object.entries(names).map(([key, value]) => `${key}=${value}\n`).join(''))
  } else if (command === 'tag-version' && args.length === 1) {
    process.stdout.write(tagVersion(args[0]) + '\n')
  } else if (command === 'changes') {
    const list = changes()
    if (list) process.stdout.write(list)
    else {
      console.error('Nothing in the app has changed since the last nightly.')
      process.exit(3)
    }
  } else if (command === 'notes' && args.length <= 1) {
    process.stdout.write(notes(args[0]))
  } else if (command === 'newer' && args.length === 2) {
    process.exit(compareVersions(args[0], args[1]) > 0 ? 0 : 1)
  } else if (command !== undefined) {
    console.error('usage: node scripts/nightly.mjs version | names [version] | tag-version <tag> | changes | notes [file] | newer <a> <b>')
    process.exit(2)
  }
} catch (err) {
  console.error(err instanceof Error ? err.message : String(err))
  process.exit(1)
}
