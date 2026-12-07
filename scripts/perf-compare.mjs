// Compares the performance corpus between two production builds on one machine, so CI notices
// when a pull request makes the app slower or heavier than main. Each scenario runs once on each
// build. A scenario with a metric that looks worse runs twice more on both builds, and the
// medians decide. Memory is the peak PSS of the page processes during a scenario (Linux only).
//
// Build both with VITE_TEST_HOOKS=1, then:
//   node scripts/perf-compare.mjs <main's dist> <this dist>
//
// PERF_BUDGET_* limits apply to this build only. PERF_ACCEPT=1 reports regressions without
// failing; CI sets it from the `perf-ok` label.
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

// A metric counts as worse when this build's value is over `ratio` times main's and more than
// `floor` above it. Floors keep timer and frame noise from failing the job.
const ms = (key, floor, ratio = 1.25) => ({ key, unit: 'ms', ratio, floor })
const peak = { key: 'peakMb', unit: 'MB', ratio: 1.1, floor: 20 }
const SCENARIOS = [
  { name: 'startup', type: 'startup', metrics: [{ key: 'encodedBytes', unit: 'B', ratio: 1.03, floor: 8192 }, ms('appMs', 60), peak] },
  { name: 'normal Word document', type: 'docx', file: 'normal-document.docx', metrics: [ms('firstPaintMs', 50), ms('fullLayoutMs', 50), ms('medianKeyMs', 1), ms('saveMs', 20), peak] },
  { name: 'long Word document', type: 'docx', metrics: [ms('firstPaintMs', 50), ms('fullLayoutMs', 80), ms('medianKeyMs', 1), ms('pasteMs', 10), ms('saveMs', 20), peak] },
  { name: 'short note', type: 'markdown', file: 'normal-notes.md', metrics: [ms('firstPaintMs', 50), ms('medianKeyMs', 4, 1.5), peak] },
  { name: 'long note', type: 'markdown', metrics: [ms('firstPaintMs', 60), ms('medianKeyMs', 10, 1.5), peak] },
  { name: 'large sheet', type: 'xlsx', metrics: [ms('firstPaintMs', 50), ms('medianKeyMs', 1), ms('saveMs', 30), peak] },
  { name: 'formula workbook', type: 'formula-xlsx', metrics: [ms('firstPaintMs', 50), ms('localEditMedianMs', 2), ms('globalEditMedianMs', 10), ms('saveMs', 20), peak] },
  { name: 'large deck', type: 'pptx', metrics: [ms('firstPaintMs', 50), ms('switchMedianMs', 1), ms('editMedianMs', 1), ms('saveMs', 10), peak] },
  { name: 'long PDF', type: 'pdf', metrics: [ms('firstPaintMs', 50), ms('searchMs', 60), ms('repeatSearchMs', 20), peak] },
  { name: 'PDF export', type: 'pdf-export', metrics: [ms('wordImageHeavy.ms', 60), ms('slidesLarge.ms', 60), ms('imagesBatch12.ms', 40), peak] },
  { name: 'conversion', type: 'convert', metrics: [ms('docxToMd.ms', 40), ms('xlsxToMd.ms', 40), ms('mdToDocx.ms', 40), ms('pdfToDocx.ms', 60), peak] },
]

