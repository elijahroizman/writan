// Compares the performance corpus between two production builds on one machine, so CI notices
// when a pull request makes the app slower or heavier than main.
//
// Each scenario runs as pairs: one run on each build, in alternating order so neither build
// always gets the warmer machine. Every scenario gets 2 pairs. One where a metric looks worse in
// either pair gets 4 more. A metric is worse only when it is past its threshold in at least 2 of
// every 3 pairs, so one slow run on a shared machine can't fail the job or hide a regression.
// Memory is the PSS of the page's renderer processes, with Chromium on Linux only: what they
// still hold after full collections at the end of the scenario, and their peak, sampled every
// 100 ms. The peak depends on when the collector runs, so it only catches large spikes.
//
// Build both with VITE_TEST_HOOKS=1, then:
//   node scripts/perf-compare.mjs [--webkit] [--mobile|--ios] <main's dist> <this dist>
//
// It runs Chromium, or WebKit with --webkit, which is the engine of the Mac app. PERF_BUDGET_*
// limits apply to this build in Chromium only. WebKit and other systems than Linux compare
// timings and bytes only.
import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import { appendFileSync, existsSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { descendants, pageMemoryMb, withEnv } from '../tests/stress/perf/pss.mjs'

const root = fileURLToPath(new URL('../', import.meta.url))
const args = process.argv.slice(2)
const webkit = args.includes('--webkit')
const ios = args.includes('--ios')
const mobile = ios || args.includes('--mobile')
const dirs = args.filter((a) => a !== '--webkit' && a !== '--mobile' && a !== '--ios').map((d) => resolve(d))
if (dirs.length !== 2) throw new Error('Usage: node scripts/perf-compare.mjs [--webkit] [--mobile|--ios] <main dist> <this dist>')
for (const d of dirs) if (!existsSync(`${d}/index.html`)) throw new Error(`Missing build: ${d}/index.html`)
const fixtures = `${root}tests/stress/perf/generated/`
const HOST = '127.0.0.1'
const FIRST_PAIRS = 2
const MORE_PAIRS = 4
const RUN_TIMEOUT_MS = 180_000
const linux = process.platform === 'linux'
const engine = webkit ? 'WebKit' : 'Chromium'
// How many runs of this build may fail per scenario. See measure() below.
const allowed = webkit ? 1 : 0
const os = { linux: 'Linux', darwin: 'macOS', win32: 'Windows' }[process.platform] ?? process.platform

// In one pair, a metric is worse when this build's value is over `ratio` times main's and more
// than `floor` above it. The floor is the smallest change a person could notice. WebKit on the
// macOS runners varies about twice as much between runs of one build, so there a timing must be
// at least 1.5 times main's and twice the floor above it.
const ms = (key, floor, ratio = 1.25) => (webkit ? { key, unit: 'ms', ratio: Math.max(ratio, 1.5), floor: floor * 2 } : { key, unit: 'ms', ratio, floor })
const mem = linux && !webkit
  ? [
      { key: 'retainedMb', unit: 'MB', ratio: 1.1, floor: 10 },
      { key: 'peakMb', unit: 'MB', ratio: 1.25, floor: 40 },
    ]
  : []
// --mobile compares two build:mobile outputs. Desktop bundles have no phone UI.
// --ios uses two build:ios bundles and the native message boundary. SwiftUI runs on-device only.
const SCENARIOS = ios ? [
  { name: 'iOS Word canvas', type: 'ios', metrics: [ms('appMs', 30), ms('openMs', 25), ms('medianKeyMs', 1), ms('p95KeyMs', 2), ms('scrollMs', 34), ms('saveMs', 15), ms('exportMs', 40), ...mem] },
] : mobile ? [
  { name: 'iPhone library and Word', type: 'mobile', metrics: [ms('appMs', 30), ms('appearanceMs', 30), ms('openMs', 25), ms('medianKeyMs', 1), ms('p95KeyMs', 2), ms('scrollMs', 34), ms('saveMs', 15), ms('exportMs', 40), ...mem] },
] : [
  { name: 'startup', type: 'startup', metrics: [{ key: 'encodedBytes', unit: 'B', ratio: 1.03, floor: 8192 }, ms('appMs', 30), ms('homeLayoutMs', 16), ...mem] },
  { name: 'normal Word document', type: 'docx', file: 'normal-document.docx', metrics: [ms('firstPaintMs', 25), ms('fullLayoutMs', 25), ms('medianKeyMs', 1), ms('scrollMs', 34, 1.5), ms('saveMs', 10), ...mem] },
  { name: 'Word typing above a table', type: 'docx-typing', metrics: [ms('medianKeyMs', 1), ms('p95KeyMs', 2), ...mem] },
  { name: 'edited Word document to PDF', type: 'docx-pdf', metrics: [ms('exportMs', 40), ...mem] },
  { name: 'first workspace commands after restore', type: 'restored-commands', metrics: [ms('historyMs', 30), ms('convertMs', 30), ms('focusMs', 30), ...mem] },
  { name: 'Word document with equations', type: 'docx', file: 'equations-document.docx', metrics: [ms('firstPaintMs', 25), ms('fullLayoutMs', 25), ms('medianKeyMs', 1), ms('scrollMs', 34, 1.5), ms('saveMs', 10), ...mem] },
  { name: 'long Word document', type: 'docx', metrics: [ms('firstPaintMs', 25), ms('fullLayoutMs', 50), ms('medianKeyMs', 1), ms('pasteMs', 10), ms('scrollMs', 34, 1.5), ms('saveMs', 15), ...mem] },
  { name: 'short note', type: 'markdown', file: 'normal-notes.md', metrics: [ms('firstPaintMs', 25), ms('medianKeyMs', 4, 1.5), ms('medianPreviewMs', 17), ...mem] },
  { name: 'note with equations', type: 'markdown', file: 'equations-notes.md', metrics: [ms('firstPaintMs', 25), ms('mathPaintMs', 25), ms('medianKeyMs', 4, 1.5), ms('medianPreviewMs', 17), ...mem] },
  { name: 'long note', type: 'markdown', metrics: [ms('firstPaintMs', 40), ms('medianKeyMs', 10, 1.5), ms('medianPreviewMs', 17), ...mem] },
  { name: 'large sheet', type: 'xlsx', metrics: [ms('firstPaintMs', 25), ms('medianKeyMs', 1), ms('saveMs', 20), ...mem] },
  { name: 'edited workbook to PDF', type: 'xlsx-pdf', metrics: [ms('exportMs', 30), ...mem] },
  { name: '2,000-row workbook to PDF', type: 'xlsx-pdf', file: 'print-sheet.xlsx', metrics: [ms('exportMs', 40), ...mem] },
  { name: 'edited workbook to Markdown', type: 'xlsx-markdown', metrics: [ms('exportMs', 15), ms('copyMs', 15), ...mem] },
  { name: 'large edited workbook to Markdown', type: 'xlsx-markdown', file: 'large-sheet.xlsx', metrics: [ms('exportMs', 25), ms('copyMs', 25), ...mem] },
  { name: 'edited workbook to CSV', type: 'xlsx-csv', metrics: [ms('csvMs', 15), ...mem] },
  { name: 'large edited workbook to CSV', type: 'xlsx-csv', file: 'large-sheet.xlsx', metrics: [ms('csvMs', 25), ...mem] },
  { name: 'formula workbook', type: 'formula-xlsx', metrics: [ms('firstPaintMs', 25), ms('localEditMedianMs', 2), ms('globalEditMedianMs', 8), ms('saveMs', 15), ...mem] },
  { name: 'large deck', type: 'pptx', metrics: [ms('firstPaintMs', 25), ms('switchMedianMs', 1), ms('editMedianMs', 1), ms('saveMs', 8), ...mem] },
  { name: 'jump to first and last slides', type: 'pptx-navigation', metrics: [ms('jumpMedianMs', 8), ...mem] },
  // In WebKit a search races the text the viewer reads in the background, so its time varies up
  // to 5 times between runs of one build.
  { name: 'long PDF', type: 'pdf', metrics: [ms('firstPaintMs', 30), ...(webkit ? [] : [ms('searchMs', 40), ms('repeatSearchMs', 20)]), ...mem] },
  { name: 'long PDF, copying all text', type: 'pdf-copy', metrics: [ms('copyMs', 40), ...mem] },
  { name: 'normal PDF, selecting text', type: 'pdf-select', file: 'normal-paper.pdf', metrics: [ms('firstPaintMs', 30), ms('textMs', 30), ms('scrollMs', 34, 1.5), ms('selectMs', 40), ...mem] },
  { name: 'normal PDF, zoom to sharp text', type: 'pdf-zoom', file: 'normal-paper.pdf', metrics: [ms('zoomMs', 34), ...mem] },
  { name: 'PDF export', type: 'pdf-export', metrics: [ms('wordImageHeavy.ms', 40), ms('slidesLarge.ms', 40), ms('imagesBatch12.ms', 25), ...mem] },
  { name: 'edited Word document to text', type: 'office-text', metrics: [ms('exportMs', 15), ...mem] },
  { name: 'edited deck to text', type: 'office-text', file: 'large-deck.pptx', metrics: [ms('exportMs', 20), ...mem] },
  { name: 'conversion', type: 'convert', metrics: [ms('docxToMd.ms', 30), ms('xlsxToMd.ms', 30), ms('mdToDocx.ms', 30), ms('pdfToDocx.ms', 40), ...mem] },
  { name: 'TIFF and metafile pictures', type: 'media-pictures', metrics: [ms('docxPicturesMs', 30), ms('pptxPicturesMs', 30), ...mem] },
  { name: 'first launch to focused Continue', type: 'welcome', metrics: [ms('focusMs', 30)] },
  { name: 'Home Join click to focused code field', type: 'join', metrics: [ms('focusMs', 30)] },
]

const children = new Set()
// Every process seen under a child, so the browser can be stopped even after the child exits.
const seen = new Map()
const watch = (child) => process.platform !== 'win32' && descendants(child.pid).forEach((pid) => seen.get(child)?.add(pid))
// Each benchmark gets its own value of this variable, which its browser inherits, so the browser
// is found even when the benchmark died before anything saw it.
const TAG = 'WRITAN_PERF_RUN'
let tags = 0
// Runs whose processes were still there after cleanup. They could slow the runs after them.
const outlived = []
const kill = (pids) => {
  for (const pid of pids) {
    try {
      process.kill(pid, 'SIGKILL')
    } catch {}
  }
}
/** Stops a child and every process seen under it or carrying its tag. */
function stop(child) {
  watch(child)
  // Benchmarks run in their own process group, which also holds processes they orphaned. The
  // browser makes its own group, so its processes are stopped by pid.
  kill([...(child.group ? [-child.pid] : []), child.pid, ...(seen.get(child) ?? [])])
  seen.delete(child)
  // Then by tag, until two scans 50 ms apart find none, since a browser may have started while
  // the rest stopped.
  if (!child.tag || process.platform === 'win32') return
  let empty = 0
  for (let i = 0; i < 10 && empty < 2; i++) {
    const tagged = withEnv(TAG, child.tag)
    empty = tagged.length ? 0 : empty + 1
    kill(tagged)
    if (empty === 2) break
    Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 50)
  }
  if (empty < 2) outlived.push(child.tag)
}
const stopAll = () => children.forEach(stop)
for (const sig of ['SIGINT', 'SIGTERM']) {
  process.on(sig, () => {
    stopAll()
    process.exit(128 + (sig === 'SIGINT' ? 2 : 15))
  })
}

