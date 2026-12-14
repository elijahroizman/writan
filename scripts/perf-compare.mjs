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
import {
  FIRST_PAIRS,
  MORE_PAIRS,
  PEAK_MEM_METRIC,
  RETAINED_MEM_METRIC,
  createResults,
  formatReport,
  msMetric,
  runPairedScenarios,
} from './perf-compare-lib.mjs'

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
const ms = (key, floor, ratio = 1.25) => msMetric(key, floor, ratio, webkit)
const mem = linux && !webkit ? [RETAINED_MEM_METRIC, PEAK_MEM_METRIC] : []
// --mobile compares two build:mobile outputs. Desktop bundles have no phone UI.
// --ios uses two build:ios bundles and the native message boundary. SwiftUI runs on-device only.
const SCENARIOS = ios ? [
  { name: 'iOS Word canvas', type: 'ios', metrics: [ms('appMs', 30), ms('openMs', 25), ms('medianKeyMs', 1), ms('p95KeyMs', 2), ms('scrollMs', 34), ms('saveMs', 15), ms('exportMs', 40), ...mem] },
] : mobile ? [
  { name: 'iPhone library and Word', type: 'mobile', metrics: [ms('appMs', 30), ms('appearanceMs', 30), ms('openMs', 25), ms('medianKeyMs', 1), ms('p95KeyMs', 2), ms('scrollMs', 34), ms('saveMs', 15), ms('exportMs', 40), ...mem] },
] : [
  { name: 'startup', type: 'startup', metrics: [{ key: 'encodedBytes', unit: 'B', ratio: 1.03, floor: 8192 }, ms('appMs', 30), ...mem] },
  { name: 'normal Word document', type: 'docx', file: 'normal-document.docx', metrics: [ms('firstPaintMs', 25), ms('fullLayoutMs', 25), ms('medianKeyMs', 1), ms('scrollMs', 34, 1.5), ms('saveMs', 10), ...mem] },
  { name: 'Word document with equations', type: 'docx', file: 'equations-document.docx', metrics: [ms('firstPaintMs', 25), ms('fullLayoutMs', 25), ms('medianKeyMs', 1), ms('scrollMs', 34, 1.5), ms('saveMs', 10), ...mem] },
  { name: 'long Word document', type: 'docx', metrics: [ms('firstPaintMs', 25), ms('fullLayoutMs', 50), ms('medianKeyMs', 1), ms('pasteMs', 10), ms('scrollMs', 34, 1.5), ms('saveMs', 15), ...mem] },
  { name: 'short note', type: 'markdown', file: 'normal-notes.md', metrics: [ms('firstPaintMs', 25), ms('medianKeyMs', 4, 1.5), ...mem] },
  { name: 'note with equations', type: 'markdown', file: 'equations-notes.md', metrics: [ms('firstPaintMs', 25), ms('mathPaintMs', 25), ms('medianKeyMs', 4, 1.5), ...mem] },
  { name: 'long note', type: 'markdown', metrics: [ms('firstPaintMs', 40), ms('medianKeyMs', 10, 1.5), ...mem] },
  { name: 'large sheet', type: 'xlsx', metrics: [ms('firstPaintMs', 25), ms('medianKeyMs', 1), ms('saveMs', 20), ...mem] },
  { name: 'formula workbook', type: 'formula-xlsx', metrics: [ms('firstPaintMs', 25), ms('localEditMedianMs', 2), ms('globalEditMedianMs', 8), ms('saveMs', 15), ...mem] },
  { name: 'large deck', type: 'pptx', metrics: [ms('firstPaintMs', 25), ms('switchMedianMs', 1), ms('editMedianMs', 1), ms('saveMs', 8), ...mem] },
  // In WebKit a search races the text the viewer reads in the background, so its time varies up
  // to 5 times between runs of one build.
  { name: 'long PDF', type: 'pdf', metrics: [ms('firstPaintMs', 30), ...(webkit ? [] : [ms('searchMs', 40), ms('repeatSearchMs', 20)]), ...mem] },
  { name: 'normal PDF, selecting text', type: 'pdf-select', file: 'normal-paper.pdf', metrics: [ms('firstPaintMs', 30), ms('textMs', 30), ms('scrollMs', 34, 1.5), ms('selectMs', 40), ...mem] },
  { name: 'PDF export', type: 'pdf-export', metrics: [ms('wordImageHeavy.ms', 40), ms('slidesLarge.ms', 40), ms('imagesBatch12.ms', 25), ...mem] },
  { name: 'conversion', type: 'convert', metrics: [ms('docxToMd.ms', 30), ms('xlsxToMd.ms', 30), ms('mdToDocx.ms', 30), ms('pdfToDocx.ms', 40), ...mem] },
  { name: 'TIFF and metafile pictures', type: 'media-pictures', metrics: [ms('docxPicturesMs', 30), ms('pptxPicturesMs', 30), ...mem] },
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

process.on('exit', stopAll)
try {
  if (!mobile) {
    const generated = spawnSync('python3', ['tests/stress/perf/generate.py'], { cwd: root, stdio: 'inherit' })
    if (generated.status !== 0) throw new Error(`Generating the corpus failed (${generated.signal ?? `exit ${generated.status}`})`)
  }
  const mainUrl = await serve(dirs[0], 4181)
  const headUrl = await serve(dirs[1], 4182)
  const results = createResults(SCENARIOS)
  const { warmUp } = await runPairedScenarios({
    results,
    firstPairs: FIRST_PAIRS,
    morePairs: MORE_PAIRS,
    allowed,
    trackWarmUpFailure: webkit,
    measureRun: (scenario, isHead, { warmUp: isWarmUp }) =>
      bench(isHead ? headUrl : mainUrl, scenario, !isWarmUp && isHead),
  })
  const extraFailures = outlived.length ? [`processes of ${outlived.length} runs were still there after cleanup`] : []
  const { report, ok } = formatReport({
    heading: `Performance against main, ${engine} on ${os}`,
    results,
    allowed,
    note: mem.length
      ? 'retainedMb is what the page’s renderer processes hold after full collections at the end. peakMb is their peak, sampled every 100 ms.'
      : '',
    warmUp,
    extraFailures,
  })
  console.log(report)
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, report)
  process.exitCode = ok ? 0 : 1
} finally {
  stopAll()
}
