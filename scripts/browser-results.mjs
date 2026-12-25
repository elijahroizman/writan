// Keeps what each browser test that passed on main used, so a pull request that changes none of it
// doesn't run that test again (test-browser.mjs). What counts:
//   - the build's files its page loaded, compared without their hashes (perf-same.mjs),
//   - the repository's files the test's own process read (trace-inputs.mjs), and
//   - what every test shares: the packages, Node, the runner's image and the scripts that run them.
// A test that runs another program, such as a relay, always runs.
import { createHash } from 'node:crypto'
import { existsSync, mkdtempSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { codeOf } from './perf-same.mjs'

const ROOT = fileURLToPath(new URL('..', import.meta.url))
const sha = (content) => createHash('sha256').update(content).digest('hex').slice(0, 32)

/** A digest of a file, or of a folder's list, or that there's nothing there. */
function digest(root, path) {
  const full = join(root, path)
  if (!existsSync(full)) return 'missing'
  return sha(statSync(full).isDirectory() ? readdirSync(full).sort().join('\0') : readFileSync(full))
}

function shared(root) {
  const read = (path) => (existsSync(join(root, path)) ? readFileSync(join(root, path), 'utf8') : '')
  // Without its lists of tests: a new test, or a test's new time, changes nothing for the others.
  const runner = read('scripts/test-browser.mjs').replace(/^ {2}\['tests\/.*\],\n/gm, '')
  const scripts = ['trace-inputs', 'browser-results', 'perf-same', 'perf-serve'].map((name) => read(`scripts/${name}.mjs`))
  return sha([runner, ...scripts, read('package-lock.json'), read('vite.config.ts'), process.version, process.env.ImageVersion ?? ''].join('\0'))
}

export function resultsFor(file, { root = ROOT, dist = join(root, 'dist') } = {}) {
  const code = codeOf(dist)
  const key = shared(root)
  const traces = mkdtempSync(join(tmpdir(), 'writan-browser-results-'))
  const traceOf = (script) => join(traces, `${basename(script)}.json`)
  const passes = {}
  let before = {}
  try {
    const saved = JSON.parse(readFileSync(file, 'utf8'))
    if (saved.key === key) before = saved.passes
  } catch {
    // None saved yet, or not readable: every test runs.
  }
  const holds = ({ files, served }) =>
    Object.entries(files).every(([path, was]) => digest(root, path) === was) &&
    Object.entries(served).every(([name, was]) => code.named.get(name) === was)
  return {
    /** The tests whose last pass on main still holds. */
    reusable: (scripts) => scripts.filter((script) => before[script] && holds(before[script])),
    /** One of `scripts`, chosen by `seed`. */
    pick: (scripts, seed) => (scripts.length ? scripts[Number.parseInt(sha(seed).slice(0, 8), 16) % scripts.length] : undefined),
    /** Where the test about to run writes what it read. */
    start: traceOf,
    /** Keeps a pass, unless something the test used can't be followed. */
    passed(script, asked) {
      let trace
      try {
        trace = JSON.parse(readFileSync(traceOf(script), 'utf8'))
      } catch {
        return
      }
      // Plugins are served from their own folders, outside the build.
      const urls = [...asked]
      if (trace.unsafe.length || !urls.length || !trace.files.includes(script) || urls.some((url) => url.startsWith('/plugins/'))) return
      const served = urls.map((url) => code.at(url))
      if (served.some((f) => !f || code.named.get(f.name) !== f.digest)) return
      passes[script] = {
        files: Object.fromEntries(trace.files.map((path) => [path, digest(root, path)])),
        served: Object.fromEntries(served.map((f) => [f.name, f.digest])),
      }
    },
    save: () => writeFileSync(file, JSON.stringify({ key, passes })),
  }
}