/** Serves one build with Vite's preview server. */
async function serve(dir, port) {
  const server = spawn(process.execPath, ['node_modules/vite/bin/vite.js', 'preview', '--host', HOST, '--port', String(port), '--strictPort', '--outDir', dir], {
    cwd: root,
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  let log = ''
  server.stdout.on('data', (c) => (log += c))
  server.stderr.on('data', (c) => (log += c))
  let exited = false
  server.once('exit', () => (exited = true))
  const url = `http://${HOST}:${port}/`
  const deadline = Date.now() + 30_000
  for (;;) {
    if (exited) throw new Error(`Vite preview for ${dir} exited; is port ${port} in use?\n${log}`)
    try {
      const response = await fetch(url, { signal: AbortSignal.timeout(1000) })
      await response.body?.cancel()
      if (response.ok) break
    } catch {}
    if (Date.now() > deadline) throw new Error(`Vite preview for ${dir} did not become ready\n${log}`)
    await new Promise((r) => setTimeout(r, 100))
  }
  return { url, stop: () => exited || server.kill('SIGKILL') }
}

/** Runs one scenario against one server and returns its JSON, with the peak page memory added. */
async function bench(url, scenario, isHead) {
  const env = { ...process.env, WRITAN_URL: url, ENGINE: 'chromium' }
  delete env.WRITAN_BROWSER_CDP
  if (!isHead) for (const k of Object.keys(env)) if (k.startsWith('PERF_BUDGET_')) delete env[k]
  const args = ['tests/stress/perf/bench.mjs', `--type=${scenario.type}`]
  if (scenario.file) args.push(fixtures + scenario.file)
  const child = spawn(process.execPath, args, { cwd: root, env, stdio: ['ignore', 'pipe', 'pipe'] })
  let out = ''
  child.stdout.on('data', (c) => (out += c))
  child.stderr.on('data', (c) => (out += c))
  let peakMb = 0
  const sampler = setInterval(() => (peakMb = Math.max(peakMb, pageMemoryMb(child.pid))), 150)
  const [code] = await once(child, 'exit')
  clearInterval(sampler)
  let json = null
  try {
    json = JSON.parse(out.slice(out.indexOf('{'), out.lastIndexOf('}') + 1))
  } catch {}
  if (json && peakMb) json.peakMb = peakMb
  const problem = code || !json ? out.trim().split('\n').slice(-15).join('\n') || `exit ${code}` : json.failures?.length ? json.failures.join('; ') : null
  return { json, problem }
}

const value = (json, key) => {
  const v = key.split('.').reduce((o, k) => o?.[k], json)
  return typeof v === 'number' && Number.isFinite(v) ? v : null
}
const median = (xs) => {
  const s = xs.filter((x) => x !== null).sort((a, b) => a - b)
  return s.length ? s[Math.floor(s.length / 2)] : null
}

function compare(r) {
  return r.metrics.map((m) => {
    const base = median(r.base.map((j) => value(j, m.key)))
    const head = median(r.head.map((j) => value(j, m.key)))
    const worse = base !== null && head !== null && head > base * m.ratio && head - base > m.floor
    const better = base !== null && head !== null && base > head * m.ratio && base - head > m.floor
    return { ...m, base, head, worse, better }
  })
}

const servers = []
try {
  const generated = spawnSync('python3', ['tests/stress/perf/generate.py'], { cwd: root, stdio: 'inherit' })
  if (generated.status) process.exit(generated.status)
  const [main, head] = [await serve(dirs[0], 4181), await serve(dirs[1], 4182)]
  servers.push(main, head)

  // One unmeasured start on each build, so the first measured scenario doesn't pay for cold caches.
  for (const server of [main, head]) await bench(server.url, SCENARIOS[0], false)

  const results = SCENARIOS.map((s) => ({ ...s, base: [], head: [], problem: null, noBaseline: null }))
  // Alternate which build goes first, so neither always gets the warmer machine.
  const round = async (r, headFirst) => {
    for (const isHead of headFirst ? [true, false] : [false, true]) {
      const { json, problem } = await bench(isHead ? head.url : main.url, r, isHead)
      if (isHead) {
        if (problem) r.problem = problem
        if (json) r.head.push(json)
      } else if (json) r.base.push(json)
      else r.noBaseline = problem
    }
  }
  for (const r of results) {
    console.log(`Measuring ${r.name}`)
    await round(r, false)
  }
  for (const r of results.filter((r) => !r.problem && compare(r).some((m) => m.worse))) {
    console.log(`Measuring ${r.name} twice more`)
    await round(r, true)
    await round(r, false)
  }

  const fmt = (v, unit) => (v === null ? 'n/a' : unit === 'B' ? `${Math.round(v / 1024)} KB` : unit === 'MB' ? `${Math.round(v)} MB` : `${Math.round(v * 10) / 10} ms`)
  const lines = ['## Performance against main', '', '| Scenario | Metric | main | this PR | Change |', '| --- | --- | ---: | ---: | --- |']
  const regressions = []
  const failures = []
  for (const r of results) {
    if (r.problem) failures.push(`${r.name}: ${r.problem}`)
    for (const m of compare(r)) {
      const pct = m.base && m.head !== null ? Math.round(((m.head - m.base) / m.base) * 100) : null
      const change = m.worse ? `**${pct}% worse**` : m.better ? `${pct}% better` : pct === null ? '' : `${pct}%, within noise`
      if (m.worse) regressions.push(`${r.name} ${m.key}: ${fmt(m.base, m.unit)} on main, ${fmt(m.head, m.unit)} here`)
      lines.push(`| ${r.name} | ${m.key} | ${fmt(m.base, m.unit)} | ${fmt(m.head, m.unit)} | ${change} |`)
    }
    if (r.noBaseline) lines.push(`| ${r.name} | | main failed | | not compared |`)
  }
  lines.push('')
  if (failures.length) lines.push('This build failed scenarios:', '', ...failures.map((f) => `- ${f.replace(/\n/g, ' ')}`), '')
  if (regressions.length) {
    lines.push('Worse than main:', '', ...regressions.map((r) => `- ${r}`), '')
    lines.push(
      process.env.PERF_ACCEPT === '1'
        ? 'The `perf-ok` label accepts these.'
        : 'Fix these, or ask the maintainer to add the `perf-ok` label if the cost is worth it, then re-run this job.',
    )
  } else if (!failures.length) lines.push('Nothing is worse than main.')
  const report = lines.join('\n') + '\n'
  console.log(report)
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, report)
  process.exitCode = failures.length || (regressions.length && process.env.PERF_ACCEPT !== '1') ? 1 : 0
} finally {
  for (const s of servers) s.stop()
}
