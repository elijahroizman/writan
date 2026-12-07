// Compares the performance corpus between two production builds on one machine, so CI notices
// when a pull request makes the app slower or heavier than main.
//
// Each scenario runs as pairs: one run on each build, in alternating order so neither build
// always gets the warmer machine. Every scenario gets 2 pairs. One where a metric looks worse in
// either pair gets 4 more. A metric is worse only when it is past its threshold in at least 2 of
// every 3 pairs, so one slow run on a shared machine can't fail the job or hide a regression.
// Memory is the PSS of the page's renderer processes (Linux only): what they still hold after
// full collections at the end of the scenario, and their peak, sampled every 100 ms. The peak
// depends on when the collector runs, so it only catches large spikes.
//
// Build both with VITE_TEST_HOOKS=1, then:
//   node scripts/perf-compare.mjs <main's dist> <this dist>
//
// PERF_BUDGET_* limits apply to this build only.
import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import { appendFileSync, existsSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { pageMemoryMb } from '../tests/stress/perf/pss.mjs'

const root = fileURLToPath(new URL('../', import.meta.url))
const dirs = process.argv.slice(2).map((d) => resolve(d))
if (dirs.length !== 2) throw new Error('Usage: node scripts/perf-compare.mjs <main dist> <this dist>')
for (const d of dirs) if (!existsSync(`${d}/index.html`)) throw new Error(`Missing build: ${d}/index.html`)
const fixtures = `${root}tests/stress/perf/generated/`
const HOST = '127.0.0.1'
const FIRST_PAIRS = 2
const MORE_PAIRS = 4

// In one pair, a metric is worse when this build's value is over `ratio` times main's and more
// than `floor` above it. The floor is the smallest change a person could notice.
const ms = (key, floor, ratio = 1.25) => ({ key, unit: 'ms', ratio, floor })
const mem = [
  { key: 'retainedMb', unit: 'MB', ratio: 1.1, floor: 10 },
  { key: 'peakMb', unit: 'MB', ratio: 1.25, floor: 40 },
]
const SCENARIOS = [
  { name: 'startup', type: 'startup', metrics: [{ key: 'encodedBytes', unit: 'B', ratio: 1.03, floor: 8192 }, ms('appMs', 30), ...mem] },
  { name: 'normal Word document', type: 'docx', file: 'normal-document.docx', metrics: [ms('firstPaintMs', 25), ms('fullLayoutMs', 25), ms('medianKeyMs', 1), ms('saveMs', 10), ...mem] },
  { name: 'long Word document', type: 'docx', metrics: [ms('firstPaintMs', 25), ms('fullLayoutMs', 50), ms('medianKeyMs', 1), ms('pasteMs', 10), ms('saveMs', 15), ...mem] },
  { name: 'short note', type: 'markdown', file: 'normal-notes.md', metrics: [ms('firstPaintMs', 25), ms('medianKeyMs', 4, 1.5), ...mem] },
  { name: 'long note', type: 'markdown', metrics: [ms('firstPaintMs', 40), ms('medianKeyMs', 10, 1.5), ...mem] },
  { name: 'large sheet', type: 'xlsx', metrics: [ms('firstPaintMs', 25), ms('medianKeyMs', 1), ms('saveMs', 20), ...mem] },
  { name: 'formula workbook', type: 'formula-xlsx', metrics: [ms('firstPaintMs', 25), ms('localEditMedianMs', 2), ms('globalEditMedianMs', 8), ms('saveMs', 15), ...mem] },
  { name: 'large deck', type: 'pptx', metrics: [ms('firstPaintMs', 25), ms('switchMedianMs', 1), ms('editMedianMs', 1), ms('saveMs', 8), ...mem] },
  { name: 'long PDF', type: 'pdf', metrics: [ms('firstPaintMs', 30), ms('searchMs', 40), ms('repeatSearchMs', 20), ...mem] },
  { name: 'PDF export', type: 'pdf-export', metrics: [ms('wordImageHeavy.ms', 40), ms('slidesLarge.ms', 40), ms('imagesBatch12.ms', 25), ...mem] },
  { name: 'conversion', type: 'convert', metrics: [ms('docxToMd.ms', 30), ms('xlsxToMd.ms', 30), ms('mdToDocx.ms', 30), ms('pdfToDocx.ms', 40), ...mem] },
]

const children = new Set()
const stopAll = () => {
  for (const c of children) if (c.exitCode === null && c.signalCode === null) c.kill('SIGKILL')
}

/** Serves one build with Vite's preview server, once that server says it is listening. */
async function serve(dir, port) {
  const server = spawn(process.execPath, ['node_modules/vite/bin/vite.js', 'preview', '--host', HOST, '--port', String(port), '--strictPort', '--outDir', dir], {
    cwd: root,
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  children.add(server)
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
  const env = { ...process.env, WRITAN_URL: url, ENGINE: 'chromium', PERF_RETAINED: '1' }
  delete env.WRITAN_BROWSER_CDP
  if (!isHead) for (const k of Object.keys(env)) if (k.startsWith('PERF_BUDGET_')) delete env[k]
  const args = ['tests/stress/perf/bench.mjs', `--type=${scenario.type}`]
  if (scenario.file) args.push(fixtures + scenario.file)
  const child = spawn(process.execPath, args, { cwd: root, env, stdio: ['ignore', 'pipe', 'pipe'] })
  children.add(child)
  let out = ''
  let err = ''
  child.stdout.on('data', (c) => (out += c))
  child.stderr.on('data', (c) => (err += c))
  let peakMb = 0
  const sampler = setInterval(() => (peakMb = Math.max(peakMb, pageMemoryMb(child.pid))), 100)
  // 'close' waits for the pipes too, so the output is complete.
  const [code, signal] = await once(child, 'close')
  clearInterval(sampler)
  children.delete(child)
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

/** Per metric: the medians, and in how many complete pairs this build was past the threshold. */
function compare(r) {
  return r.metrics.map((m) => {
    const pairs = r.pairs.map(([b, h]) => [value(b, m.key), value(h, m.key)]).filter(([b, h]) => b !== null && h !== null)
    const worsePairs = pairs.filter(([b, h]) => h > b * m.ratio && h - b > m.floor).length
    const betterPairs = pairs.filter(([b, h]) => b > h * m.ratio && b - h > m.floor).length
    const base = median(pairs.map(([b]) => b))
    const head = median(pairs.map(([, h]) => h))
    const enough = pairs.length > 0 && pairs.length * 3 >= r.pairs.length * 2
    return { ...m, base, head, pairs: pairs.length, missing: !enough, worse: enough && worsePairs * 3 >= pairs.length * 2, suspect: worsePairs > 0, better: enough && betterPairs * 3 >= pairs.length * 2 }
  })
}

process.on('exit', stopAll)
try {
  const generated = spawnSync('python3', ['tests/stress/perf/generate.py'], { cwd: root, stdio: 'inherit' })
  if (generated.status !== 0) throw new Error(`Generating the corpus failed (${generated.signal ?? `exit ${generated.status}`})`)
  const mainUrl = await serve(dirs[0], 4181)
  const headUrl = await serve(dirs[1], 4182)
  // One unmeasured start on each build, so the first scenario doesn't pay for cold caches.
  for (const url of [mainUrl, headUrl]) await bench(url, SCENARIOS[0], false)

  const results = SCENARIOS.map((s) => ({ ...s, pairs: [], problems: [], baseProblems: [], runs: 0 }))
  const pair = async (r) => {
    const headFirst = r.runs++ % 2 === 1
    const got = {}
    for (const isHead of headFirst ? [true, false] : [false, true]) {
      const { json, problem } = await bench(isHead ? headUrl : mainUrl, r, isHead)
      if (problem) (isHead ? r.problems : r.baseProblems).push(problem)
      got[isHead ? 'head' : 'base'] = json
    }
    if (got.base && got.head) r.pairs.push([got.base, got.head])
  }
  for (const r of results) {
    console.log(`Measuring ${r.name}`)
    for (let i = 0; i < FIRST_PAIRS; i++) await pair(r)
  }
  for (const r of results.filter((r) => !r.problems.length && compare(r).some((m) => m.suspect))) {
    console.log(`Measuring ${r.name} ${MORE_PAIRS} more times`)
    for (let i = 0; i < MORE_PAIRS; i++) await pair(r)
  }

  const fmt = (v, unit) => (v === null ? 'n/a' : unit === 'B' ? `${Math.round(v / 1024)} KB` : unit === 'MB' ? `${Math.round(v)} MB` : `${Math.round(v * 10) / 10} ms`)
  const lines = ['## Performance against main', '', '| Scenario | Metric | main | this PR | Change | Runs |', '| --- | --- | ---: | ---: | --- | ---: |']
  const regressions = []
  const failures = []
  const notCompared = []
  for (const r of results) {
    if (r.problems.length) failures.push(`${r.name}: ${r.problems[0]}`)
    // A scenario this pull request adds can't run on main's build.
    else if (!r.pairs.length) notCompared.push(`${r.name}: main's build failed every run: ${r.baseProblems[0]}`)
    for (const m of compare(r)) {
      if (r.pairs.length && m.missing) failures.push(`${r.name}: ${m.key} is missing from too many runs`)
      const pct = m.base && m.head !== null ? Math.round(((m.head - m.base) / m.base) * 100) : null
      const change = m.worse ? `**${pct}% worse**` : m.better ? `${pct}% better` : pct === null ? '' : `${pct}%, within noise`
      if (m.worse) regressions.push(`${r.name} ${m.key}: ${fmt(m.base, m.unit)} on main, ${fmt(m.head, m.unit)} here`)
      lines.push(`| ${r.name} | ${m.key} | ${fmt(m.base, m.unit)} | ${fmt(m.head, m.unit)} | ${change} | ${m.pairs} |`)
    }
  }
  lines.push('', 'retainedMb is what the page’s renderer processes hold after full collections at the end. peakMb is their peak, sampled every 100 ms.', '')
  if (notCompared.length === results.length) failures.push('main’s build failed every scenario')
  if (notCompared.length) lines.push('Not compared:', '', ...notCompared.map((f) => `- ${f.replace(/\n/g, ' ')}`), '')
  if (failures.length) lines.push('Measurement failed:', '', ...failures.map((f) => `- ${f.replace(/\n/g, ' ')}`), '')
  if (regressions.length) lines.push('Worse than main:', '', ...regressions.map((r) => `- ${r}`), '')
  else if (!failures.length) lines.push('Nothing measured is worse than main.')
  const report = lines.join('\n') + '\n'
  console.log(report)
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, report)
  process.exitCode = failures.length || regressions.length ? 1 : 0
} finally {
  stopAll()
}
