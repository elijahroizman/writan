// Runs the fixed performance corpus against the production build. Chromium is the default;
// `node scripts/perf.mjs --webkit` uses WebKit when its Playwright runtime is installed.
// Use `--suite=core|extended|all|<comma-list>` (or positional suite names) to select suites,
// `--summary` for a compact scoreboard table, `--out=<path>` to save structured JSON, or
// `--desktop` to run packaged Tauri startup + native Rust batch benchmarks.
import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import { existsSync, writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../', import.meta.url))
const args = process.argv.slice(2)

if (args.includes('--desktop')) {
  const forwarded = args.filter((a) => a !== '--desktop')
  const res = spawnSync(process.execPath, ['scripts/perf-desktop.mjs', ...forwarded], { cwd: root, stdio: 'inherit' })
  process.exit(res.status ?? 1)
}

const CORE_SUITES = ['startup', 'docx', 'xlsx', 'formula-xlsx', 'model-xlsx', 'pptx', 'pdf', 'pdf-select']
const EXTENDED_SUITES = ['markdown', 'pdf-export', 'convert', 'media-pictures']
const ALL_SUITES = [...CORE_SUITES, ...EXTENDED_SUITES]

const host = '127.0.0.1'
const port = Number(process.env.WRITAN_PORT) || 4173
const url = `http://${host}:${port}/`
const engine = args.includes('--webkit') ? 'webkit' : 'chromium'
const showSummary = args.includes('--summary')
const outArg = args.find((a) => a.startsWith('--out='))?.slice(6)
const suiteArg = args.find((a) => a.startsWith('--suite='))?.slice(8)
const positional = args.filter((a) => !a.startsWith('--'))

function resolveSuites() {
  if (positional.length) return positional
  if (!suiteArg || suiteArg === 'all') return ALL_SUITES
  if (suiteArg === 'core') return CORE_SUITES
  if (suiteArg === 'extended') return EXTENDED_SUITES
  return suiteArg.split(',').map((s) => s.trim()).filter(Boolean)
}

if (!existsSync(new URL('../dist/index.html', import.meta.url))) {
  throw new Error('Missing build. Run VITE_TEST_HOOKS=1 npm run build first.')
}
const generated = spawnSync('python3', ['tests/stress/perf/generate.py'], { cwd: root, stdio: 'inherit' })
if (generated.status) process.exit(generated.status)

const server = spawn(process.execPath, ['node_modules/vite/bin/vite.js', 'preview', '--host', host, '--port', String(port), '--strictPort'], {
  cwd: root,
  stdio: ['ignore', 'pipe', 'pipe'],
})
const stop = () => {
  if (!server.killed) server.kill('SIGKILL')
}
process.on('exit', stop)
// Measure only our own preview: wait until this Vite says it's listening. With --strictPort it
// exits instead when the port is taken, and another checkout's server there would answer too.
let log = ''
await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error('Vite preview did not start')), 30_000)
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
    reject(new Error(`Vite preview exited (${code}); is port ${port} in use? Set WRITAN_PORT to another port.\n${log}`))
  })
})

function fmt(n) {
  return typeof n === 'number' && Number.isFinite(n) ? `${Math.round(n * 10) / 10} ms` : '—'
}