/** Serves one build with Vite's preview server, once that server says it is listening. */
async function serve(dir, port) {
  const server = spawn(process.execPath, ['node_modules/vite/bin/vite.js', 'preview', '--host', HOST, '--port', String(port), '--strictPort', '--outDir', dir], {
    cwd: root,
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  children.add(server)
  seen.set(server, new Set())
  let log = ''
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`Vite preview for ${dir} did not start\n${log}`)), 30_000)
    server.stdout.on('data', (chunk) => {
      log += chunk
      // Vite colors its output on CI, which splits the words with escape codes.
      if (/Local:/.test(log.replace(/\x1b\[[0-9;]*m/g, ''))) {
        clearTimeout(timer)
        resolve()
      }
    })
    server.stderr.on('data', (chunk) => (log += chunk))
    server.once('exit', (code) => {
      clearTimeout(timer)
      reject(new Error(`Vite preview for ${dir} exited (${code}); is port ${port} in use?\n${log}`))
    })
  })
  return `http://${HOST}:${port}/`
}

/** Runs one scenario against one server: its JSON with the peak renderer memory added, or a problem. */
async function bench(url, scenario, isHead) {
  const tag = `${process.pid}-${++tags}`
  const env = { ...process.env, WRITAN_URL: url, ENGINE: webkit ? 'webkit' : 'chromium', PERF_RETAINED: '1', [TAG]: tag }
  delete env.WRITAN_BROWSER_CDP
  if (!isHead || webkit) for (const k of Object.keys(env)) if (k.startsWith('PERF_BUDGET_')) delete env[k]
  const args = ['tests/stress/perf/bench.mjs', `--type=${scenario.type}`]
  if (scenario.file) args.push(fixtures + scenario.file)
  const child = spawn(process.execPath, args, { cwd: root, env, stdio: ['ignore', 'pipe', 'pipe'], detached: process.platform !== 'win32' })
  child.group = process.platform !== 'win32'
  child.tag = tag
  children.add(child)
  seen.set(child, new Set())
  let out = ''
  let err = ''
  child.stdout.on('data', (c) => (out += c))
  child.stderr.on('data', (c) => (err += c))
  let peakMb = 0
  const sampler = mem.length
    ? setInterval(() => {
        watch(child)
        peakMb = Math.max(peakMb, pageMemoryMb(child.pid))
      }, 100)
    : null
  // 'close' waits for the pipes too, so the output is complete. A process left holding the pipes
  // can delay it forever, so the deadline doesn't wait for it.
  let timer
  const deadline = new Promise((resolve) => (timer = setTimeout(() => resolve(null), RUN_TIMEOUT_MS)))
  const closed = await Promise.race([once(child, 'close'), deadline])
  clearTimeout(timer)
  clearInterval(sampler)
  stop(child)
  children.delete(child)
  if (!closed) {
    child.stdout.destroy()
    child.stderr.destroy()
    return { problem: `timed out after ${RUN_TIMEOUT_MS / 1000} s` }
  }
  const [code, signal] = closed
  const tail = () => (out + err).trim().split('\n').slice(-15).join('\n')
  if (code !== 0 || signal) {
    let failures = null
    try {
      failures = JSON.parse(out.slice(out.indexOf('{'), out.lastIndexOf('}') + 1)).failures
    } catch {}
    return { problem: failures?.length ? failures.join('; ') : `${signal ?? `exit ${code}`}: ${tail()}` }
  }
  try {
    const json = JSON.parse(out.slice(out.indexOf('{'), out.lastIndexOf('}') + 1))
    if (peakMb) json.peakMb = peakMb
    const retained = Number(/^retainedMb=(\d+)$/m.exec(err)?.[1])
    if (retained) json.retainedMb = retained
    return { json }
  } catch {
    return { problem: `no JSON: ${tail()}` }
  }
}

