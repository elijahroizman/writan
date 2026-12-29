// Checks repo file hygiene: no two tracked paths may differ only by case (breaks macOS/Windows
// checkouts and, for .ts beside .tsx, their builds), and every tests/stress/{ui,native}/*.mjs file except ui/harness.mjs must be listed
// in scripts/test-browser.mjs's `all`, `sharing` or `notInCI` (with a reason) array.

import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const REPO_ROOT = resolve(fileURLToPath(new URL('..', import.meta.url)))
const HARNESS = 'tests/stress/ui/harness.mjs'

function listTrackedFiles(root) {
  const raw = execFileSync('git', ['ls-files', '-z'], { cwd: root, encoding: 'utf8' })
  return raw.split('\0').filter(Boolean)
}

function lineAt(source, index) {
  let line = 1
  for (let i = 0; i < index; i++) {
    if (source.charCodeAt(i) === 10) line++
  }
  return line
}

function extractArraySlice(source, name) {
  const re = new RegExp(`(?:^|\\n)\\s*(?:export\\s+)?const\\s+${name}\\s*=\\s*\\[`)
  const m = re.exec(source)
  if (!m) return null
  const start = m.index + m[0].length - 1
  let depth = 0
  let quote = null
  let inLineComment = false
  for (let i = start; i < source.length; i++) {
    const ch = source[i]
    if (inLineComment) {
      if (ch === '\n') inLineComment = false
      continue
    }
    if (quote) {
      if (ch === '\\') i++
      else if (ch === quote) quote = null
      continue
    }
    if (ch === '/' && source[i + 1] === '/') {
      inLineComment = true
      i++
      continue
    }
    if (ch === "'" || ch === '"' || ch === '`') {
      quote = ch
      continue
    }
    if (ch === '[') depth++
    else if (ch === ']') {
      depth--
      if (depth === 0) return { body: source.slice(start + 1, i), offset: start + 1 }
    }
  }
  return null
}

function stripComments(text) {
  return text.replace(/\/\/[^\n]*/g, (m) => ' '.repeat(m.length))
}

function parseStringArray(source, slice) {
  const clean = stripComments(slice.body)
  const items = []
  for (const m of clean.matchAll(/(['"])([^'"]+)\1/g)) {
    items.push({ file: m[2], line: lineAt(source, slice.offset + m.index) })
  }
  return items
}

function parseNotInCI(source, slice, errors) {
  const clean = stripComments(slice.body)
  const items = []
  let i = 0
  while (i < clean.length) {
    while (i < clean.length && /[\s,]/.test(clean[i])) i++
    if (i >= clean.length) break
    const line = lineAt(source, slice.offset + i)
    if (clean[i] === '[') {
      const end = clean.indexOf(']', i)
      if (end === -1) break
      const inner = clean.slice(i + 1, end)
      const strings = [...inner.matchAll(/(['"])((?:\\.|(?!\1).)*)\1/g)].map((m) => m[2])
      if (strings.length < 1) {
        errors.push(`scripts/test-browser.mjs:${line}: malformed \`notInCI\` entry. Use ['path', 'reason'].`)
      } else {
        items.push({ file: strings[0], reason: strings[1] ?? '', line })
      }
      i = end + 1
    } else if (clean[i] === "'" || clean[i] === '"') {
      const q = clean[i]
      const end = clean.indexOf(q, i + 1)
      if (end === -1) break
      const file = clean.slice(i + 1, end)
      items.push({ file, reason: '', line })
      i = end + 1
    } else {
      i++
    }
  }
  return items
}

export function checkRepoFiles({ root = REPO_ROOT, tracked } = {}) {
  const files = (tracked ?? listTrackedFiles(root)).map((f) => f.replaceAll('\\', '/'))
  const trackedSet = new Set(files)
  const errors = []

  // 1. Case-insensitive path collisions (breaks macOS/Windows checkouts).
  // Imports leave out .ts and .tsx, so there `Shapes.tsx` is taken for `shapes.ts`.
  const imported = (file) => file.replace(/\.tsx?$/, '')
  const lowerSeen = new Map()
  for (const file of files) {
    const key = imported(file).toLowerCase()
    const first = lowerSeen.get(key)
    if (first && imported(first) !== imported(file)) {
      errors.push(`${file}: collides in case with "${first}". Rename one so macOS and Windows checkouts work.`)
    } else {
      lowerSeen.set(key, file)
    }
  }

  // 2. Every tests/stress/{ui,native}/*.mjs (except ui/harness.mjs) must be in `all`, `sharing` or `notInCI`.
  const runnerPath = 'scripts/test-browser.mjs'
  const runnerFull = join(root, runnerPath)
  if (!existsSync(runnerFull)) {
    errors.push(`${runnerPath}: missing file. Restore it to track browser test coverage.`)
    return errors
  }

  const runnerSource = readFileSync(runnerFull, 'utf8')
  const allSlice = extractArraySlice(runnerSource, 'all')
  const sharingSlice = extractArraySlice(runnerSource, 'sharing')
  const notInCISlice = extractArraySlice(runnerSource, 'notInCI')

  if (!allSlice) {
    errors.push(`${runnerPath}: missing \`all\` array of browser tests.`)
  }
  if (!notInCISlice) {
    errors.push(`${runnerPath}: missing \`notInCI\` array listing skipped browser tests and their reasons.`)
  }
  if (!allSlice || !notInCISlice) return errors

  const allEntries = [...parseStringArray(runnerSource, allSlice), ...(sharingSlice ? parseStringArray(runnerSource, sharingSlice) : [])]
  const notInCIEntries = parseNotInCI(runnerSource, notInCISlice, errors)

  const inAll = new Set()
  for (const { file, line } of allEntries) {
    if (inAll.has(file)) {
      errors.push(`${runnerPath}:${line}: duplicate "${file}" in \`all\`. Remove the extra entry.`)
    } else {
      inAll.add(file)
    }
    if (!trackedSet.has(file)) {
      errors.push(`${runnerPath}:${line}: "${file}" does not exist. Remove it from \`all\` or update its path.`)
    }
  }

  const inNotInCI = new Set()
  for (const { file, reason, line } of notInCIEntries) {
    if (inNotInCI.has(file)) {
      errors.push(`${runnerPath}:${line}: duplicate "${file}" in \`notInCI\`. Remove the extra entry.`)
    } else {
      inNotInCI.add(file)
    }
    if (inAll.has(file)) {
      errors.push(`${runnerPath}:${line}: "${file}" is in both \`all\` and \`notInCI\`. Keep it in only one.`)
    }
    if (!reason.trim()) {
      errors.push(`${runnerPath}:${line}: \`notInCI\` entry "${file}" needs a short reason explaining why it is skipped in CI.`)
    }
    if (!trackedSet.has(file)) {
      errors.push(`${runnerPath}:${line}: "${file}" does not exist. Remove it from \`notInCI\` or update its path.`)
    }
  }

  const stressTests = files.filter(
    (f) => /^tests\/stress\/(?:ui|native)\/[^/]+\.mjs$/.test(f) && f !== HARNESS,
  )
  for (const file of stressTests) {
    if (!inAll.has(file) && !inNotInCI.has(file)) {
      errors.push(`${file}: not listed in ${runnerPath}. Add it to \`all\` or to \`notInCI\` with a reason.`)
    }
  }

  return errors
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const errors = checkRepoFiles()
  if (errors.length) {
    for (const err of errors) console.error(err)
    process.exitCode = 1
  }
}