function printSummary(results) {
  console.log('\n| Suite | Primary Metric | Main-Thread Long Tasks (count / total / max) | rAF Max Gap |')
  console.log('| --- | --- | --- | --- |')
  for (const r of results) {
    const mt = r.mainThread?.total
    const lt = !mt ? '—' : mt.longTaskSupported ? `${mt.longTaskCount} / ${fmt(mt.longTaskTotalMs)} / ${fmt(mt.longTaskMaxMs)}` : 'n/a (unsupported)'
    const raf = mt ? fmt(mt.rafMaxGapMs) : '—'
    let primary = ''
    if (r.type === 'startup') primary = `app ${fmt(r.appMs)}, ${Math.round(r.encodedBytes / 1024)} KB`
    else if (r.type === 'docx') primary = `paint ${fmt(r.firstPaintMs)}, key p50/p99 ${fmt(r.medianKeyMs)}/${fmt(r.p99KeyMs)}, paste ${fmt(r.pasteMs)}, save ${fmt(r.saveMs)}`
    else if (r.type === 'xlsx') primary = `paint ${fmt(r.firstPaintMs)}, key p50/p99 ${fmt(r.medianKeyMs)}/${fmt(r.p99KeyMs)}, save ${fmt(r.saveMs)}`
    else if (r.type === 'formula-xlsx') primary = `paint ${fmt(r.firstPaintMs)}, cascade ${fmt(r.globalEditMedianMs)} (max ${fmt(r.globalEditMaxMs)}), save ${fmt(r.saveMs)}`
    else if (r.type === 'model-xlsx') primary = `paint ${fmt(r.firstPaintMs)}, edit note/input/data ${fmt(r.unrelatedEditMedianMs)}/${fmt(r.inputEditMedianMs)}/${fmt(r.dataEditMedianMs)}, save ${fmt(r.saveMs)}`
    else if (r.type === 'pptx') primary = `paint ${fmt(r.firstPaintMs)}, switch ${fmt(r.switchMedianMs)}, save ${fmt(r.saveMs)}`
    else if (r.type === 'pdf') primary = `paint ${fmt(r.firstPaintMs)}, search ${fmt(r.searchMs)}, repeat ${fmt(r.repeatSearchMs)}`
    else if (r.type === 'markdown') primary = `paint ${fmt(r.firstPaintMs)}, key p50/p99 ${fmt(r.medianKeyMs)}/${fmt(r.p99KeyMs)}, scroll p99 ${fmt(r.scrollP99Ms)}`
    else if (r.type === 'pdf-export') primary = `word ${fmt(r.wordImageHeavy?.ms)}, slides ${fmt(r.slidesLarge?.ms)}, 12 imgs ${fmt(r.imagesBatch12?.ms)}`
    else if (r.type === 'convert') primary = `docx->md ${fmt(r.docxToMd?.ms)}, xlsx->md ${fmt(r.xlsxToMd?.ms)}, md->docx ${fmt(r.mdToDocx?.ms)}, pdf->docx ${fmt(r.pdfToDocx?.ms)}`
    else if (r.type === 'media-pictures') primary = `docx ${fmt(r.docxPicturesMs)}, pptx ${fmt(r.pptxPicturesMs)}`
    console.log(`| ${r.type} | ${primary} | ${lt} | ${raf} |`)
  }
}

try {
  const deadline = Date.now() + 30_000
  for (;;) {
    try {
      const response = await fetch(url, { signal: AbortSignal.timeout(1000) })
      await response.body?.cancel()
      if (response.ok) break
    } catch {}
    if (Date.now() > deadline) throw new Error('Vite preview did not become ready')
    await new Promise((r) => setTimeout(r, 100))
  }
  const scripts = resolveSuites()
  const results = []
  let failed = 0
  for (const type of scripts) {
    const child = spawn(process.execPath, ['tests/stress/perf/bench.mjs', `--type=${type}`], {
      cwd: root,
      env: { ...process.env, WRITAN_URL: url, ENGINE: engine },
      stdio: ['ignore', 'pipe', 'inherit'],
    })
    let stdout = ''
    child.stdout.on('data', (chunk) => {
      stdout += chunk
      process.stdout.write(chunk)
    })
    const [code] = await once(child, 'exit')
    if (code) failed++
    try {
      results.push(JSON.parse(stdout))
    } catch {}
  }
  if (outArg) {
    writeFileSync(outArg, JSON.stringify({ engine, timestamp: new Date().toISOString(), suites: results }, null, 2) + '\n')
  }
  if (showSummary) printSummary(results)
  process.exitCode = failed ? 1 : 0
} finally {
  stop()
}