const value = (json, key) => {
  const v = key.split('.').reduce((o, k) => o?.[k], json)
  return typeof v === 'number' && Number.isFinite(v) ? v : null
}
const median = (xs) => {
  const s = [...xs].sort((a, b) => a - b)
  if (!s.length) return null
  const mid = s.length >> 1
  return s.length % 2 ? s[mid] : (s[mid - 1] + s[mid]) / 2
}

/**
 * Per metric: the medians, the median change across pairs, and how many pairs were past the
 * threshold. It votes only when at least 2 of every 3 attempted pairs have the metric.
 */
function compare(r) {
  return r.metrics.map((m) => {
    const pairs = r.pairs.map(([b, h]) => [value(b, m.key), value(h, m.key)]).filter(([b, h]) => b !== null && h !== null)
    const worsePairs = pairs.filter(([b, h]) => h > b * m.ratio && h - b > m.floor).length
    const betterPairs = pairs.filter(([b, h]) => b > h * m.ratio && b - h > m.floor).length
    const base = median(pairs.map(([b]) => b))
    const head = median(pairs.map(([, h]) => h))
    const change = pairs.every(([b]) => b > 0) ? median(pairs.map(([b, h]) => (h - b) / b)) : null
    const diff = median(pairs.map(([b, h]) => h - b))
    // A WebKit run of this build that failed once was replaced, so it isn't an attempt.
    const attempts = r.runs - r.replaced
    const enough = pairs.length > 0 && pairs.length * 3 >= attempts * 2
    const vote = (n) => enough && n * 3 >= attempts * 2
    return { ...m, base, head, change, diff, pairs: pairs.length, worsePairs, missing: !enough, worse: vote(worsePairs), suspect: worsePairs > 0, better: vote(betterPairs) }
  })
}

