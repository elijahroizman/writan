// How much memory the Office engine holds, and what starting it costs. Opens a long Word
// document and a large sheet, types in each, closes them, waits past the engine's idle shutdown,
// then opens the document again. Prints the page process's memory (PSS, from /proc, so Linux
// only) at each step and the open and typing times, as JSON.
//
// Serve a VITE_TEST_HOOKS build, run tests/stress/perf/generate.py once, then:
//   WRITAN_URL=http://127.0.0.1:4173/ [ENGINE=webkit] node tests/stress/perf/memory.mjs
import { readFileSync, readdirSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { launch, open } from '../ui/harness.mjs'

const root = fileURLToPath(new URL('.', import.meta.url))
const docx = `${root}generated/large-document.docx`
const xlsx = `${root}generated/large-sheet.xlsx`
const IDLE_WAIT_MS = Number(process.env.IDLE_WAIT_MS) || 40_000

const { browser, context, page, logs } = await launch({ tauri: true })
const cdp = process.env.ENGINE === 'webkit' ? null : await context.newCDPSession(page)

/** Every process under the browser's, by pid. */
function descendants(pid) {
  const children = new Map()
  for (const entry of readdirSync('/proc')) {
    if (!/^\d+$/.test(entry)) continue
    try {
      const ppid = Number(readFileSync(`/proc/${entry}/stat`, 'utf8').split(') ')[1].split(' ')[1])
      if (!children.has(ppid)) children.set(ppid, [])
      children.get(ppid).push(Number(entry))
    } catch {}
  }
  const out = []
  const walk = (p) => {
    for (const c of children.get(p) ?? []) {
      out.push(c)
      walk(c)
    }
  }
  walk(pid)
  return out
}

/** PSS in MB of the processes that run the page: Chromium's renderers, or WebKit's web process. */
function pageMemoryMb() {
  let kb = 0
  for (const pid of descendants(process.pid)) {
    let cmd = ''
    try {
      cmd = readFileSync(`/proc/${pid}/cmdline`, 'utf8')
    } catch {
      continue
    }
    if (!/--type=renderer|WebKitWebProcess/.test(cmd)) continue
    try {
      kb += Number(/^Pss:\s+(\d+)/m.exec(readFileSync(`/proc/${pid}/smaps_rollup`, 'utf8'))?.[1] ?? 0)
    } catch {}
  }
  return Math.round(kb / 1024)
}

async function settle() {
  // A full collection, so what's measured is what's still referenced.
  if (cdp) {
    await cdp.send('HeapProfiler.collectGarbage')
    await cdp.send('HeapProfiler.collectGarbage')
  }
  await page.waitForTimeout(1500)
  return pageMemoryMb()
}

async function openDocx() {
  const t = performance.now()
  await open(page, docx)
  await page.waitForFunction(() => window.__docxEditor, null, { timeout: 60000 })
  await page.waitForSelector('.docx-page-content span', { timeout: 60000 })
  const openMs = performance.now() - t
  const keys = await page.evaluate(() => {
    const e = window.__docxEditor
    const runs = []
    for (let i = 0; i < 30; i++) {
      const t = performance.now()
      e.run({ cmd: 'insertText', text: 'x' })
      runs.push(performance.now() - t)
    }
    return runs.sort((a, b) => a - b)
  })
  return { openMs: Math.round(openMs), medianKeyMs: +keys[15].toFixed(2), pages: await page.evaluate(() => window.__docxEditor.state.page.total) }
}

async function openXlsx() {
  const t = performance.now()
  await open(page, xlsx)
  await page.waitForFunction(() => window.__sheets, null, { timeout: 60000 })
  await page.waitForSelector('.sg-cells > *', { timeout: 60000 })
  const openMs = performance.now() - t
  const keys = await page.evaluate(() => {
    const e = window.__sheets
    const st = e.state
    const runs = []
    for (let i = 0; i < 30; i++) {
      const t = performance.now()
      e.run({ cmd: 'input', sheet: st.sheet, row: st.focus[0], col: st.focus[1], text: String(i) })
      runs.push(performance.now() - t)
    }
    return runs.sort((a, b) => a - b)
  })
  return { openMs: Math.round(openMs), medianKeyMs: +keys[15].toFixed(2) }
}

async function closeAll() {
  await page.evaluate(async () => {
    const ws = window.__workspace.useWorkspace
    // Typing made them dirty; mark them clean so closing doesn't ask to save.
    ws.setState({ tabs: ws.getState().tabs.map((t) => ({ ...t, dirty: false })) })
    for (const tab of [...ws.getState().tabs]) await ws.getState().closeTab(tab.id)
  })
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.length === 0)
}

try {
  await page.goto(process.env.WRITAN_URL ?? 'http://127.0.0.1:4173/', { waitUntil: 'domcontentloaded' })
  await page.waitForFunction(() => window.__workspace, null, { timeout: 15000 })
  // A new install warms the engine in the background once the app is idle; let that finish.
  await page.waitForTimeout(8000)
  const launched = await settle()
  const firstDocx = await openDocx()
  const firstXlsx = await openXlsx()
  const withDocs = await settle()
  await closeAll()
  const justClosed = await settle()
  await page.waitForTimeout(IDLE_WAIT_MS)
  const idle = await settle()
  const againDocx = await openDocx()
  const reopened = await settle()
  console.log(
    JSON.stringify(
      {
        engine: process.env.ENGINE ?? 'chromium',
        memoryMb: { launched, withDocs, justClosed, [`idle${Math.round(IDLE_WAIT_MS / 1000)}s`]: idle, reopened },
        docx: { first: firstDocx, afterIdle: againDocx },
        xlsx: firstXlsx,
        errors: logs,
      },
      null,
      2,
    ),
  )
} finally {
  await browser.close()
}