process.on('exit', stopAll)
try {
  if (!mobile) {
    const generated = spawnSync('python3', ['tests/stress/perf/generate.py'], { cwd: root, stdio: 'inherit' })
    if (generated.status !== 0) throw new Error(`Generating the corpus failed (${generated.signal ?? `exit ${generated.status}`})`)
  }
  const mainUrl = await serve(dirs[0], 4181)
  const headUrl = await serve(dirs[1], 4182)
  const results = SCENARIOS.map((s) => ({ ...s, pairs: [], problems: [], baseProblems: [], runs: 0, retries: 0, replaced: 0, recovered: false }))
  // One unmeasured start on each build, so the first scenario doesn't pay for cold caches. In
  // WebKit a failure of this build there counts against startup's one allowed failure.
  const warmUp = []
  for (const url of [mainUrl, headUrl]) {
    const { problem } = await bench(url, SCENARIOS[0], false)
    if (problem && webkit && url === headUrl) results[0].problems.push(`warm-up: ${problem}`)
    // Main's failures elsewhere are tried again, so this one only goes in the report.
    else if (problem && webkit) warmUp.push(`main's build failed its warm-up: ${problem}`)
  }

  const pair = async (r) => {
    // A replacement keeps the order of the pair it replaces.
    const headFirst = (r.runs - r.replaced) % 2 === 1
    r.runs++
    const got = {}
    for (const isHead of headFirst ? [true, false] : [false, true]) {
      const { json, problem } = await bench(isHead ? headUrl : mainUrl, r, isHead)
      if (problem) (isHead ? r.problems : r.baseProblems).push(problem)
      else if (isHead && r.problems.length) r.recovered = true
      got[isHead ? 'head' : 'base'] = json
    }
    if (got.base && got.head) r.pairs.push([got.base, got.head])
    return !!(got.base && got.head)
  }
  // WebKit now and then stops a page that runs on both builds, with a crash or an engine error.
  // So there a pair this build failed is replaced by a new pair, once per scenario, and a second
  // failure fails the check. Elsewhere this is one pair.
  const attempt = async (r) => {
    const failed = r.problems.length
    if (await pair(r)) return
    if (r.problems.length > failed && r.problems.length <= allowed) {
      r.replaced++
      await attempt(r)
    }
  }
  // A pair main's build failed is tried again, twice at most per scenario. These retries count as
  // attempts, so they can't shrink the vote.
  const measure = async (r) => {
    const done = r.pairs.length
    await attempt(r)
    if (r.pairs.length === done && r.problems.length <= allowed && r.retries < 2) {
      r.retries++
      await attempt(r)
    }
  }
  for (const r of results) {
    console.log(`Measuring ${r.name}`)
    for (let i = 0; i < FIRST_PAIRS; i++) await measure(r)
  }
  for (const r of results.filter((r) => r.problems.length <= allowed && compare(r).some((m) => m.suspect))) {
    console.log(`Measuring ${r.name} ${MORE_PAIRS} more times`)
    for (let i = 0; i < MORE_PAIRS; i++) await measure(r)
  }

  const fmt = (v, unit) => (v === null ? 'n/a' : unit === 'B' ? `${Math.round(v / 1024)} KB` : unit === 'MB' ? `${Math.round(v)} MB` : `${Math.round(v * 10) / 10} ms`)
  const lines = [`## Performance against main, ${engine} on ${os}`, '', '| Scenario | Metric | main | this PR | Change | Pairs worse |', '| --- | --- | ---: | ---: | --- | ---: |']
  const regressions = []
  const failures = []
  const failedOnce = []
  for (const r of results) {
    if (r.problems.length > allowed) failures.push(`${r.name}: ${r.problems.join(' Then: ')}`)
    else if (r.problems.length && !r.recovered) failures.push(`${r.name}: no later run of this build finished: ${r.problems[0]}`)
    else if (r.problems.length) failedOnce.push(`${r.name}: ${r.problems[0]}`)
    // Main's build couldn't run it. If this pull request adds the scenario, the maintainer can
    // merge past this.
    if (!r.pairs.length) failures.push(r.problems.length ? `${r.name}: no pair finished on both builds${r.baseProblems.length ? `. main: ${r.baseProblems[0]}` : ''}` : `${r.name}: main's build failed every run: ${r.baseProblems[0]}`)
    for (const m of compare(r)) {
      if (r.pairs.length && m.missing) failures.push(`${r.name}: ${m.key} is missing from too many runs`)
      const signed = (v, text) => `${v > 0 ? '+' : ''}${text}`
      const pct = m.change !== null ? signed(m.change, `${Math.round(m.change * 100)}%`) : m.diff !== null ? signed(m.diff, fmt(m.diff, m.unit)) : null
      const change = m.worse ? `**${pct}, worse**` : m.better ? `${pct}, better` : pct === null ? '' : `${pct}, within noise`
      if (m.worse) regressions.push(`${r.name} ${m.key}: ${fmt(m.base, m.unit)} on main, ${fmt(m.head, m.unit)} here`)
      lines.push(`| ${r.name} | ${m.key} | ${fmt(m.base, m.unit)} | ${fmt(m.head, m.unit)} | ${change} | ${m.worsePairs} of ${r.runs - r.replaced} |`)
    }
  }
  lines.push('', 'Change is the median change across pairs.' + (mem.length ? ' retainedMb is what the page’s renderer processes hold after full collections at the end. peakMb is their peak, sampled every 100 ms.' : ''), '')
  if (outlived.length) failures.push(`processes of ${outlived.length} runs were still there after cleanup`)
  if (warmUp.length) lines.push(...warmUp.map((w) => w.replace(/\n/g, ' ')), '')
  if (failures.length) lines.push('Measurement failed:', '', ...failures.map((f) => `- ${f.replace(/\n/g, ' ')}`), '')
  if (failedOnce.length) lines.push('Failed once on this build, then ran:', '', ...failedOnce.map((f) => `- ${f.replace(/\n/g, ' ')}`), '')
  if (regressions.length) lines.push('Worse than main:', '', ...regressions.map((r) => `- ${r}`), '')
  else if (!failures.length) lines.push('Nothing measured is worse than main.')
  const report = lines.join('\n') + '\n'
  console.log(report)
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, report)
  process.exitCode = failures.length || regressions.length ? 1 : 0
} finally {
  stopAll()
}
