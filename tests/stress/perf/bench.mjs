// Scripted performance measurements for the fixed corpus. The runner (scripts/perf.mjs) owns
// the preview server; this file is written so its JSON can also feed a comparison harness.
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import JSZip from 'jszip'
import { launch, open } from '../ui/harness.mjs'
import { pageMemoryMb } from './pss.mjs'

const root = fileURLToPath(new URL('.', import.meta.url))
const type = process.argv.find((a) => a.startsWith('--type='))?.slice(7) ?? 'docx'
const warm = process.argv.includes('--warm')
const target = process.argv.slice(2).find((a) => !a.startsWith('--'))
const failures = []
const budget = (name, value, env) => {
  const limit = Number(process.env[env])
  if (limit && value > limit) failures.push(`${name} ${Math.round(value)}ms over ${limit}ms`)
}

// Unlike the synchronous engine command, time real input through the DOM update and caret layout.
async function wordTyping(page, text) {
  await page.evaluate(() => {
    let start
    window.keySamples = []
    document.addEventListener('beforeinput', () => { start = performance.now() }, true)
    new MutationObserver(() => {
      if (start == null) return
      document.querySelector('.wp-caret')?.getBoundingClientRect()
      window.keySamples.push(performance.now() - start)
      start = null
    }).observe(document.querySelector('.docx-viewport'), { childList: true, characterData: true, subtree: true })
  })
  await page.keyboard.type(text, { delay: 26 })
  const keys = await page.evaluate(() => window.keySamples.sort((a,b) => a-b))
  if (keys.length < 32) throw Error('Too few Word updates to measure typing')
  return keys
}

function installPerfProbe() {
  const longTasks = []
  const rafGaps = []
  let longTaskSupported = false
  let lastRaf = performance.now()
  let rafId = 0

  const supportedTypes = typeof PerformanceObserver !== 'undefined' && Array.isArray(PerformanceObserver.supportedEntryTypes)
    ? PerformanceObserver.supportedEntryTypes
    : []
  if (supportedTypes.includes('longtask')) {
    try {
      const observer = new PerformanceObserver((list) => {
        for (const entry of list.getEntries()) {
          longTasks.push({ start: entry.startTime, duration: entry.duration })
        }
      })
      observer.observe({ type: 'longtask', buffered: true })
      longTaskSupported = true
    } catch {
      longTaskSupported = false
    }
  }

  const tick = (now) => {
    const gap = now - lastRaf
    if (gap > 0) rafGaps.push({ at: now, gap })
    lastRaf = now
    rafId = requestAnimationFrame(tick)
  }
  rafId = requestAnimationFrame(tick)

  const round1 = (n) => Math.round(n * 10) / 10
  const flush = () =>
    new Promise((resolve) => {
      setTimeout(() => {
        requestAnimationFrame(() => requestAnimationFrame(resolve))
      }, 0)
    })

  let markAt = performance.now()

  window.__perfProbe = {
    reset() {
      longTasks.length = 0
      rafGaps.length = 0
      lastRaf = performance.now()
      markAt = lastRaf
    },
    async finish() {
      await flush()
      const tasks = longTasks.filter((t) => t.start + t.duration >= markAt)
      const gaps = rafGaps.filter((g) => g.at >= markAt)
      let totalMs = 0
      let pastMs = 0
      let maxMs = 0
      for (const t of tasks) {
        totalMs += t.duration
        pastMs += t.duration - 50
        if (t.duration > maxMs) maxMs = t.duration
      }
      let rafMaxGapMs = 0
      for (const g of gaps) {
        if (g.gap > rafMaxGapMs) rafMaxGapMs = g.gap
      }
      return {
        longTaskCount: longTaskSupported ? tasks.length : null,
        longTaskTotalMs: longTaskSupported ? round1(totalMs) : null,
        longTaskMaxMs: longTaskSupported ? round1(maxMs) : null,
        // Tasks under 50 ms aren't reported, so one going from 49 to 51 ms adds 51 to the figures
        // above. These count only the time past 50 ms, so it adds 1.
        longTaskTotalPast50Ms: longTaskSupported ? round1(pastMs) : null,
        longTaskMaxPast50Ms: longTaskSupported ? round1(Math.max(0, maxMs - 50)) : null,
        rafMaxGapMs: round1(rafMaxGapMs),
        longTaskSupported,
      }
    },
    async measure(fn) {
      this.reset()
      const t0 = performance.now()
      const result = await fn()
      const ms = performance.now() - t0
      const mainThread = await this.finish()
      return { ms, result, mainThread }
    },
    stop() {
      cancelAnimationFrame(rafId)
    },
  }
}

function summarizeMainThread(phases) {
  const round1 = (n) => Math.round(n * 10) / 10
  let longTaskCount = 0
  let longTaskTotalMs = 0
  let longTaskMaxMs = 0
  let longTaskTotalPast50Ms = 0
  let longTaskMaxPast50Ms = 0
  let rafMaxGapMs = 0
  let longTaskSupported = false
  for (const p of Object.values(phases)) {
    if (!p) continue
    longTaskCount += p.longTaskCount ?? 0
    longTaskTotalMs += p.longTaskTotalMs ?? 0
    if ((p.longTaskMaxMs ?? 0) > longTaskMaxMs) longTaskMaxMs = p.longTaskMaxMs
    longTaskTotalPast50Ms += p.longTaskTotalPast50Ms ?? 0
    longTaskMaxPast50Ms = Math.max(longTaskMaxPast50Ms, p.longTaskMaxPast50Ms ?? 0)
    if ((p.rafMaxGapMs ?? 0) > rafMaxGapMs) rafMaxGapMs = p.rafMaxGapMs
    if (p.longTaskSupported) longTaskSupported = true
  }
  return {
    ...phases,
    total: {
      longTaskCount: longTaskSupported ? longTaskCount : null,
      longTaskTotalMs: longTaskSupported ? round1(longTaskTotalMs) : null,
      longTaskMaxMs: longTaskSupported ? round1(longTaskMaxMs) : null,
      longTaskTotalPast50Ms: longTaskSupported ? round1(longTaskTotalPast50Ms) : null,
      longTaskMaxPast50Ms: longTaskSupported ? round1(longTaskMaxPast50Ms) : null,
      rafMaxGapMs: round1(rafMaxGapMs),
      longTaskSupported,
    },
  }
}

const middle = (xs) => [...xs].sort((a, b) => a - b)[xs.length >> 1]
/**
 * How long keys took, given in the order they were typed. The first is on its own: the browser
 * compiles the code that typing runs then, which takes from 2 to 8 ms in the same build. With 30
 * keys it was nearly always the slowest, so it was the p99.
 */
const keyTimes = ([firstKeyMs, ...later]) => {
  later.sort((a, b) => a - b)
  return { medianKeyMs: middle(later), p90KeyMs: later[Math.floor(later.length * 0.9)], firstKeyMs }
}
const resetProbe = (page) => page.evaluate(() => window.__perfProbe?.reset())
const finishProbe = (page) => page.evaluate(() => window.__perfProbe?.finish())
/**
 * Notes, inside the page, when a Word document is first on screen. Laying out the rest starts a few
 * frames later and holds Playwright's own checks up, so those saw some first paints only after it.
 */
const watchWordPaint = (page) =>
  page.evaluate(() => {
    const paint = (window.__wordPaint = { from: performance.now(), ms: null })
    const shown = new MessageChannel()
    shown.port1.onmessage = () => { paint.ms = performance.now() - paint.from }
    const added = new MutationObserver(() => {
      if (!document.querySelector('.docx-page-content span')) return
      added.disconnect()
      requestAnimationFrame(() => shown.port2.postMessage(0))
    })
    added.observe(document, { childList: true, subtree: true })
  })
const wordPaintMs = async (page) => {
  await page.waitForFunction(() => window.__wordPaint.ms !== null, null, { timeout: 30000 })
  return page.evaluate(() => window.__wordPaint.ms)
}
/**
 * Counts requests the PDF worker hasn't answered, and notes when it last answered one, and the most
 * thumbnails it drew while a page on screen waited to be.
 */
const watchPdfWorker = (page) =>
  page.evaluate(() => {
    // Each request's priority (src/editors/pdf/engine/protocol.ts), and the thumbnails drawn when it was sent.
    const pending = new Map()
    let answeredAt = 0
    let thumbnails = 0
    let thumbnailsFirst = 0
    const post = Worker.prototype.postMessage
    Worker.prototype.postMessage = function (msg, ...rest) {
      if (msg && typeof msg === 'object' && typeof msg.method === 'string') {
        pending.set(msg.id, { drawing: msg.method === 'render' ? msg.priority : null, before: thumbnails })
        if (!this.__perfWatched) {
          this.__perfWatched = true
          this.addEventListener('message', (e) => {
            const request = pending.get(e.data?.id)
            if (!request) return
            pending.delete(e.data.id)
            answeredAt = performance.now()
            if (request.drawing === null) return
            if (request.drawing >= 50) thumbnails++
            else if (request.drawing < 20) thumbnailsFirst = Math.max(thumbnailsFirst, thumbnails - request.before)
          })
        }
      }
      if (msg && typeof msg === 'object' && 'cancel' in msg) pending.delete(msg.cancel)
      return post.call(this, msg, ...rest)
    }
    window.__pdfWorker = { answeredAt: () => answeredAt, idle: () => !pending.size && performance.now() - answeredAt > 200, thumbnailsFirst: () => thumbnailsFirst }
  })
const pdfWorkerIdle = (page) => page.waitForFunction(() => window.__pdfWorker.idle(), null, { timeout: 30000 })

// The startup budget is for a session whose files are all Markdown: it must not load the Office
// engine. (A new install with no files at all warms it, expecting an Office file first.)
// `startup-multi-recent` seeds multiple recent Office formats so CI catches warming more than
// the single most recent format.
const init =
  type === 'startup'
    ? () => {
        localStorage.setItem('workspace.engineTiming', '1')
        localStorage.setItem('workspace.recents', JSON.stringify([{ path: '/notes/Ideas.md', kind: 'md', openedAt: Date.now() }]))
        // Home can be visible before its font arrives. Track the last layout of the first
        // New button, whose width follows its label, without forcing a layout to read it.
        const mounted = new MutationObserver(() => {
          const button = document.querySelector('.home-new-btn')
          if (!button) return
          mounted.disconnect()
          new ResizeObserver(() => { window.__homeLayoutMs = performance.now() }).observe(button)
        })
        mounted.observe(document, { childList: true, subtree: true })
      }
    : type === 'startup-multi-recent'
      ? () => {
          localStorage.setItem('workspace.engineTiming', '1')
          localStorage.setItem(
            'workspace.recents',
            JSON.stringify([
              { path: '/docs/Report.docx', kind: 'docx', openedAt: Date.now() },
              { path: '/sheets/Budget.xlsx', kind: 'xlsx', openedAt: Date.now() - 60_000 },
              { path: '/decks/Review.pptx', kind: 'pptx', openedAt: Date.now() - 120_000 },
              { path: '/notes/Ideas.md', kind: 'md', openedAt: Date.now() - 180_000 },
            ]),
          )
          const mounted = new MutationObserver(() => {
            const button = document.querySelector('.home-new-btn')
            if (!button) return
            mounted.disconnect()
            new ResizeObserver(() => { window.__homeLayoutMs = performance.now() }).observe(button)
          })
          mounted.observe(document, { childList: true, subtree: true })
        }
      : type === 'pdf-recovery'
        ? () => {
            localStorage.setItem('workspace.engineTiming', '1')
            localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } }))
          }
        : type === 'docx-comments' || type === 'docx-annotated' || type === 'docx-revisions'
          ? () => {
              localStorage.setItem('workspace.engineTiming', '1')
              localStorage.setItem('workspace.authorName', 'Bench')
            }
          : () => localStorage.setItem('workspace.engineTiming', '1')
const { browser, page, logs } = await launch({ tauri: true, init })
// With no recent files the app warms up Word's engine once it's idle, about when a scenario starts.
// Whether that landed inside the measurement varied from run to run, so these start with a note
// as the only recent file, which warms nothing. `startup-multi-recent` measures the warm-up.
if (!type.startsWith('startup') && type !== 'welcome') {
  await page.addInitScript(() => {
    if (!localStorage.getItem('workspace.recents')) localStorage.setItem('workspace.recents', JSON.stringify([{ path: '/notes/Ideas.md', kind: 'md', openedAt: Date.now() }]))
  })
}
if (type === 'restored-commands') {
  await page.addInitScript((paths) => {
    localStorage.setItem('workspace.session', JSON.stringify({ paths, active: paths[1] }))
  }, ['normal-notes.md', 'normal-document.docx', 'normal-paper.pdf'].map((file) => `${root}generated/${file}`))
}
if (type === 'folder-sidebar') {
  // A normal folder of 100 files, some in folders, and one of 5,000.
  await page.addInitScript(() => {
    const saved = { root: '/normal', visible: true, expanded: ['/normal/Reports'], recent: [] }
    localStorage.getItem('workspace.folder') || localStorage.setItem('workspace.folder', JSON.stringify(saved))
    const files = (dir, n) => Array.from({ length: n }, (_, i) => ({ name: `Report ${String(i + 1).padStart(5, '0')}.md`, path: `${dir}/Report ${String(i + 1).padStart(5, '0')}.md`, isDir: false }))
    const folders = {
      '/normal': [...['Archive', 'Reports'].map((name) => ({ name, path: `/normal/${name}`, isDir: true })), ...files('/normal', 60)],
      '/normal/Archive': files('/normal/Archive', 20),
      '/normal/Reports': files('/normal/Reports', 20),
      '/big': files('/big', 5000),
    }
    const invoke = window.__TAURI_INTERNALS__.invoke
    window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => (cmd === 'list_dir' ? structuredClone(folders[args.path]) : invoke(cmd, args, opts))
  })
}
await page.addInitScript(installPerfProbe)
if (type === 'welcome' || type === 'join') {
  // The shell can be visible for several frames before a dialog accepts keyboard input.
  await page.addInitScript((welcome) => {
    if (welcome) localStorage.setItem('workspace.setupDone', 'pending')
    let start = welcome ? 0 : null
    if (!welcome) document.addEventListener('click', () => { start = performance.now() }, { capture: true, once: true })
    document.addEventListener('focusin', (event) => {
      if (start === null || !event.target.matches(welcome ? '.welcome-go' : '.share-join input')) return
      window.__dialogFocusMs = performance.now() - start
      start = null
    })
  }, type === 'welcome')
}
page.on('crash', () => console.error('The page crashed.'))
const infos = []
page.on('console', (m) => {
  if (m.type() === 'info' && m.text().startsWith('[engine]')) infos.push(m.text())
})

try {
  const t0 = performance.now()
  await page.goto(process.env.WRITAN_URL ?? 'http://localhost:4173/', { waitUntil: 'domcontentloaded' })
  await page.waitForSelector('.app', { timeout: 15000 })
  const appMs = performance.now() - t0
  await page.waitForFunction(() => window.__workspace, null, { timeout: 15000 })

  if (type === 'welcome' || type === 'join') {
    // The first launch happens once. Joining is timed over five launches, each once startup is
    // done, since one click could land in the middle of it.
    const focus = []
    for (let k = 0; k < (type === 'join' ? 5 : 1); k++) {
      if (k) {
        await page.reload()
        await page.waitForFunction(() => window.__workspace, null, { timeout: 15000 })
      }
      if (type === 'join') {
        await page.waitForLoadState('networkidle')
        await page.evaluate(() => new Promise((r) => requestIdleCallback(r, { timeout: 5000 })))
        await page.getByRole('button', { name: 'Join a shared document…' }).click()
      }
      await page.waitForFunction(() => window.__dialogFocusMs !== undefined)
      focus.push(await page.evaluate(() => window.__dialogFocusMs))
    }
    const focusMs = middle(focus)
    console.log(JSON.stringify({ type, appMs, focusMs, errors: logs }))
  } else if (type === 'docx-pdf' || type === 'docx-pdf-repeat') {
    const file = target ?? `${root}generated/large-document.docx`
    await open(page, file)
    await page.waitForSelector('.docx-page-content span', { timeout: 30000 })
    await page.waitForFunction(() => !window.__docxEditor.progressive)
    await page.locator('.wp-input').focus()
    await page.keyboard.type('Unsaved draft ')
    const stats = await page.evaluate(async (repeat) => {
      const { convert, PdfEngine, pdfText } = await window.__loadPdfOcrTestApi()
      const ws = window.__workspace.useWorkspace.getState()
      const tab = ws.tabs.find((t) => t.id === ws.activeId)
      // An empty ArrayBuffer is the desktop command's reply for a missing font.
      let fontCalls = 0
      if (repeat) {
        const bridge = window.__TAURI_INTERNALS__
        const invoke = bridge.invoke
        bridge.invoke = async (cmd, ...args) => {
          if (cmd !== 'system_font') return invoke(cmd, ...args)
          fontCalls++
          return new ArrayBuffer(0)
        }
        await convert.tabToPdf(tab)
        if (!fontCalls) throw Error('The first export did not request any installed fonts')
        fontCalls = 0
      }
      const phase = await window.__perfProbe.measure(() => convert.tabToPdf(tab))
      const reader = await PdfEngine.create()
      try {
        const { pages } = await reader.call('open', [phase.result.slice().buffer, ''])
        const first = pages[0]
        const glyphs = await reader.call('glyphs', [first.key])
        const text = pdfText.textOf(pdfText.buildPageText(glyphs, [], first.width, first.height))
        if (pages.length !== window.__docxEditor.sizes.length || !text.includes('Unsaved draft')) throw Error('Missing PDF pages or unsaved edit')
      } finally {
        reader.destroy()
      }
      return { fontCalls, exportMs: phase.ms, outputBytes: phase.result.length, mainThread: phase.mainThread }
    }, type === 'docx-pdf-repeat')
    console.log(JSON.stringify({ type, file, appMs, ...stats, mainThread: summarizeMainThread({ export: stats.mainThread }), errors: logs, failures }, null, 2))
  } else if (type === 'docx-table') {
    const file = target ?? `${root}generated/table-report.docx`
    await open(page, file)
    await page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.progressive)
    const stats = await page.evaluate(() => {
      const editor = window.__docxEditor
      const focus = () => JSON.parse(editor.doc.selection()).focus[0].join('.')
      editor.run({ cmd: 'move', to: 'docStart', extend: false })
      const start = performance.now()
      for (let i = 0; i < 40; i++) editor.run({ cmd: 'tab', shift: false })
      const tabMs = performance.now() - start
      if (focus() !== '0.10.0.0') throw Error('Tab did not reach the eleventh row')
      editor.run({ cmd: 'move', to: 'docStart', extend: false })
      const split = performance.now()
      for (let i = 0; i < 8; i++) editor.run({ cmd: 'enter' })
      const enterMs = performance.now() - split
      if (focus() !== '0.0.0.8') throw Error('Enter did not split the first cell')
      return { tabMs, enterMs }
    })
    console.log(JSON.stringify({ type, file, appMs, ...stats, errors: logs, failures }))
  } else if (type === 'docx-table-style') {
    // On its own, as the code it loads on demand would count as memory the typing above holds.
    const file = target ?? `${root}generated/table-report.docx`
    await open(page, file)
    await page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.progressive)
    await page.evaluate(() => window.__docxEditor.run({ cmd: 'move', to: 'docStart', extend: false }))
    // The table put in another style, and back. Main can't before this is in.
    const tableStyleMs = await page.evaluate(async () => {
      const editor = window.__docxEditor
      if (typeof editor.doc.tableStyles !== 'function') return null
      await editor.loadCommands()
      const times = []
      for (let i = 0; i < 5; i++) {
        const start = performance.now()
        editor.run({ cmd: 'tableLook', style: 'GridTable4-Accent1' })
        times.push(performance.now() - start)
        if (editor.state.table.style !== 'GridTable4-Accent1') throw Error('The table is not in the style')
        editor.run({ cmd: 'undo' })
        await new Promise((r) => requestAnimationFrame(() => setTimeout(r)))
      }
      return times.sort((a, b) => a - b)[2]
    })
    console.log(JSON.stringify({ type, file, appMs, tableStyleMs, errors: logs, failures }))
  } else if (type === 'docx-paragraphs') {
    // Paragraph formatting with the inspector showing it: caret moves across paragraphs, then
    // indents and line spacing over the whole document, each drawn and undone.
    const file = target ?? `${root}generated/normal-document.docx`
    await open(page, file)
    await page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.progressive, null, { timeout: 30000 })
    await page.waitForSelector('.docx-page-content span', { timeout: 30000 })
    await resetProbe(page)
    const stats = await page.evaluate(async () => {
      const editor = window.__docxEditor
      const frame = () => new Promise((r) => requestAnimationFrame(() => setTimeout(r)))
      const timed = async (cmds) => {
        const start = performance.now()
        for (const cmd of cmds) editor.run(cmd)
        const ms = performance.now() - start
        await frame()
        return ms
      }
      const median = (a) => a.sort((x, y) => x - y)[a.length >> 1]
      editor.run({ cmd: 'move', to: 'docStart', extend: false })
      const moves = []
      for (let i = 0; i < 30; i++) moves.push(await timed(Array(10).fill({ cmd: 'move', to: 'down', extend: false })))
      editor.run({ cmd: 'selectAll' })
      const revision = editor.revision
      const formats = []
      const undos = []
      for (let i = 0; i < 8; i++) {
        formats.push(await timed([{ cmd: 'indent', delta: 1 }, { cmd: 'lineSpacing', value: 1.5 }]))
        undos.push(await timed([{ cmd: 'undo' }, { cmd: 'undo' }]))
      }
      if (editor.revision === revision) throw Error('Paragraph formatting changed nothing')
      return { tenMovesMs: median(moves), formatAllMs: median(formats), undoAllMs: median(undos) }
    })
    const mainThread = summarizeMainThread({ total: await finishProbe(page) })
    // A border, shading and a tab stop on every paragraph, and undone. Main can't before this is in.
    const borderAllMs = await page.evaluate(async () => {
      const editor = window.__docxEditor
      if (typeof editor.doc.paraFormat !== 'function') return null
      await editor.loadCommands()
      const times = []
      for (let i = 0; i < 5; i++) {
        const start = performance.now()
        editor.run({ cmd: 'paraFormat', set: { shading: 'DDEBF7', borders: [{ side: 'left', line: 'single', size: 8, color: 'auto' }], tabs: [{ at: 2880, kind: 'left', leader: 'none' }] } })
        editor.doc.paraFormat()
        times.push(performance.now() - start)
        if (JSON.parse(editor.doc.paraFormat()).shading !== 'DDEBF7') throw Error('The paragraphs did not change')
        editor.run({ cmd: 'undo' })
        await new Promise((r) => requestAnimationFrame(() => setTimeout(r)))
      }
      return times.sort((x, y) => x - y)[2]
    })
    console.log(JSON.stringify({ type, file, appMs, ...stats, borderAllMs, mainThread, errors: logs, failures }, null, 2))
  } else if (type === 'docx-agent') {
    // An AI agent working in a shared document the person also types in: its changes as the
    // relay sends them, applied to the person's copy, which keeps them to undo.
    const file = target ?? `${root}generated/normal-document.docx`
    await open(page, file)
    await page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.progressive)
    const stats = await page.evaluate(async () => {
      const editor = window.__docxEditor
      const { doc } = editor
      // The agent's changes, made here as its copy would, then taken back.
      const ops = []
      let seq = 0
      doc.collabStart('agent')
      const words = 'The agent wrote this sentence to see how long a paragraph takes to arrive.'
      for (let i = 0; i < 300; i++) {
        editor.run({ cmd: 'insertParagraphs', container: [], index: 1 + i, like: [0], paras: [{ text: `${i} ${words}` }] })
        for (let op = doc.collabTake(); op; op = doc.collabTake()) {
          const change = JSON.stringify({ ...JSON.parse(op), seq: ++seq, client: 'agent' })
          ops.push(change)
          doc.collabReceive(change)
        }
      }
      if (ops.length < 300) throw Error('The agent made too few changes')
      while (editor.run({ cmd: 'undo' }) === true);
      doc.collabStop()
      doc.collabStart('person')
      doc.collabWatch?.('agent')
      const length = () => JSON.parse(doc.paragraphs()).length
      const before = length()
      const times = []
      const phase = await window.__perfProbe.measure(() => {
        for (const op of ops) {
          const start = performance.now()
          doc.collabReceive(op)
          editor.refresh()
          times.push(performance.now() - start)
        }
      })
      if (length() < before + 300) throw Error('The agent’s changes did not apply')
      // What undoing them all takes; main has none of this to compare with before it's in.
      let undoMs = null
      if (doc.collabUndo) {
        await editor.loadCommands?.()
        const start = performance.now()
        const [changed] = doc.collabUndo('agent', 0, false)
        editor.refresh()
        undoMs = performance.now() - start
        if (!changed || length() !== before) throw Error('The agent’s changes were not undone')
      }
      times.sort((a, b) => a - b)
      return { receiveMs: phase.ms, receiveMedianMs: times[times.length >> 1], receiveP90Ms: times[Math.floor(times.length * 0.9)], undoMs, mainThread: phase.mainThread }
    })
    const { mainThread, ...rest } = stats
    console.log(JSON.stringify({ type, file, appMs, ...rest, mainThread: summarizeMainThread({ receive: mainThread }), errors: logs, failures }, null, 2))
  } else if (type === 'docx-clauses') {
    // A clause put in at the top of a numbered contract, which renumbers the other 400 paragraphs,
    // and taken out again. Then Update fields, where the build has it (printed, not compared).
    const file = target ?? `${root}generated/numbered-contract.docx`
    await open(page, file)
    await page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.progressive, null, { timeout: 30000 })
    await page.waitForSelector('.docx-page-content span', { timeout: 30000 })
    await resetProbe(page)
    const stats = await page.evaluate(async () => {
      const editor = window.__docxEditor
      const runs = []
      for (let i = 0; i < 15; i++) {
        editor.run({ cmd: 'select', anchor: [[0], 5], focus: [[0], 5] })
        const start = performance.now()
        editor.run({ cmd: 'enter' })
        editor.run({ cmd: 'undo' })
        runs.push(performance.now() - start)
        await new Promise((r) => requestAnimationFrame(() => setTimeout(r)))
      }
      runs.sort((a, b) => a - b)
      let updateFieldsMs = null
      try {
        await editor.loadCommands()
        const start = performance.now()
        editor.run({ cmd: 'updateFields' })
        updateFieldsMs = performance.now() - start
      } catch {
        // An older build.
      }
      return { renumberMedianMs: runs[runs.length >> 1], updateFieldsMs }
    })
    const mainThread = summarizeMainThread({ total: await finishProbe(page) })
    // Its list numbered another way, and back. Main can't before this is in.
    const relistMs = await page.evaluate(async () => {
      const editor = window.__docxEditor
      if (typeof editor.doc.listLook !== 'function') return null
      await editor.loadCommands()
      const times = []
      for (let i = 0; i < 5; i++) {
        editor.run({ cmd: 'select', anchor: [[0], 0], focus: [[0], 0] })
        const start = performance.now()
        editor.run({ cmd: 'saveList', draft: { levels: [{ format: 'upperRoman', text: '%1)' }] } })
        times.push(performance.now() - start)
        if (JSON.parse(editor.doc.listLook()).levels[0].text !== '%1)') throw Error('The list did not change')
        editor.run({ cmd: 'undo' })
        await new Promise((r) => requestAnimationFrame(() => setTimeout(r)))
      }
      return times.sort((a, b) => a - b)[2]
    })
    console.log(JSON.stringify({ type, file, appMs, ...stats, relistMs, mainThread, errors: logs, failures }, null, 2))
  } else if (type === 'docx-guest') {
    // A guest typing in a shared document, with the relay some way off: how fast what's typed
    // gets to it, and what each key costs here. RTT_MS is the round trip.
    const file = target ?? `${root}generated/normal-document.docx`
    await open(page, file)
    await page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.progressive)
    const stats = await page.evaluate(async (rtt) => {
      const editor = window.__docxEditor
      const { doc } = editor
      const line = 'Most learners live within a ten minute walk.'
      const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
      doc.collabStart('guest')
      let seq = 0
      let relayMs = 0
      const times = []
      // The page sends what the engine has after each edit and each arrival (session.ts).
      const flush = () => {
        for (let op = doc.collabTake(); op; op = doc.collabTake()) {
          const change = JSON.parse(op)
          setTimeout(() => {
            relayMs = performance.now()
            const sent = JSON.stringify({ ...change, seq: ++seq, client: 'guest' })
            setTimeout(() => {
              doc.collabReceive(sent)
              editor.refresh()
              flush()
            }, rtt / 2)
          }, rtt / 2)
        }
      }
      editor.run({ cmd: 'move', to: 'docStart', extend: false })
      let start = 0
      const phase = await window.__perfProbe.measure(async () => {
        start = performance.now()
        for (const [i, c] of [...line].entries()) {
          await sleep(start + (i * 1000) / 15 - performance.now())
          const at = performance.now()
          editor.run({ cmd: 'insertText', text: c })
          flush()
          times.push(performance.now() - at)
        }
        while (doc.collabPending()) await sleep(5)
      })
      if (!JSON.parse(doc.paragraphs()).some((p) => JSON.stringify(p).includes(line))) throw Error('The typing is not in the document')
      const arriveMs = relayMs - start
      times.sort((a, b) => a - b)
      return { rtt, arriveMs, charsPerSecond: (line.length * 1000) / arriveMs, changes: seq, keyMedianMs: times[times.length >> 1], keyMaxMs: times.at(-1), mainThread: phase.mainThread }
    }, Number(process.env.RTT_MS) || 200)
    const { mainThread, ...rest } = stats
    console.log(JSON.stringify({ type, file, appMs, ...rest, mainThread: summarizeMainThread({ typing: mainThread }), errors: logs, failures }, null, 2))
  } else if (type === 'docx-return') {
    // A guest who kept typing without a connection comes back: what they typed goes past all that someone else
    // wrote meanwhile.
    const file = target ?? `${root}generated/normal-document.docx`
    await open(page, file)
    await page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.progressive)
    const stats = await page.evaluate(async () => {
      const editor = window.__docxEditor
      const { doc } = editor
      const typed = (words) => [...words].forEach((c) => {
        editor.run({ cmd: 'insertText', text: c })
        doc.collabStage()
      })
      const says = (words) => doc.paragraphs().includes(words)
      const theirs = 'Someone else went on with the summary while the guest was in a tunnel. '.repeat(4)
      const mine = 'The guest wrote all of this on a train that had no connection at the time. '.repeat(6)
      // Someone else's typing, made here as their copy would, then taken back.
      const ops = []
      doc.collabStart('other')
      editor.run({ cmd: 'move', to: 'docEnd', extend: false })
      for (const c of theirs) {
        editor.run({ cmd: 'insertText', text: c })
        const change = JSON.stringify({ ...JSON.parse(doc.collabTake()), seq: ops.length + 1, client: 'other' })
        ops.push(change)
        doc.collabReceive(change)
      }
      while (editor.run({ cmd: 'undo' }) === true);
      doc.collabStop()
      if (says(theirs.trim())) throw Error('Their typing is still there')
      doc.collabStart('guest')
      editor.run({ cmd: 'move', to: 'docStart', extend: false })
      typed(mine)
      const phase = await window.__perfProbe.measure(() => {
        // As the page does with what's in the relay's welcome (session.ts).
        if (doc.collabReceiveAll) doc.collabReceiveAll(ops.join('\x1e'))
        else for (const op of ops) doc.collabReceive(op)
        editor.refresh()
      })
      if (!says(theirs.trim()) || !says(mine.trim())) throw Error('Not everything typed is there')
      return { returnMs: phase.ms, mainThread: phase.mainThread }
    })
    const { mainThread, ...rest } = stats
    console.log(JSON.stringify({ type, file, appMs, ...rest, mainThread: summarizeMainThread({ total: mainThread }), errors: logs, failures }, null, 2))
  } else if (type === 'docx-frames') {
    // How far apart the frames are while a page is drawn again and again: typing, moving the caret and
    // scrolling, one step each frame.
    const file = target ?? `${root}generated/normal-document.docx`
    await open(page, file)
    await page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.progressive)
    await page.waitForSelector('.docx-page-content span', { timeout: 30000 })
    await page.waitForTimeout(1000)
    await resetProbe(page)
    const stats = await page.evaluate(async () => {
      const editor = window.__docxEditor
      const scroller = document.querySelector('.docx-viewport')
      const frame = () => new Promise((r) => requestAnimationFrame(r))
      const frames = async (n, step) => {
        const start = await frame()
        let end = start
        for (let i = 0; i < n; i++) {
          step(i)
          end = await frame()
        }
        return (end - start) / n
      }
      const middle = (a) => a.sort((x, y) => x - y)[a.length >> 1]
      const runs = { type: [], caret: [], scroll: [] }
      for (let round = 0; round < 3; round++) {
        editor.run({ cmd: 'move', to: 'docStart', extend: false })
        scroller.scrollTop = 0
        await frames(5, () => {})
        runs.type.push(await frames(15, (i) => editor.run({ cmd: 'insertText', text: 'abcde '[i % 6] })))
        runs.caret.push(await frames(15, () => editor.run({ cmd: 'move', to: 'right', extend: false })))
        runs.scroll.push(await frames(15, () => { scroller.scrollTop += 40 }))
        if (scroller.scrollTop < 600) throw Error('The document did not scroll')
      }
      return { typeFrameMs: middle(runs.type), caretFrameMs: middle(runs.caret), scrollFrameMs: middle(runs.scroll) }
    })
    const mainThread = summarizeMainThread({ total: await finishProbe(page) })
    console.log(JSON.stringify({ type, file, appMs, ...stats, mainThread, errors: logs, failures }, null, 2))
  } else if (type === 'docx-styles') {
    // Putting a paragraph in a style, and changing the style most of the document is in, which lays
    // all of it out again.
    const file = target ?? `${root}generated/normal-document.docx`
    await open(page, file)
    await page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.progressive)
    await page.waitForSelector('.docx-page-content span', { timeout: 30000 })
    await page.waitForTimeout(1000)
    await resetProbe(page)
    const stats = await page.evaluate(async () => {
      const editor = window.__docxEditor
      await editor.loadCommands?.()
      const frame = () => new Promise((r) => requestAnimationFrame(r))
      const middle = async (n, step) => {
        const times = []
        for (let i = 0; i < n; i++) {
          const start = performance.now()
          step(i)
          times.push(performance.now() - start)
          await frame()
        }
        return times.sort((a, b) => a - b)[n >> 1]
      }
      editor.run({ cmd: 'move', to: 'docStart', extend: false })
      // The first use of a built-in style adds it.
      for (const id of ['Heading2', 'Quote']) editor.run({ cmd: 'style', id })
      const applyMs = await middle(30, (i) => editor.run({ cmd: 'style', id: ['Heading2', 'Quote'][i % 2] }))
      // Main can't change a style before this is in. A few times, so its memory can still be compared.
      const changes = typeof editor.doc.styleInfo === 'function'
      const changeMs = changes ? await middle(5, (i) => editor.run({ cmd: 'saveStyle', draft: { id: 'Normal', look: { size: 20 + (i % 3) } } })) : null
      if (changes && JSON.parse(editor.doc.styleInfo('{"id":"Normal"}')).look.size !== 21) throw Error('The style did not change')
      return { applyMs, changeMs }
    })
    const mainThread = summarizeMainThread({ total: await finishProbe(page) })
    console.log(JSON.stringify({ type, file, appMs, ...stats, mainThread, errors: logs, failures }, null, 2))
  } else if (type === 'docx-columns') {
    // A document in two columns of text, of one width or two: opening it, typing at the top of the
    // first column and of a second one, and moving the caret up and down across where one column
    // ends. `caretX` is where the click went: right of 420 is the
    // second column.
    const file = target ?? `${root}generated/columns-document.docx`
    await resetProbe(page)
    await watchWordPaint(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .docx-page-content span', { timeout: 30000 })
    await page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.progressive, null, { timeout: 30000 })
    const fullLayoutMs = performance.now() - tOpen
    const firstPaintMs = await wordPaintMs(page)
    const openMT = await finishProbe(page)
    const stats = await page.evaluate(async () => {
      const e = window.__docxEditor
      const probe = window.__perfProbe
      const nextTick = () => new Promise((r) => setTimeout(r, 0))
      const typing = () =>
        probe.measure(async () => {
          const runs = []
          for (let i = 0; i < 30; i++) {
            const t = performance.now()
            e.run({ cmd: 'insertText', text: 'x' })
            runs.push(performance.now() - t)
            await nextTick()
          }
          return runs.sort((a, b) => a - b)
        })
      e.run({ cmd: 'move', to: 'docStart', extend: false })
      const first = await typing()
      // The second column of the second page, a little below its top (A4, one-inch margins).
      e.run({ cmd: 'click', page: 1, x: 560, y: 130, extend: false, count: 1 })
      const caret = JSON.parse(e.doc.selection()).focus[0].join('.')
      const caretX = Math.round(e.overlay.caret?.[1] ?? -1)
      const second = await typing()
      const movesPhase = await probe.measure(async () => {
        const runs = []
        for (const to of [...Array(20).fill('up'), ...Array(20).fill('down')]) {
          const t = performance.now()
          e.run({ cmd: 'move', to, extend: false })
          runs.push(performance.now() - t)
          await nextTick()
        }
        return runs.sort((a, b) => a - b)
      })
      const median = (runs) => runs[Math.floor(runs.length / 2)]
      return {
        pages: e.state.page.total,
        caret,
        caretX,
        firstColumnKeyMs: median(first.result),
        secondColumnKeyMs: median(second.result),
        keyP95Ms: [...first.result, ...second.result].sort((a, b) => a - b)[57],
        caretMoveMedianMs: median(movesPhase.result),
        phases: { firstColumn: first.mainThread, secondColumn: second.mainThread, moves: movesPhase.mainThread },
      }
    })
    const { phases, ...rest } = stats
    if (rest.caret.startsWith('0.') || rest.caret === '0') failures.push(`the click in the second column put the caret at ${rest.caret}`)
    const mainThread = summarizeMainThread({ open: openMT, ...phases })
    console.log(JSON.stringify({ type, file, appMs, firstPaintMs, fullLayoutMs, ...rest, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'docx-drawings') {
    // A document with text boxes that have gradients and shadows: opening it, typing in a box, and
    // moving one. (A build that can't edit boxes types in the text under them instead, which says
    // nothing about typing in a box: it answers no key times, and `inBox` is null.)
    const file = target ?? `${root}generated/drawings-document.docx`
    await resetProbe(page)
    await watchWordPaint(page)
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .docx-page-content span', { timeout: 30000 })
    await page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.progressive, null, { timeout: 30000 })
    const firstPaintMs = await wordPaintMs(page)
    const openMT = await finishProbe(page)
    const words = page.getByText('Note 1:').first()
    await words.waitFor()
    const at = await words.boundingBox()
    await page.mouse.click(at.x + 4, at.y + at.height / 2)
    const text = 'Typed in the box while it is measured. '
    const keys = await wordTyping(page, text)
    const inBox = await page.evaluate(() => window.__docxEditor.state.textBox ?? null)
    if (inBox === false) failures.push('the click didn’t go in the box')
    const moves = await page.evaluate(async () => {
      const e = window.__docxEditor
      if (e.state.textBox === undefined) return null
      e.run({ cmd: 'leaveTextBox' })
      const runs = []
      for (let i = 0; i < 10; i++) {
        const [n, x, y, w, h] = e.overlay.drawing
        const t = performance.now()
        e.run({ cmd: 'placeDrawing', page: n, x: x - 5, y: y + 4, w, h })
        runs.push(performance.now() - t)
        await new Promise((r) => setTimeout(r, 0))
      }
      return runs.sort((a, b) => a - b)[5]
    })
    const mainThread = summarizeMainThread({ open: openMT })
    console.log(JSON.stringify({ type, file, appMs, firstPaintMs, boxKeyMs: inBox === null ? null : keys[Math.floor(keys.length / 2)], boxKeyP95Ms: inBox === null ? null : keys[Math.floor(keys.length * 0.95)], moveMs: moves, inBox, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'docx-typing') {
    await open(page, target ?? `${root}generated/table-document.docx`)
    const content = page.locator('.docx-page-content').first()
    await content.getByText('Quarterly budget').waitFor()
    await page.locator('.wp-input').focus()
    const text = 'Report for the finance committee: '
    const keys = await wordTyping(page, text)
    const drawn = await content.textContent()
    if (!drawn.includes(text + 'Quarterly budget') || !drawn.includes('Project 20')) throw Error('Missing edited heading or table')
    console.log(JSON.stringify({ type, medianKeyMs: keys[Math.floor(keys.length / 2)], p95KeyMs: keys[Math.floor(keys.length * 0.95)], errors: logs }))
  } else if (type === 'docx-server') {
    // Types in a normal Word file from a server, with pauses long enough for the edits to be kept
    // on this computer in between (src/lib/serverEdits.ts), as they are while someone works.
    const id = 's123456789'
    const path = `remote:${id}:/home/eli/report.docx`
    await page.evaluate(({ id, path, file }) => {
      const real = window.__TAURI_INTERNALS__.invoke
      const keys = new Map()
      window.__serverPerf = { writes: 0, bytes: 0 }
      const put = IDBObjectStore.prototype.put
      IDBObjectStore.prototype.put = function (row, ...rest) {
        const size = (row.op?.length ?? 0) + (row.delta?.length ?? 0)
        if (size) {
          window.__serverPerf.writes++
          window.__serverPerf.bytes += size
        }
        return put.call(this, row, ...rest)
      }
      window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
        if (cmd === 'unsaved_key_new') {
          const key = crypto.getRandomValues(new Uint8Array(32))
          const name = Array.from(key.subarray(0, 16), (b) => b.toString(16).padStart(2, '0')).join('')
          keys.set(name, key)
          return new Uint8Array([...new TextEncoder().encode(name), ...key]).buffer
        }
        if (cmd === 'unsaved_key') return keys.get(args.id).buffer
        if (cmd === 'unsaved_hold') return true
        if (cmd.startsWith('unsaved_')) return null
        if (cmd === 'remote_status') return { name: 'laptop', allFolders: true, folders: [], machines: [{ id, name: 'bbb', kind: 'ssh' }] }
        if (args?.path === path && cmd === 'read_file') return (await fetch(window.__fake.fsUrl(file))).arrayBuffer()
        if (args?.path === path && cmd === 'path_info') return { exists: true, isDir: false, size: 1, modifiedMs: 1 }
        return real(cmd, args, opts)
      }
    }, { id, path, file: target ?? `${root}generated/normal-document.docx` })
    await page.evaluate((p) => window.__workspace.useWorkspace.getState().openPaths([p]), path)
    await page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.progressive, null, { timeout: 30000 })
    await page.locator('.wp-input').focus()
    await resetProbe(page)
    const keys = []
    for (let round = 1; round <= 5; round++) {
      keys.push(...(await wordTyping(page, `Round ${round} of typing for the committee: `)))
      await page.waitForFunction((n) => window.__serverPerf.writes >= n, round, { timeout: 15000 })
    }
    const mainThread = summarizeMainThread({ typing: await finishProbe(page) })
    const kept = await page.evaluate(() => window.__serverPerf)
    keys.sort((a, b) => a - b)
    console.log(JSON.stringify({ type, medianKeyMs: keys[Math.floor(keys.length / 2)], p95KeyMs: keys[Math.floor(keys.length * 0.95)], keptBytes: kept.bytes, mainThread, errors: logs }))
  } else if (type === 'docx-large-table') {
    // Opens a 1,000-row x 6-column multi-page Word table, types inside a cell and in the heading
    // above the table, scrolls through the table pages, and saves.
    const file = target ?? `${root}generated/large-table-document.docx`
    if (warm) await page.waitForTimeout(3000)
    await resetProbe(page)
    await watchWordPaint(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForFunction(() => window.__docxEditor, null, { timeout: 30000 })
    const readyMs = performance.now() - tOpen
    await page.waitForSelector('.docx-page-content span', { timeout: 30000 })
    await page.waitForFunction(() => !window.__docxEditor?.progressive, null, { timeout: 30000 })
    const fullLayoutMs = performance.now() - tOpen
    const firstPaintMs = await wordPaintMs(page)
    const openMT = await finishProbe(page)
    const stats = await page.evaluate(async () => {
      const e = window.__docxEditor
      const probe = window.__perfProbe
      const nextTick = () => new Promise((r) => setTimeout(r, 0))

      // Type inside a cell of the multi-page table.
      e.run({ cmd: 'select', anchor: [[1, 5, 1, 0], 0], focus: [[1, 5, 1, 0], 0] })
      const cellTypingPhase = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 25; i++) {
          const t = performance.now()
          e.run({ cmd: 'insertText', text: 'a' })
          runs.push(performance.now() - t)
          await nextTick()
        }
        return runs.sort((a, b) => a - b)
      })
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
      const firstPageText = document.querySelector('.view[data-active="true"] .docx-page-content')?.textContent ?? ''
      if (!firstPageText.includes('aaaaaaaaaaaaaaaaaaaaaaaaa')) throw Error('Missing typed text inside table cell')

      // Type in the heading paragraph above the large table.
      e.run({ cmd: 'select', anchor: [[0], 0], focus: [[0], 0] })
      const headingTypingPhase = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 15; i++) {
          const t = performance.now()
          e.run({ cmd: 'insertText', text: 'b' })
          runs.push(performance.now() - t)
          await nextTick()
        }
        return runs.sort((a, b) => a - b)
      })

      // Scroll halfway and near the end of the multi-page table and wait for visible text.
      const scroller = document.querySelector('.view[data-active="true"] .docx-viewport')
      const scrollPhase = await probe.measure(async () => {
        if (!scroller) return null
        const waitVisibleDrawn = async () => {
          const view = scroller.getBoundingClientRect()
          const drawn = () =>
            [...scroller.querySelectorAll('.docx-page')].some((p) => {
              const r = p.getBoundingClientRect()
              return r.bottom > view.top && r.top < view.bottom && p.querySelector('.docx-page-content span')
            })
          const deadline = performance.now() + 5000
          while (!drawn() && performance.now() < deadline) await new Promise((r) => requestAnimationFrame(r))
          return drawn()
        }
        const t = performance.now()
        scroller.scrollTop = scroller.scrollHeight * 0.5
        if (!(await waitVisibleDrawn())) return null
        scroller.scrollTop = scroller.scrollHeight * 0.9
        if (!(await waitVisibleDrawn())) return null
        return performance.now() - t
      })

      const savePhase = await probe.measure(() => e.save())
      const cellRuns = cellTypingPhase.result
      const headRuns = headingTypingPhase.result
      return {
        pages: e.state.page.total,
        cellKeyMedianMs: cellRuns[Math.floor(cellRuns.length / 2)],
        cellKeyP95Ms: cellRuns[Math.min(cellRuns.length - 1, Math.floor(cellRuns.length * 0.95))],
        headingKeyMedianMs: headRuns[Math.floor(headRuns.length / 2)],
        scrollMs: scrollPhase.result,
        saveMs: savePhase.ms,
        savedBytes: savePhase.result.byteLength,
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
        phases: {
          cellTyping: cellTypingPhase.mainThread,
          headingTyping: headingTypingPhase.mainThread,
          scroll: scrollPhase.mainThread,
          save: savePhase.mainThread,
        },
      }
    })
    if (stats.scrollMs == null) failures.push('the large table document did not scroll or draw visible pages')
    const { phases, ...rest } = stats
    const mainThread = summarizeMainThread({ open: openMT, ...phases })
    console.log(JSON.stringify({ type, file, warm, appMs, readyMs, firstPaintMs, fullLayoutMs, ...rest, mainThread, engineLog: infos.slice(-8), errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'docx-comments') {
    // Opens a 40-page Word document with 300 threads (400 comments total), measures comment load,
    // typing + incremental anchor relocation across unrelated and commented paragraphs, and saving
    // after adding threads, replies, and deleting a thread.
    const file = target ?? `${root}generated/comments-document.docx`
    if (warm) await page.waitForTimeout(3000)
    await resetProbe(page)
    await watchWordPaint(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForFunction(() => window.__docxEditor, null, { timeout: 30000 })
    await page.waitForSelector('.docx-page-content span', { timeout: 30000 })
    await page.waitForFunction(
      () =>
        !window.__docxEditor?.progressive &&
        document.querySelectorAll('.view[data-active="true"] .comment').length >= 300 &&
        (window.__docxEditor.overlay.marks ?? []).some((m) => m[5] === 'comments'),
      null,
      { timeout: 60000 },
    )
    const commentsReadyMs = performance.now() - tOpen
    const firstPaintMs = await wordPaintMs(page)
    const openMT = await finishProbe(page)

    // Typing burst in paragraph 0 (uncommented), followed by relocate cycles across unrelated and
    // commented paragraphs (including one lost comment to exercise lost-anchor relocation).
    const editStats = await page.evaluate(async () => {
      const e = window.__docxEditor
      const probe = window.__perfProbe
      const nextTick = () => new Promise((r) => setTimeout(r, 0))
      const waitMs = (ms) => new Promise((r) => setTimeout(r, ms))
      const firstMarkX = () => (e.overlay.marks ?? []).find((m) => m[5] === 'comments' && m[6] === '0')?.[1] ?? null

      e.run({ cmd: 'select', anchor: [[0], 0], focus: [[0], 0] })
      const typingPhase = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 30; i++) {
          const t = performance.now()
          e.run({ cmd: 'insertText', text: 'x' })
          runs.push(performance.now() - t)
          await nextTick()
        }
        return runs
      })

      // Wait for the debounce relocate from typing in the unrelated paragraph, then edit inside a
      // commented paragraph before its comment and time until its highlight shifts.
      const relocatePhase = await probe.measure(async () => {
        await waitMs(360)
        // Also edit unrelated paragraph again and let relocate fire.
        e.run({ cmd: 'insertText', text: 'y' })
        await waitMs(360)
        // Edit inside paragraph 1 before its comment and wait for mark 0 to shift right.
        const beforeX = firstMarkX()
        e.run({ cmd: 'select', anchor: [[1], 0], focus: [[1], 0] })
        const tShift = performance.now()
        e.run({ cmd: 'insertText', text: 'Prefix shift ' })
        const deadline = tShift + 10000
        while (performance.now() < deadline) {
          const afterX = firstMarkX()
          if (beforeX != null && afterX != null && afterX > beforeX + 5) break
          await new Promise((r) => requestAnimationFrame(r))
        }
        const shiftMs = performance.now() - tShift
        if (beforeX == null || !(firstMarkX() > beforeX + 5)) throw Error('Comment highlight did not relocate after editing commented paragraph')
        return shiftMs
      })

      return {
        keyRuns: typingPhase.result,
        relocateMs: relocatePhase.result,
        typingMT: typingPhase.mainThread,
        relocateMT: relocatePhase.mainThread,
      }
    })

    // Perform real comment mutations (delete 1 thread, add 5 replies, add 1 new thread) so save
    // exercises removeMarkers, placeThread, placeReply, and commentsIds/commentsExtensible cleanup.
    await page.locator('.view[data-active="true"] .comment').first().getByRole('button', { name: 'Delete thread' }).click()
    await page.waitForFunction(() => document.querySelectorAll('.view[data-active="true"] .comment').length === 299, null, { timeout: 15000 })
    for (let i = 0; i < 5; i++) {
      const card = page.locator('.view[data-active="true"] .comment').nth(i * 5)
      await card.click()
      await card.getByPlaceholder('Reply').fill(`Perf reply ${i + 1}`)
      await card.getByRole('button', { name: 'Reply', exact: true }).click()
    }
    await page.evaluate(() => {
      const e = window.__docxEditor
      e.run({ cmd: 'select', anchor: [[0], 0], focus: [[0], 8] })
    })
    await page.getByRole('button', { name: /Add comment/ }).click()
    await page.getByPlaceholder('Add a comment').fill('Perf new comment')
    await page.getByRole('button', { name: 'Comment', exact: true }).click()
    await page.waitForFunction(() => document.querySelectorAll('.view[data-active="true"] .comment').length === 300, null, { timeout: 15000 })

    const saveStats = await page.evaluate(async () => {
      const ws = window.__workspace.useWorkspace.getState()
      const save = () => window.__workspace.getEditor(ws.activeId).getBytes()
      // The first 10 or so saves are slower, and the slower a build draws, the more draft backups it has already
      // made by now. Save a few times untimed, so every build is timed at the same point.
      for (let i = 0; i < 20; i++) await save()
      const phases = []
      for (let i = 0; i < 5; i++) phases.push(await window.__perfProbe.measure(save))
      const phase = phases.sort((x, y) => x.ms - y.ms)[2]
      const bytes = phase.result
      if (!bytes?.length || bytes[0] !== 0x50 || bytes[1] !== 0x4b) throw Error('Commented Word save did not return a valid ZIP')
      return {
        saveMs: phase.ms,
        savedBytes: bytes.byteLength,
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
        saveMT: phase.mainThread,
      }
    })

    const { typingMT, relocateMT, keyRuns, ...others } = editStats
    const editMetrics = { ...others, ...keyTimes(keyRuns) }
    const { saveMT, ...saveMetrics } = saveStats
    const mainThread = summarizeMainThread({ open: openMT, typing: typingMT, relocate: relocateMT, save: saveMT })
    console.log(JSON.stringify({ type, file, warm, appMs, firstPaintMs, commentsReadyMs, ...editMetrics, ...saveMetrics, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'docx-annotated') {
    // Opens a ~60-page Word report with headers (PAGE/NUMPAGES), footers, 25 footnotes, 25 endnotes,
    // 80 comment threads, and ~480 Find matches to measure caret moves, typing, repaginating Enters,
    // Find updates, and scrolling across body and trailing endnote pages.
    const file = target ?? `${root}generated/annotated-report.docx`
    if (warm) await page.waitForTimeout(3000)
    await resetProbe(page)
    await watchWordPaint(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForFunction(() => window.__docxEditor, null, { timeout: 30000 })
    await page.waitForSelector('.docx-page-content span', { timeout: 30000 })
    await page.waitForFunction(
      () =>
        !window.__docxEditor?.progressive &&
        document.querySelectorAll('.view[data-active="true"] .comment').length >= 80,
      null,
      { timeout: 60000 },
    )
    const fullLayoutMs = performance.now() - tOpen
    const firstPaintMs = await wordPaintMs(page)
    const openMT = await finishProbe(page)

    const stats = await page.evaluate(async () => {
      const e = window.__docxEditor
      const probe = window.__perfProbe
      const nextTick = () => new Promise((r) => setTimeout(r, 0))
      const raf2 = () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))

      // Populate ~480 Find highlights across all ~60 pages alongside the 80 comment marks.
      const found = e.run({ cmd: 'find', query: 'quarterly', matchCase: false, wholeWord: false })
      if (!found || found.count < 400) throw Error(`Expected >= 400 Find matches, got ${JSON.stringify(found)}`)
      await raf2()

      // Caret movement burst across page 1 with >550 active marks across the document.
      e.run({ cmd: 'select', anchor: [[0], 0], focus: [[0], 0] })
      await raf2()
      const caretPhase = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 40; i++) {
          const t = performance.now()
          e.run({ cmd: 'move', to: i % 8 === 7 ? 'down' : 'right', extend: false })
          runs.push(performance.now() - t)
          await nextTick()
        }
        const totalMs = runs.reduce((a, b) => a + b, 0)
        return { runs: runs.sort((a, b) => a - b), totalMs }
      })

      // Character typing on page 1.
      e.run({ cmd: 'select', anchor: [[0], 0], focus: [[0], 0] })
      const typingPhase = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 25; i++) {
          const t = performance.now()
          e.run({ cmd: 'insertText', text: 'a' })
          runs.push(performance.now() - t)
          await nextTick()
        }
        return runs.sort((a, b) => a - b)
      })

      // Repaginating Enter + insertText edits (exercising cached headers/footers/footnotes + endnote reuse).
      e.run({ cmd: 'select', anchor: [[1], 0], focus: [[1], 0] })
      const enterPhase = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 12; i++) {
          const t = performance.now()
          e.run({ cmd: 'enter' })
          e.run({ cmd: 'insertText', text: 'Inserted review line causing repagination across pages.' })
          runs.push(performance.now() - t)
          await nextTick()
        }
        return runs.sort((a, b) => a - b)
      })

      // Deleting the first footnote's mark and undoing it: every later footnote gets a new number.
      const noted = JSON.parse(e.doc.paragraphs()).find((p) => p.text.endsWith('\uFFFC'))
      const markAt = noted.text.length - 1
      const notePhase = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 12; i++) {
          e.run({ cmd: 'select', anchor: [noted.path, markAt], focus: [noted.path, markAt + 1] })
          const t = performance.now()
          e.run({ cmd: 'delete', word: false })
          e.run({ cmd: 'undo' })
          runs.push(performance.now() - t)
          await nextTick()
        }
        return runs.sort((a, b) => a - b)
      })

      // Re-run Find with a new query to measure mark update and windowed rendering.
      const findPhase = await probe.measure(async () => {
        const res = e.run({ cmd: 'find', query: 'metric', matchCase: false, wholeWord: false })
        if (!res || res.count < 400) throw Error(`Expected >= 400 metric matches, got ${JSON.stringify(res)}`)
        await raf2()
        return res.count
      })

      // Scroll to middle and into the trailing endnote pages, verifying rendered pages and windowed marks.
      const scroller = document.querySelector('.view[data-active="true"] .docx-viewport')
      const scrollPhase = await probe.measure(async () => {
        if (!scroller) return null
        const waitVisibleDrawn = async () => {
          const view = scroller.getBoundingClientRect()
          const drawn = () =>
            [...scroller.querySelectorAll('.docx-page')].some((p) => {
              const r = p.getBoundingClientRect()
              return r.bottom > view.top && r.top < view.bottom && p.querySelector('.docx-page-content span')
            })
          const deadline = performance.now() + 5000
          while (!drawn() && performance.now() < deadline) await new Promise((r) => requestAnimationFrame(r))
          return drawn()
        }
        const t = performance.now()
        scroller.scrollTop = scroller.scrollHeight * 0.5
        if (!(await waitVisibleDrawn())) return null
        scroller.scrollTop = scroller.scrollHeight * 0.96
        if (!(await waitVisibleDrawn())) return null
        return performance.now() - t
      })

      const caretRuns = caretPhase.result.runs
      const typeRuns = typingPhase.result
      const enterRuns = enterPhase.result
      return {
        pages: e.state.page.total,
        findMatches: findPhase.result,
        caretMovesMs: caretPhase.result.totalMs,
        caretMoveMedianMs: caretRuns[Math.floor(caretRuns.length / 2)],
        caretMoveP95Ms: caretRuns[Math.min(caretRuns.length - 1, Math.floor(caretRuns.length * 0.95))],
        typingMedianMs: typeRuns[Math.floor(typeRuns.length / 2)],
        typingP95Ms: typeRuns[Math.min(typeRuns.length - 1, Math.floor(typeRuns.length * 0.95))],
        enterMedianMs: enterRuns[Math.floor(enterRuns.length / 2)],
        enterP95Ms: enterRuns[Math.min(enterRuns.length - 1, Math.floor(enterRuns.length * 0.95))],
        noteMarkMedianMs: notePhase.result[Math.floor(notePhase.result.length / 2)],
        findMs: findPhase.ms,
        scrollMs: scrollPhase.result,
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
        dom: {
          pageFrames: document.querySelectorAll('.view[data-active="true"] .docx-page').length,
          marks: document.querySelectorAll('.view[data-active="true"] .wp-mark').length,
        },
        phases: {
          caret: caretPhase.mainThread,
          typing: typingPhase.mainThread,
          enter: enterPhase.mainThread,
          note: notePhase.mainThread,
          find: findPhase.mainThread,
          scroll: scrollPhase.mainThread,
        },
      }
    })
    if (stats.scrollMs == null) failures.push('the annotated report did not scroll or draw visible pages')
    const { phases, ...rest } = stats
    const mainThread = summarizeMainThread({ open: openMT, ...phases })
    console.log(JSON.stringify({ type, file, warm, appMs, firstPaintMs, fullLayoutMs, ...rest, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'docx-revisions') {
    // Opens a Word document with the Tracked changes list showing (a 40-page report with ~250
    // tracked changes by default, or a document without any), then times caret moves, typing with
    // tracking off, and typing with tracking on, counting how often the list is read from the engine.
    const file = target ?? `${root}generated/tracked-report.docx`
    if (warm) await page.waitForTimeout(3000)
    await resetProbe(page)
    await watchWordPaint(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForFunction(() => window.__docxEditor, null, { timeout: 30000 })
    await page.waitForSelector('.docx-page-content span', { timeout: 30000 })
    await page.waitForFunction(() => !window.__docxEditor?.progressive, null, { timeout: 60000 })
    const expected = await page.evaluate(() => JSON.parse(window.__docxEditor.doc.revisions()).length)
    if (expected) await page.waitForFunction((n) => document.querySelectorAll('.revision-list .revision').length === Math.min(n, 50), expected, { timeout: 30000 })
    const fullLayoutMs = performance.now() - tOpen
    const firstPaintMs = await wordPaintMs(page)
    const openMT = await finishProbe(page)

    const stats = await page.evaluate(async () => {
      const e = window.__docxEditor
      const probe = window.__perfProbe
      const nextTick = () => new Promise((r) => setTimeout(r, 0))
      const raf2 = () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
      const median = (runs) => runs[Math.floor(runs.length / 2)]
      const p95 = (runs) => runs[Math.min(runs.length - 1, Math.floor(runs.length * 0.95))]
      // Count the engine's full tracked-changes reads; `fresh` reads past the count.
      const read = e.doc.revisions.bind(e.doc)
      let calls = 0
      e.doc.revisions = () => {
        calls++
        return read()
      }
      const fresh = () => JSON.parse(read())
      const shown = () => [...document.querySelectorAll('.revision-list .revision')].map((li) => li.textContent).join('|')
      const listed = (list) => list.slice(0, 50).map((r) => `${r.kind}${r.author}${r.text}`)
      const live = (what) => {
        if (JSON.stringify(e.revisions()) !== JSON.stringify(fresh())) throw Error(`The tracked changes list is stale after ${what}`)
        if (document.querySelectorAll('.revision-list .revision').length !== Math.min(fresh().length, 50)) throw Error(`The panel shows the wrong number of changes after ${what}`)
      }
      const before = fresh().length
      const before50 = listed(fresh())
      const panelBefore = shown()
      if (before !== e.revisions().length) throw Error('The engine and the document disagree on tracked changes')

      e.run({ cmd: 'select', anchor: [[0], 0], focus: [[0], 0] })
      await raf2()
      calls = 0
      const caretPhase = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 40; i++) {
          const t = performance.now()
          e.run({ cmd: 'move', to: i % 8 === 7 ? 'down' : 'right', extend: false })
          runs.push(performance.now() - t)
          await nextTick()
        }
        return runs.sort((a, b) => a - b)
      })
      const caretCalls = calls

      e.run({ cmd: 'select', anchor: [[0], 0], focus: [[0], 0] })
      await raf2()
      calls = 0
      const typingPhase = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 30; i++) {
          const t = performance.now()
          e.run({ cmd: 'insertText', text: 'x' })
          runs.push(performance.now() - t)
          await nextTick()
        }
        return runs.sort((a, b) => a - b)
      })
      const typingCalls = calls
      await raf2()
      live('typing')
      if (shown() !== panelBefore || JSON.stringify(listed(fresh())) !== JSON.stringify(before50)) throw Error('Typing with tracking off changed the tracked changes')

      e.setTracking(true, 'Bench')
      e.run({ cmd: 'select', anchor: [[0], 0], focus: [[0], 0] })
      await raf2()
      calls = 0
      const trackedPhase = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 15; i++) {
          const t = performance.now()
          e.run({ cmd: 'insertText', text: 'y' })
          runs.push(performance.now() - t)
          await nextTick()
        }
        return runs.sort((a, b) => a - b)
      })
      const trackedCalls = calls
      await raf2()
      live('tracked typing')
      const added = fresh()
      if (added.length !== before + 1 || added[0].text !== 'y'.repeat(15) || added[0].author !== 'Bench') throw Error(`Tracked typing did not show as one change: ${JSON.stringify(added[0])}`)
      if (!shown().startsWith('InsertedBench' + 'y'.repeat(15))) throw Error(`The panel does not show the new change first: ${shown().slice(0, 80)}`)
      e.setTracking(false, 'Bench')
      e.doc.revisions = read

      return {
        pages: e.state.page.total,
        revisions: before,
        caretMoveMedianMs: median(caretPhase.result),
        caretMoveP95Ms: p95(caretPhase.result),
        typingMedianMs: median(typingPhase.result),
        typingP95Ms: p95(typingPhase.result),
        trackedKeyMedianMs: median(trackedPhase.result),
        // Full list reads while caret moves and untracked typing left every tracked change alone.
        revisionsCalls: caretCalls + typingCalls,
        trackedRevisionsCalls: trackedCalls,
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
        phases: { caret: caretPhase.mainThread, typing: typingPhase.mainThread, tracked: trackedPhase.mainThread },
      }
    })
    const { phases, ...rest } = stats
    const mainThread = summarizeMainThread({ open: openMT, ...phases })
    console.log(JSON.stringify({ type, file, warm, appMs, firstPaintMs, fullLayoutMs, ...rest, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'startup' || type === 'startup-multi-recent') {
    await page.waitForTimeout(2600)
    const startupMainThread = await finishProbe(page)
    const homeLayoutMs = await page.evaluate(() => window.__homeLayoutMs)
    if (!homeLayoutMs) failures.push('Home did not lay out its New buttons')
    const resources = await page.evaluate(() => performance.getEntriesByType('resource').map((r) => ({ encoded: r.encodedBodySize, transfer: r.transferSize })))
    const out = {
      type,
      appMs,
      homeLayoutMs,
      resources: resources.length,
      encodedBytes: resources.reduce((a, r) => a + r.encoded, 0),
      transferBytes: resources.reduce((a, r) => a + r.transfer, 0),
      mainThread: summarizeMainThread({ startup: startupMainThread }),
      errors: logs,
    }
    const byteBudget = type === 'startup' ? Number(process.env.PERF_BUDGET_STARTUP_BYTES) : 0
    if (byteBudget && out.encodedBytes > byteBudget) failures.push(`startup encodedBytes ${out.encodedBytes} over ${byteBudget}`)
    console.log(JSON.stringify({ ...out, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'restored-commands') {
    await page.waitForSelector('.view[data-active="true"] .docx-page-content span')
    // First use of each workspace command after restore. The dialogs must take the
    // keyboard from the document, and Escape must work as soon as the controls appear.
    const command = async (id, selector, ready = selector) => {
      const start = performance.now()
      await page.evaluate((id) => window.__fake.emit('menu', id), id)
      await page.waitForFunction((selector) => document.querySelector(selector) !== null, ready)
      const ms = performance.now() - start
      await page.keyboard.press('Escape')
      await page.locator(selector).waitFor({ state: 'detached' })
      return ms
    }
    const historyMs = await command('version-history', '.vh', '.vh:focus')
    const convertMs = await command('convert-file', '.convert-dialog', '.convert-dialog [role="listbox"]:focus')
    const focusMs = await command('focus-mode', '.focus-hud')
    console.log(JSON.stringify({ type, appMs, historyMs, convertMs, focusMs, errors: logs }))
  } else if (type === 'folder-sidebar') {
    // Showing the sidebar, scrolling through it, and opening and closing a folder in it.
    const run = () => page.evaluate(async () => {
      const probe = window.__perfProbe
      const median = (a) => a.sort((x, y) => x - y)[a.length >> 1]
      const painted = () => new Promise((r) => requestAnimationFrame(() => setTimeout(r)))
      const until = async (ok, what) => {
        const start = performance.now()
        while (!ok()) {
          if (performance.now() - start > 10000) throw Error(`The sidebar didn't ${what}`)
          await new Promise((r) => setTimeout(r))
        }
      }
      const tree = () => document.querySelector('.explorer-tree')
      const rows = () => document.querySelectorAll('.explorer-row').length
      const timed = async (act, ok, what) => {
        const start = performance.now()
        act()
        await until(ok, what)
        tree()?.getBoundingClientRect()
        const ms = performance.now() - start
        await painted()
        return ms
      }
      const toggle = () => window.__fake.emit('menu', 'toggle-explorer')
      const show = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 9; i++) {
          await timed(toggle, () => !tree(), 'hide')
          runs.push(await timed(toggle, () => rows() > 20, 'show'))
        }
        return median(runs)
      })
      // Scrolls to the end in 60 steps, each drawn before the next, with files wherever it stops.
      const scroll = await probe.measure(async () => {
        const el = tree()
        const box = el.getBoundingClientRect()
        const middle = box.top + box.height / 2
        const step = (el.scrollHeight - el.clientHeight) / 60
        const start = performance.now()
        for (let i = 1; i <= 60; i++) {
          el.scrollTop = i * step
          await new Promise((r) => requestAnimationFrame(() => setTimeout(r)))
          // There's a pixel between two rows. WebKit can miss rows added in this frame, so then look at where each one is.
          const hit = [0, 3].some((y) => document.elementFromPoint(box.left + 40, middle + y)?.closest('.explorer-row'))
          if (!hit && ![...el.children].some((row) => row.getBoundingClientRect().top <= middle + 3 && row.getBoundingClientRect().bottom >= middle)) throw Error('Scrolling left a gap')
        }
        const ms = performance.now() - start
        el.scrollTop = 0
        await painted()
        return ms
      })
      const folder = document.querySelector('.explorer-row.dir')
      const open = folder && (await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 9; i++) {
          runs.push(await timed(() => folder.click(), () => folder.nextElementSibling?.textContent.includes('Report 00001'), 'open the folder'))
          await timed(() => folder.click(), () => folder.nextElementSibling?.textContent === 'Reports', 'close the folder')
        }
        return median(runs)
      }))
      return { showMs: show.result, scrollMs: scroll.result, openMs: open?.result, phases: { show: show.mainThread, scroll: scroll.mainThread, open: open?.mainThread } }
    })
    await page.waitForFunction(() => document.querySelectorAll('.explorer-row').length > 20)
    const normal = await run()
    await page.evaluate(() => localStorage.setItem('workspace.folder', JSON.stringify({ root: '/big', visible: true, expanded: [], recent: [] })))
    await page.reload()
    await page.waitForFunction(() => window.__workspace && document.querySelectorAll('.explorer-row').length > 20)
    const big = await run()
    const mainThread = summarizeMainThread({ normalShow: normal.phases.show, normalScroll: normal.phases.scroll, normalOpen: normal.phases.open, bigShow: big.phases.show, bigScroll: big.phases.scroll })
    console.log(JSON.stringify({ type, appMs, normalShowMs: normal.showMs, normalScrollMs: normal.scrollMs, normalOpenMs: normal.openMs, bigShowMs: big.showMs, bigScrollMs: big.scrollMs, mainThread, errors: logs }))
  } else if (type === 'xlsx-undo') {
    await open(page, `${root}generated/normal-sheet.xlsx`)
    await page.waitForSelector('.sg-cells > *')
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      const range = { r0: 1000, c0: 0, r1: 1000, c1: 0 }
      const paste = await window.__perfProbe.measure(() => e.run({ cmd: 'paste', sheet: 0, range, text: 'Note\n'.repeat(20000) }))
      const last = () => JSON.parse(e.doc.cell(0, 20999, 0)).input
      if (last() !== 'Note') throw Error('Paste missed the last row')
      const undo = await window.__perfProbe.measure(() => e.run({ cmd: 'undo' }))
      if (!undo.result || last() !== '') throw Error('Undo left the last row')
      const redo = await window.__perfProbe.measure(() => e.run({ cmd: 'redo' }))
      if (!redo.result || last() !== 'Note') throw Error('Redo missed the last row')
      return { pasteMs: paste.ms, undoMs: undo.ms, redoMs: redo.ms, phases: { paste: paste.mainThread, undo: undo.mainThread, redo: redo.mainThread } }
    })
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, ...rest, mainThread: summarizeMainThread(phases), errors: logs, failures }))
  } else if (type === 'xlsx-arrays') {
    // Formulas typed beside a list that fill as many cells as they need: sorted, filtered, its
    // different values and a total for each. Then an edit to the list, which each works out
    // again, and one that makes the filtered one longer and shorter.
    let arraysPeakMb = 0
    const sampler = process.platform === 'linux' ? setInterval(() => (arraysPeakMb = Math.max(arraysPeakMb, pageMemoryMb())), 50) : null
    await open(page, `${root}generated/normal-sheet.xlsx`)
    await page.waitForSelector('.sg-cells > *')
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      const run = (row, col, text) => e.run({ cmd: 'input', sheet: 0, row, col, text })
      const shows = (row, col) => JSON.parse(e.doc.cell(0, row, col)).display
      const nextTick = () => new Promise((r) => setTimeout(r, 0))
      const median = (xs) => xs.sort((a, b) => a - b)[Math.floor(xs.length / 2)]
      for (let i = 0; i < 500; i++) run(i, 40, String((i * 37) % 501))
      run(0, 41, '=SEQUENCE(2)')
      const arrays = shows(1, 41) === '2'
      if (!arrays) return { arrays }
      const formulas = ['=SORT(AO1:AO500)', '=FILTER(AO1:AO500,AO1:AO500>250)', '=UNIQUE(AO1:AO500)', '=SUMIFS(AO1:AO500,AO1:AO500,AT1#)', '=SUM(AS1#)']
      const typed = await window.__perfProbe.measure(async () => {
        for (const [i, text] of formulas.entries()) {
          run(0, 43 + i, text)
          await nextTick()
        }
      })
      const edits = await window.__perfProbe.measure(async () => {
        const runs = []
        for (const text of ['400', '100', '401', '101', '402', '102', '403']) {
          const t = performance.now()
          run(3, 40, text)
          runs.push(performance.now() - t)
          await nextTick()
        }
        return runs
      })
      if (shows(499, 43) !== '500') throw Error(`The last sorted cell shows ${shows(499, 43)}`)
      return { arrays, typeMs: typed.ms, editMs: median(edits.result), phases: { typed: typed.mainThread, edits: edits.mainThread } }
    })
    // A build without them has nothing to time.
    clearInterval(sampler)
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, ...rest, ...(phases && arraysPeakMb ? { arraysPeakMb } : {}), mainThread: phases ? summarizeMainThread(phases) : null, errors: logs, failures }))
  } else if (type === 'xlsx-list') {
    // What people do to a list: sort it, filter it, select a column, copy it and paste it.
    await open(page, target ?? `${root}generated/excel-sheet.xlsx`)
    await page.waitForFunction(() => window.__sheets)
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      await e.loadCommands?.()
      const probe = window.__perfProbe
      const at = { r0: 1, c0: 5, r1: 1, c1: 5 }
      const ok = (out) => {
        if (out?.error) throw Error(out.error)
      }
      const sort = await probe.measure(() => ok(e.run({ cmd: 'sort', sheet: 0, range: at, keys: [{ col: 5, desc: true }] })))
      const filter = await probe.measure(() => {
        ok(e.run({ cmd: 'toggleFilter', sheet: 0, range: at }))
        ok(e.run({ cmd: 'setFilter', sheet: 0, row: 0, col: 1, off: ['North'] }))
        ok(e.run({ cmd: 'toggleFilter', sheet: 0, range: at }))
      })
      const select = await probe.measure(() => {
        for (let c = 0; c < 9; c++) e.run({ cmd: 'select', sheet: 0, anchor: [0, c], focus: [e.geometryOf(0).info.rows - 1, c] })
      })
      const to = { r0: 0, c0: 11, r1: 0, c1: 11 }
      // Builds before `copy` and `paste` passed the clipboard through JSON, as the grid did then.
      const copy = await probe.measure(() => {
        if (e.copy) return e.copy(0, { r0: 0, c0: 0, r1: 5000, c1: 8 })
        const { text, clipboard } = JSON.parse(e.doc.copy(0, 0, 0, 5000, 8, undefined))
        return { text, spreadsheet: clipboard && JSON.stringify(clipboard) }
      })
      e.run({ cmd: 'select', sheet: 0, anchor: [0, 11], focus: [0, 11] })
      const paste = await probe.measure(() => {
        if (e.paste) e.paste(copy.result)
        else e.run({ cmd: 'paste', sheet: 0, range: to, text: copy.result.text, clipboard: copy.result.spreadsheet })
      })
      const pasted = JSON.parse(e.doc.cell(0, 4999, 11)).input
      if (!pasted.startsWith('Customer')) throw Error(`The paste left ${pasted}`)
      const rows = e.geometryOf(0).info.rows
      const format = await probe.measure(() => e.run({ cmd: 'format', sheet: 0, range: { r0: 0, c0: 4, r1: rows - 1, c1: 4 }, patch: { bold: true } }))
      return {
        sortMs: sort.ms,
        filterMs: filter.ms,
        selectMs: select.ms,
        copyMs: copy.ms,
        pasteMs: paste.ms,
        columnFormatMs: format.ms,
        phases: { sort: sort.mainThread, filter: filter.mainThread, copy: copy.mainThread, paste: paste.mainThread },
      }
    })
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, appMs, ...rest, mainThread: summarizeMainThread(phases), errors: logs, failures }, null, 2))
  } else if (type === 'xlsx-outline') {
    // Hiding, grouping and folding most of a 5,000-row list.
    await open(page, target ?? `${root}generated/excel-sheet.xlsx`)
    await page.waitForFunction(() => window.__sheets)
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      await e.loadCommands?.()
      const probe = window.__perfProbe
      const run = (cmd) => {
        const out = e.run({ sheet: 0, rows: true, ...cmd })
        if (out?.error) throw Error(out.error)
      }
      const hide = await probe.measure(() => {
        run({ cmd: 'hideLines', from: 1, to: 4900, hide: true })
        run({ cmd: 'hideLines', from: 1, to: 4900, hide: false })
      })
      const fold = await probe.measure(() => {
        run({ cmd: 'groupLines', from: 1, to: 4900, group: true })
        run({ cmd: 'foldGroup', level: 1, start: 1, fold: true })
        e.run({ cmd: 'undo' })
        e.run({ cmd: 'undo' })
      })
      if (e.geometryOf(0).info.rowGroups) throw Error('Undoing left a group')
      return { hideMs: hide.ms, foldMs: fold.ms, phases: { hide: hide.mainThread, fold: fold.mainThread } }
    })
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, appMs, ...rest, mainThread: summarizeMainThread(phases), errors: logs, failures }, null, 2))
  } else if (type === 'xlsx-charts') {
    // Typing beside charts of a 5,000-row list, which are worked out again after each edit, with every row showing and with some filtered out.
    await open(page, target ?? `${root}generated/excel-sheet.xlsx`)
    await page.waitForFunction(() => window.__sheets)
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      await e.loadCommands?.()
      const probe = window.__perfProbe
      for (const kind of ['column', 'line', 'area']) e.run({ cmd: 'addChart', sheet: 0, range: { r0: 0, c0: 4, r1: 5000, c1: 5 }, kind })
      if (e.chartsOf(0).length !== 3) throw Error('Expected three charts')
      const edits = async (from) => {
        const times = []
        for (let i = 0; i < 15; i++) {
          const run = await probe.measure(() => {
            e.run({ cmd: 'input', sheet: 0, row: 10 + i, col: 5, text: String(from + i) })
            e.chartsOf(0)
          })
          times.push(run)
        }
        return { ms: times.map((t) => t.ms).sort((a, b) => a - b)[7], mainThread: times.map((t) => t.mainThread) }
      }
      const all = await edits(700001)
      if (!e.chartsOf(0)[0].series.at(-1).values.includes(700015)) throw Error('The chart missed an edit')
      const list = { r0: 1, c0: 5, r1: 1, c1: 5 }
      for (const cmd of [{ cmd: 'toggleFilter', sheet: 0, range: list }, { cmd: 'setFilter', sheet: 0, row: 0, col: 1, off: ['North'] }]) {
        const out = e.run(cmd)
        if (out?.error) throw Error(out.error)
      }
      const filtered = await edits(800001)
      return { editMs: all.ms, filteredEditMs: filtered.ms, phases: Object.fromEntries([...all.mainThread, ...filtered.mainThread].map((t, i) => [`edit${i}`, t])) }
    })
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, ...rest, mainThread: summarizeMainThread(phases), errors: logs, failures }))
  } else if (type === 'xlsx-chart-kinds') {
    // Typing beside a combo chart with a trendline and error bars, a radar, a surface and a bubble chart, drawn after each edit.
    await open(page, target ?? `${root}generated/normal-sheet.xlsx`)
    await page.waitForFunction(() => window.__sheets)
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      await e.loadCommands?.()
      const probe = window.__perfProbe
      const at = e.sheets.length
      e.run({ cmd: 'addSheet' })
      const rows = Array.from({ length: 500 }, (_, r) => [`Day ${r + 1}`, ...[3, 5, 7].map((k) => 20 + ((r * k) % 17) + r / k)].join('\t'))
      e.run({ cmd: 'paste', sheet: at, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: ['Day\tA\tB\tC', ...rows].join('\n') })
      const add = (kind, r1, patches = []) => {
        const index = e.run({ cmd: 'addChart', sheet: at, range: { r0: 0, c0: 0, r1, c1: 3 }, kind })
        for (const patch of patches) e.run({ cmd: 'setChart', sheet: at, index, patch })
        return index
      }
      // A build from before these kinds refuses the first.
      try {
        add('radar', 12)
      } catch {
        return { kindsMs: null }
      }
      const trends = [{ kind: 'polynomial', order: 3, equation: true, rSquared: true }]
      add('column', 500, [{ combine: true }, { series: { index: 2, second: true, trends, errors: [{ x: false, amount: 'percent', value: 5, sides: 'both', caps: true }] } }])
      add('surface', 60)
      add('bubble', 200)
      const frame = () => new Promise((done) => requestAnimationFrame(() => setTimeout(done)))
      e.run({ cmd: 'select', sheet: at, anchor: [0, 0], focus: [0, 0] })
      await frame()
      const times = []
      for (let i = 0; i < 15; i++) {
        times.push(await probe.measure(async () => {
          e.run({ cmd: 'input', sheet: at, row: 1 + (i % 10), col: 3, text: String(30 + i) })
          await frame()
        }))
      }
      if (e.chartsOf(at).length !== 4 || !e.chartsOf(at)[1].series[2].trends[0].label) throw Error('Expected four charts and a trendline')
      return { kindsMs: times.map((t) => t.ms).sort((a, b) => a - b)[7], phases: Object.fromEntries(times.map((t, i) => [`edit${i}`, t.mainThread])) }
    })
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, appMs, ...rest, mainThread: phases ? summarizeMainThread(phases) : null, errors: logs, failures }, null, 2))
  } else if (type === 'xlsx-shape-edits') {
    // Moving a text box among many, and coloring ten at once, with one selected as someone would have it.
    await open(page, target ?? `${root}generated/shapes-sheet.xlsx`)
    await page.waitForFunction(() => window.__sheets)
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      const probe = window.__perfProbe
      // A build from before they could be changed.
      if (!e.changeShapes) return { moveMs: null, colorMs: null }
      await e.loadCommands()
      const frame = () => new Promise((done) => requestAnimationFrame(() => setTimeout(done)))
      const ids = e.picturesOf(0).flatMap((p) => p.id || []).slice(0, 10)
      const change = (op) => {
        const out = e.changeShapes(op, 0)
        if (out && 'error' in out) throw Error(out.error)
      }
      const times = { move: [], color: [] }
      const phases = {}
      const time = async (name, act) => {
        const t = await probe.measure(async () => { act(); await frame() })
        phases[`${name}${times[name].length}`] = t.mainThread
        times[name].push(t.ms)
      }
      await frame()
      const [was] = e.shapesView([ids[0]]).shapes
      for (let i = 1; i <= 15; i++) await time('move', () => change({ shape: 'place', places: [{ ...was, x: was.x + i * 3, y: was.y + i * 2 }] }))
      for (let i = 0; i < 7; i++) await time('color', () => change({ shape: 'set', ids, patch: { looks: { fill: { kind: 'color', hex: i % 2 ? '#FFF2CC' : '#DDEBF7' } } } }))
      const now = e.shapesView(ids)
      if (now.shapes.length !== 10 || now.looks.fill?.hex !== '#DDEBF7' || Math.abs(now.shapes[0].x - was.x - 45) > 1) throw Error('Expected ten text boxes in a new color, one of them moved')
      const middle = (t) => t.sort((a, b) => a - b)[Math.floor(t.length / 2)]
      return { moveMs: middle(times.move), colorMs: middle(times.color), phases }
    })
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, appMs, ...rest, mainThread: phases ? summarizeMainThread(phases) : null, errors: logs, failures }, null, 2))
  } else if (type === 'xlsx-sparklines') {
    // Making a sparkline for each of 1,000 rows, coloring them, and typing in the cells they show.
    await open(page, target ?? `${root}generated/normal-sheet.xlsx`)
    await page.waitForFunction(() => window.__sheets)
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      const probe = window.__perfProbe
      // A build from before they could be made.
      if (!e.changeSparks) return { sparksMs: null, recolorMs: null, sparkEditMs: null }
      await e.loadCommands()
      const at = e.sheets.length
      e.run({ cmd: 'addSheet' })
      const rows = Array.from({ length: 1000 }, (_, r) => Array.from({ length: 12 }, (_, c) => ((r + 3) * (c * c + 1)) % 23 - 6).join('\t'))
      e.run({ cmd: 'paste', sheet: at, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: rows.join('\n') })
      e.run({ cmd: 'select', sheet: at, anchor: [0, 12], focus: [0, 12] })
      const frame = () => new Promise((done) => requestAnimationFrame(() => setTimeout(done)))
      const change = (op) => {
        const out = e.changeSparks(op, at)
        if (out && 'error' in out) throw Error(out.error)
      }
      const times = { sparks: [], recolor: [], edit: [] }
      const phases = {}
      const time = async (name, act) => {
        const t = await probe.measure(async () => { act(); await frame() })
        phases[`${name}${times[name].length}`] = t.mainThread
        times[name].push(t.ms)
      }
      const range = { r0: 0, c0: 12, r1: 0, c1: 12 }
      await frame()
      for (let i = 0; i < 5; i++) {
        await time('sparks', () => change({ spark: 'add', data: 'A1:L1000', to: 'M1:M1000', kind: 'column' }))
        await time('recolor', () => change({ spark: 'set', range, patch: { marks: { high: true }, colors: { series: i % 2 ? '4472C4' : '00B050' } } }))
        for (let k = 0; k < 3; k++) await time('edit', () => e.run({ cmd: 'input', sheet: at, row: k, col: 3, text: String(30 + i) }))
        if (e.sparksOf(at)[0]?.count !== 1000) throw Error('Expected 1,000 sparklines')
        change({ spark: 'clear', range, groups: true })
        await frame()
      }
      const middle = (t) => t.sort((a, b) => a - b)[Math.floor(t.length / 2)]
      return { sparksMs: middle(times.sparks), recolorMs: middle(times.recolor), sparkEditMs: middle(times.edit), phases }
    })
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, appMs, ...rest, mainThread: phases ? summarizeMainThread(phases) : null, errors: logs, failures }, null, 2))
  } else if (type === 'xlsx-table-rows') {
    // Typing in a 1,000-row table with a column of formulas, and then rows under it, each of which the table takes in.
    await open(page, target ?? `${root}generated/normal-sheet.xlsx`)
    await page.waitForFunction(() => window.__sheets)
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      await e.loadCommands?.()
      const probe = window.__perfProbe
      const at = e.sheets.length
      e.run({ cmd: 'addSheet' })
      const rows = ['Item\tPrice\tCount\tTotal', ...Array.from({ length: 1000 }, (_, r) => `Item ${r}\t${(r * 7) % 90}\t${r % 9}\t=B${r + 2}*C${r + 2}`)]
      e.run({ cmd: 'paste', sheet: at, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: rows.join('\n') })
      e.run({ cmd: 'createTable', sheet: at, range: { r0: 0, c0: 0, r1: 1000, c1: 3 } })
      const table = JSON.parse(e.doc.tables(at))[0]
      e.run({ cmd: 'input', sheet: at, row: 0, col: 6, text: `=SUM(${table.name}[Total])` })
      e.run({ cmd: 'select', sheet: at, anchor: [990, 0], focus: [990, 0] })
      const frame = () => new Promise((done) => requestAnimationFrame(() => setTimeout(done)))
      const times = { edit: [], grow: [] }
      const phases = {}
      const time = async (name, row, col, text) => {
        // Without the frame it's drawn in, which takes longer.
        let took = 0
        const t = await probe.measure(async () => { const from = performance.now(); e.run({ cmd: 'input', sheet: at, row, col, text }); took = performance.now() - from; await frame() })
        phases[`${name}${times[name].length}`] = t.mainThread
        times[name].push(took)
      }
      await frame()
      for (let i = 0; i < 20; i++) {
        await time('edit', 980 + (i % 10), 1, String(i))
        await time('grow', 1001 + i, 0, `More ${i}`)
      }
      const middle = (t) => t.sort((a, b) => a - b)[Math.floor(t.length / 2)]
      // A build from before tables grew leaves it as it was.
      const grew = JSON.parse(e.doc.tables(at))[0].range === 'A1:D1021'
      return { tableEditMs: middle(times.edit), growMs: grew ? middle(times.grow) : null, phases }
    })
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, appMs, ...rest, mainThread: summarizeMainThread(phases), errors: logs, failures }, null, 2))
  } else if (type === 'xlsx-slicers') {
    // Typing beside the slicers of a 5,000-row table, which are drawn again after each edit, and filtering it.
    await open(page, target ?? `${root}generated/slicers-sheet.xlsx`)
    await page.waitForFunction(() => window.__sheets)
    // Builds before slicers were drawn have none.
    await page.waitForFunction(() => window.__sheets.picturesOf(0).every((p) => p.html))
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      const probe = window.__perfProbe
      const middle = (runs) => runs.map((r) => r.ms).sort((a, b) => a - b)[Math.floor(runs.length / 2)]
      const drawn = (cmd) => probe.measure(() => {
        const out = e.run(cmd)
        if (out?.error) throw Error(out.error)
        return e.picturesOf(0)
      })
      const edits = []
      for (let i = 0; i < 25; i++) edits.push(await drawn({ cmd: 'input', sheet: 0, row: 10 + i, col: 5, text: String(1000 + i) }))
      const filters = []
      for (let i = 0; i < 6; i++) filters.push(await drawn(i % 2 ? { cmd: 'clearFilter', sheet: 0, row: 0, col: 1 } : { cmd: 'setFilter', sheet: 0, row: 0, col: 1, off: ['North'] }))
      const slicers = e.picturesOf(0).length
      return { slicers, editMs: slicers ? middle(edits) : null, filterMs: slicers ? middle(filters) : null, phases: Object.fromEntries([...edits, ...filters].map((r, i) => [`step${i}`, r.mainThread])) }
    })
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, appMs, ...rest, mainThread: summarizeMainThread(phases), errors: logs, failures }))
  } else if (type === 'xlsx-slicer-picks') {
    // Picking in a slicer of a 5,000-row table, and showing it all again.
    await open(page, target ?? `${root}generated/slicers-sheet.xlsx`)
    await page.waitForFunction(() => window.__sheets)
    let picksPeakMb = 0
    const sampler = process.platform === 'linux' ? setInterval(() => (picksPeakMb = Math.max(picksPeakMb, pageMemoryMb())), 50) : null
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      // Builds before slicers could be used have nothing to time.
      if (!e.changeSlicer) return { picks: null }
      await e.loadCommands()
      const { name, slicer } = e.slicersOf(0).find((v) => v.slicer)
      const runs = []
      for (let i = 0; i < 12; i++) {
        runs.push(await window.__perfProbe.measure(() => {
          const out = e.changeSlicer(0, name, { do: 'pick', keys: i % 2 ? null : [slicer.items[0].key] })
          if (out?.error) throw Error(out.error)
          e.picturesOf(0)
        }))
      }
      const pickMs = runs.map((r) => r.ms).sort((a, b) => a - b)[6]
      return { picks: runs.length, pickMs, phases: Object.fromEntries(runs.map((r, i) => [`pick${i}`, r.mainThread])) }
    }).finally(() => clearInterval(sampler))
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, appMs, ...rest, ...(phases && picksPeakMb ? { picksPeakMb } : {}), mainThread: phases ? summarizeMainThread(phases) : null, errors: logs, failures }))
  } else if (type === 'xlsx-pivot') {
    // Making a PivotTable of a 5,000-row list, changing and refreshing it, and typing in the list after.
    await open(page, target ?? `${root}generated/excel-sheet.xlsx`)
    await page.waitForFunction(() => window.__sheets)
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      const probe = window.__perfProbe
      const middle = (runs) => runs.map((r) => r.ms).sort((a, b) => a - b)[Math.floor(runs.length / 2)]
      // Builds before PivotTables could be changed only type.
      const can = !!e.createPivot
      const did = (out) => {
        if (out?.error) throw Error(out.error)
        return out
      }
      const changes = []
      const refreshes = []
      if (can) {
        await e.loadCommands()
        const { sheet, name } = did(e.createPivot('A1', null))
        const change = (op) => probe.measure(() => did(e.changePivot(sheet, name, op)))
        const place = (field, area) => change({ do: 'place', field, area })
        for (const op of [[1, 'rows'], [2, 'rows'], [6, 'values']]) await place(...op)
        for (let i = 0; i < 4; i++) {
          changes.push(await place(3, 'columns'))
          changes.push(await change({ do: 'group', field: 3, by: { of: 'dates', units: ['months'] } }))
          changes.push(await change({ do: 'sort', field: 2, down: i % 2 === 0, by: 0 }))
          changes.push(await change({ do: 'ungroup', field: 3 }))
          changes.push(await change({ do: 'remove', field: 3 }))
          e.run({ cmd: 'input', sheet: e.sheets.findIndex((s) => s.name === 'Sales'), row: 5 + i, col: 4, text: String(100 + i) })
          refreshes.push(await change({ do: 'refresh' }))
        }
      }
      const sales = e.sheets.findIndex((s) => s.name === 'Sales')
      const edits = []
      for (let i = 0; i < 25; i++) edits.push(await probe.measure(() => e.run({ cmd: 'input', sheet: sales, row: 10 + i, col: 4, text: String(1000 + i) })))
      return { editMs: middle(edits), changeMs: can ? middle(changes) : null, refreshMs: can ? middle(refreshes) : null, phases: Object.fromEntries([...changes, ...refreshes, ...edits].map((r, i) => [`step${i}`, r.mainThread])) }
    })
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, appMs, ...rest, mainThread: summarizeMainThread(phases), errors: logs, failures }))
  } else if (type === 'xlsx-comments') {
    // Typing and new rows in a 5,000-row list with 400 comments and notes and 500 links, and adding more comments.
    await open(page, target ?? `${root}generated/comments-sheet.xlsx`)
    await page.waitForSelector('.sg-cells > *', { timeout: 60000 })
    // Under a name of its own, as builds from before comments were shown don't add any.
    let commentsPeakMb = 0
    const sampler = process.platform === 'linux' ? setInterval(() => (commentsPeakMb = Math.max(commentsPeakMb, pageMemoryMb())), 50) : null
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      const probe = window.__perfProbe
      const middle = (runs) => runs.map((r) => r.ms).sort((a, b) => a - b)[Math.floor(runs.length / 2)]
      const run = (cmd) => probe.measure(() => {
        const out = e.run(cmd)
        if (out?.error) throw Error(out.error)
      })
      // Builds from before comments were shown have none.
      const comments = e.commentsOf?.(0).length ?? null
      const edits = []
      for (let i = 0; i < 30; i++) edits.push(await run({ cmd: 'input', sheet: 0, row: 10 + i, col: 4, text: String(1000 + i) }))
      const rows = []
      for (let i = 0; i < 8; i++) rows.push(await run(i % 2 ? { cmd: 'undo' } : { cmd: 'shiftRows', sheet: 0, at: 5, n: 1 }))
      const save = await probe.measure(() => e.save().length)
      const adds = []
      for (let i = 0; comments !== null && i < 20; i++) adds.push(await probe.measure(() => {
        const error = e.comment(0, { do: 'add', row: 3 + i * 10, col: 0, note: i % 2 === 0, author: 'Cy', text: 'Checked' })
        if (error) throw Error(error)
      }))
      // With their parts written, which builds from before never do. So it isn't in the main thread's times.
      const written = comments === null ? null : (await probe.measure(() => e.save().length)).ms
      return { comments, editMs: middle(edits), rowMs: middle(rows), saveMs: save.ms, addMs: adds.length ? middle(adds) : null, commentSaveMs: written, phases: Object.fromEntries([...edits, ...rows, save].map((r, i) => [`step${i}`, r.mainThread])) }
    })
    clearInterval(sampler)
    // The list pasted beside itself. Builds from before copied cells took their comments along do less, so theirs isn't given.
    stats.copyMs = await page.evaluate(async () => {
      const e = window.__sheets
      if (!e.commentsOf) return null
      const times = []
      for (let i = 0; i < 3; i++) {
        const at = { r0: 0, c0: 20 + i * 12, r1: 0, c1: 20 + i * 12 }
        times.push((await window.__perfProbe.measure(() => e.paste(e.copy(0, { r0: 0, c0: 0, r1: 4999, c1: 9 }), false, at, 0))).ms)
      }
      return e.commentsOf(0).length > 1600 ? times.sort((a, b) => a - b)[1] : null
    })
    if (stats.comments !== null && stats.comments !== 400) throw new Error(`${stats.comments} comments, not 400`)
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, appMs, ...rest, ...(rest.comments !== null && commentsPeakMb ? { commentsPeakMb } : {}), mainThread: summarizeMainThread(phases), errors: logs, failures }))
  } else if (type === 'xlsx-groups') {
    await open(page, `${root}generated/groups.xlsx`)
    await page.waitForSelector('.sg-cells > *', { timeout: 60000 })
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      const lookup = await window.__perfProbe.measure(() => {
        for (let row = 49960; row < 50000; row++) {
          if (JSON.parse(e.doc.cell(0, row, 1)).input !== `=A${row + 1}*2`) throw Error('Incorrect shared formula')
        }
      })
      // Include matches in both the values and the shared formulas.
      const matches = e.run({ cmd: 'find', query: '999' })
      const replace = await window.__perfProbe.measure(() => e.run({ cmd: 'replaceAll', text: '777' }))
      if (!replace.result || replace.result !== matches.filter(m => m.col === 0).length) throw Error('Replaced a formula or missed a value')
      return { lookupMs: lookup.ms, replaceMs: replace.ms, phases: { lookup: lookup.mainThread, replace: replace.mainThread } }
    })
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, ...rest, mainThread: summarizeMainThread(phases), errors: logs, failures }))
  } else if (type === 'xlsx-receive') {
    // Others' rows arriving in a shared workbook with a filter and named columns: the rows a filter shows,
    // all deleted at once by someone who hadn't seen another row go, and then rows one at a time while this
    // copy has a deletion of its own on its way.
    const file = target ?? `${root}generated/shared-list.xlsx`
    await open(page, file)
    await page.waitForSelector('.sg-cells > *', { timeout: 60000 })
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      const { doc } = e
      // A change as `client` makes it, before it has seen any other, then taken back.
      const made = (client, cmd) => {
        doc.collabStart(client)
        e.run(cmd)
        const op = JSON.parse(doc.collabTake())
        doc.collabStop()
        e.run({ cmd: 'undo' })
        return { ...op, client }
      }
      const one = made('first', { cmd: 'shiftRows', sheet: 0, at: 3990, n: -1 })
      const shown = made('second', { cmd: 'deleteVisibleRows', sheet: 0, from: 1, to: 3900 })
      let seq = 0
      const receive = (op) => {
        const start = performance.now()
        if (!doc.collabReceive(JSON.stringify({ ...op, seq: ++seq }))) throw Error('A change did not apply')
        return performance.now() - start
      }
      const last = () => JSON.parse(doc.cell(0, 3899, 8)).input
      doc.collabStart('reader')
      const before = last()
      const both = await window.__perfProbe.measure(() => receive(one) + receive(shown))
      if (last() === before) throw Error('The shown rows did not go')
      doc.collabStop()
      // Made on what's there now: one that doesn't fit is dropped, and that's all it would time.
      const rows = 5
      const singles = Array.from({ length: rows }, (_, i) => made(`other${i}`, { cmd: 'shiftRows', sheet: 0, at: 100 + 3 * i, n: 1 }))
      const at = () => JSON.parse(doc.cell(0, 2000, 8)).input
      const moved = JSON.parse(doc.cell(0, 2000 - rows, 8)).input
      seq = 0
      doc.collabStart('person')
      e.run({ cmd: 'shiftRows', sheet: 0, at: 3000, n: -1 })
      const single = await window.__perfProbe.measure(() => singles.map(receive))
      if (!moved || at() !== moved) throw Error('The rows did not go in')
      if (JSON.parse(doc.collabLost()).length) throw Error('The deletion was lost')
      const times = single.result.sort((a, b) => a - b)
      return { rowMedianMs: times[times.length >> 1], shownRowsMs: both.result, phases: { rows: single.mainThread, shown: both.mainThread } }
    })
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, file, appMs, ...rest, mainThread: summarizeMainThread(phases), errors: logs, failures }, null, 2))
  } else if (type === 'shared-xlsx' || type === 'structured-xlsx') {
    const shared = type === 'shared-xlsx'
    const file = target ?? `${root}generated/${shared ? 'shared' : 'structured'}.xlsx`
    await resetProbe(page)
    const start = performance.now()
    await open(page, file)
    await page.waitForSelector('.sg-cells > *', { timeout: 60000 })
    const firstPaintMs = performance.now() - start
    const openMT = await finishProbe(page)
    const edits = await page.evaluate((row) => window.__perfProbe.measure(() => {
      const e = window.__sheets
      const times = []
      for (let qty = 3; qty <= 7; qty++) {
        const t = performance.now()
        e.run({ cmd: 'input', sheet: 0, row, col: 0, text: String(qty) })
        times.push(performance.now() - t)
        const amount = JSON.parse(e.doc.cell(0, row, 1)).display
        if (amount !== String(2 * qty)) throw Error(`Stale amount: ${amount}`)
      }
      return times.sort((a, b) => a - b)[2]
    }), shared ? 50000 : 5000)
    const mainThread = summarizeMainThread({ open: openMT, edits: edits.mainThread })
    console.log(JSON.stringify({ type, file, firstPaintMs, editMedianMs: edits.result, mainThread, errors: logs, failures }, null, 2))
  } else if (type === 'sales-xlsx') {
    const file = target ?? `${root}generated/sales.xlsx`
    await resetProbe(page)
    const start = performance.now()
    await open(page, file)
    await page.waitForSelector('.sg-cells > *', { timeout: 60000 })
    const firstPaintMs = performance.now() - start
    const openMT = await finishProbe(page)
    const edits = await page.evaluate(async () => {
      const e = window.__sheets
      return window.__perfProbe.measure(() => {
        const times = []
        for (let amount = 2; amount <= 6; amount++) {
          const t = performance.now()
          e.run({ cmd: 'input', sheet: 0, row: 1, col: 1, text: String(amount) })
          times.push(performance.now() - t)
          const result = (col) => JSON.parse(e.doc.cell(0, 1, col)).display
          if (result(4) !== String(9 + amount) || result(5) !== String(amount)) {
            throw Error(`Stale sales summary: ${result(4)}, ${result(5)}`)
          }
        }
        return times.sort((a, b) => a - b)[2]
      })
    })
    const mainThread = summarizeMainThread({ open: openMT, edits: edits.mainThread })
    console.log(JSON.stringify({ type, file, firstPaintMs, editMedianMs: edits.result, mainThread, errors: logs, failures }, null, 2))
  } else if (type === 'range-xlsx') {
    const file = target ?? `${root}generated/ranges.xlsx`
    await resetProbe(page)
    const start = performance.now()
    await open(page, file)
    await page.waitForSelector('.sg-cells > *', { timeout: 60000 })
    const firstPaintMs = performance.now() - start
    const openMT = await finishProbe(page)
    const edits = await page.evaluate(() => window.__perfProbe.measure(() => {
      const e = window.__sheets
      const times = []
      const check = (amount) => {
        const shown = (row, col) => JSON.parse(e.doc.cell(0, row, col)).display
        // The row that starts out with an amount, which counts twice there once it's typed above.
        const first = (amount) => 1 + (amount - 1) * 223 % 250
        const total = 125499 + amount
        // The last running total, the edited row's rank and band, and the times so far of this amount and the next.
        const got = [shown(1000, 1), shown(1, 3), shown(1, 5), shown(first(amount), 4), shown(first(amount + 1), 4)].join()
        const want = [total, 4 * (250 - amount) + 1, Math.floor(amount / 5) + 1, 2, 1].join()
        const share = Number(shown(1, 2)) * total / amount
        if (got !== want || Math.abs(share - 1) > 1e-4) throw Error(`Stale totals: ${got}, not ${want}, or share: ${shown(1, 2)}`)
      }
      for (let amount = 2; amount <= 6; amount++) {
        const t = performance.now()
        e.run({ cmd: 'input', sheet: 0, row: 1, col: 0, text: String(amount) })
        times.push(performance.now() - t)
        check(amount)
      }
      const t = performance.now()
      e.run({ cmd: 'undo' })
      const undoMs = performance.now() - t
      check(5)
      return { editMedianMs: times.sort((a, b) => a - b)[2], undoMs }
    }))
    const mainThread = summarizeMainThread({ open: openMT, edits: edits.mainThread })
    console.log(JSON.stringify({ type, file, firstPaintMs, ...edits.result, mainThread, errors: logs, failures }, null, 2))
  } else if (type === 'formula-xlsx') {
    const file = target ?? `${root}generated/formula-workbook.xlsx`
    if (warm) await page.waitForTimeout(3000)
    await resetProbe(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForFunction(() => window.__sheets, null, { timeout: 60000 })
    const readyMs = performance.now() - tOpen
    await page.waitForSelector('.sg-cells > *', { timeout: 60000 })
    const firstPaintMs = performance.now() - tOpen
    const openMT = await finishProbe(page)
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      const probe = window.__perfProbe
      const sheets = e.sheets
      const deptIdx = sheets.findIndex((s) => s.name === 'Dept01')
      const lookupIdx = sheets.findIndex((s) => s.name === 'Lookup')

      const nextTick = () => new Promise((r) => setTimeout(r, 0))

      const switchPhase = await probe.measure(async () => {
        const switchTimes = []
        for (let i = 0; i < Math.min(10, sheets.length); i++) {
          const t = performance.now()
          e.run({ cmd: 'select', sheet: i, anchor: [0, 0], focus: [0, 0] })
          e.geometryOf(i)
          e.paint(i, 0, 40, 0, 12)
          switchTimes.push(performance.now() - t)
          await nextTick()
        }
        return switchTimes.sort((a, b) => a - b)
      })

      const localPhase = await probe.measure(async () => {
        const localRuns = []
        for (let i = 0; i < 10; i++) {
          const t = performance.now()
          e.run({ cmd: 'input', sheet: deptIdx, row: 1, col: 3, text: String(10 + i) })
          localRuns.push(performance.now() - t)
          await nextTick()
        }
        return localRuns.sort((a, b) => a - b)
      })

      const globalPhase = await probe.measure(async () => {
        const globalRuns = []
        for (let i = 0; i < 5; i++) {
          const t = performance.now()
          e.run({ cmd: 'input', sheet: lookupIdx, row: 1, col: 2, text: String(25 + i) })
          globalRuns.push(performance.now() - t)
          await nextTick()
        }
        return globalRuns.sort((a, b) => a - b)
      })

      const savePhase = await probe.measure(() => e.save())

      const switchTimes = switchPhase.result
      const localRuns = localPhase.result
      const globalRuns = globalPhase.result
      return {
        sheetCount: sheets.length,
        switchMedianMs: switchTimes[Math.floor(switchTimes.length / 2)],
        localEditMedianMs: localRuns[Math.floor(localRuns.length / 2)],
        localEditP90Ms: localRuns[Math.floor(localRuns.length * 0.9)],
        globalEditMedianMs: globalRuns[Math.floor(globalRuns.length / 2)],
        globalEditMaxMs: globalRuns[globalRuns.length - 1],
        saveMs: savePhase.ms,
        savedBytes: savePhase.result.byteLength,
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
        phases: {
          sheetSwitch: switchPhase.mainThread,
          localEdit: localPhase.mainThread,
          globalCascade: globalPhase.mainThread,
          save: savePhase.mainThread,
        },
      }
    })
    const { phases, ...rest } = stats
    const mainThread = summarizeMainThread({ open: openMT, ...phases })
    console.log(JSON.stringify({ type, file, warm, appMs, readyMs, firstPaintMs, ...rest, mainThread, engineLog: infos.slice(-8), errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'model-xlsx') {
    // A financial model: names, whole-column SUMIFS and whole-row SUMIFS. An edit should work
    // out only the formulas that read the cell, so a note costs nothing and an input only its
    // readers.
    const file = target ?? `${root}generated/model-workbook.xlsx`
    if (warm) await page.waitForTimeout(3000)
    await resetProbe(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForFunction(() => window.__sheets, null, { timeout: 60000 })
    const readyMs = performance.now() - tOpen
    await page.waitForSelector('.sg-cells > *', { timeout: 60000 })
    const firstPaintMs = performance.now() - tOpen
    const openMT = await finishProbe(page)
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      const probe = window.__perfProbe
      const inputs = e.sheets.findIndex((s) => s.name === 'Inputs')
      const data = e.sheets.findIndex((s) => s.name === 'Data')
      const nextTick = () => new Promise((r) => setTimeout(r, 0))
      const median = (xs) => xs.sort((a, b) => a - b)[Math.floor(xs.length / 2)]
      const edits = (sheet, row, col, texts) =>
        probe.measure(async () => {
          const runs = []
          for (const text of texts) {
            const t = performance.now()
            e.run({ cmd: 'input', sheet, row, col, text })
            runs.push(performance.now() - t)
            await nextTick()
          }
          return runs
        })
      // A note nothing reads, a named input 9,600 formulas read, and a data cell every total reads.
      const unrelated = await edits(inputs, 3, 1, ['final', 'draft', 'final', 'draft', 'final'])
      const input = await edits(inputs, 1, 1, ['1.2', '1.1', '1.2', '1.1', '1.2'])
      const dataCell = await edits(data, 4, 2, ['500', '211.75', '500', '211.75', '500'])
      const savePhase = await probe.measure(() => e.save())
      return {
        unrelatedEditMedianMs: median(unrelated.result),
        inputEditMedianMs: median(input.result),
        dataEditMedianMs: median(dataCell.result),
        saveMs: savePhase.ms,
        savedBytes: savePhase.result.byteLength,
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
        phases: { unrelatedEdit: unrelated.mainThread, inputEdit: input.mainThread, dataEdit: dataCell.mainThread, save: savePhase.mainThread },
      }
    })
    const { phases, ...rest } = stats
    const mainThread = summarizeMainThread({ open: openMT, ...phases })
    console.log(JSON.stringify({ type, file, warm, appMs, readyMs, firstPaintMs, ...rest, mainThread, engineLog: infos.slice(-8), errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'xlsx-close') {
    // What the page still holds once a formula-heavy workbook's tab is closed and the engine has
    // stopped. Nothing here forces a collection, since nothing does in the app.
    const file = target ?? `${root}generated/formula-markup.xlsx`
    await resetProbe(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForFunction(() => window.__sheets, null, { timeout: 60000 })
    await page.waitForSelector('.sg-cells > *', { timeout: 60000 })
    const firstPaintMs = performance.now() - tOpen
    const mainThread = summarizeMainThread({ open: await finishProbe(page) })
    const openMb = pageMemoryMb()
    // Skip the engine's idle wait: timers from here on follow this clock.
    await page.clock.install()
    await page.evaluate(() => {
      const s = window.__workspace.useWorkspace.getState()
      return s.closeTab(s.activeId)
    })
    await page.waitForFunction(() => !window.__sheets)
    await page.clock.runFor(31_000)
    for (let i = 0; i < 4; i++) {
      await page.waitForTimeout(1000)
      await page.clock.runFor(5000)
    }
    const closedMb = pageMemoryMb()
    console.log(JSON.stringify({ type, file, appMs, firstPaintMs, openMb, closedMb, mainThread, errors: logs, failures }, null, 2))
  } else if (type === 'pptx-replace') {
    await open(page, `${root}generated/replace-deck.pptx`)
    await page.waitForSelector('.view[data-active="true"] .sc-slide .slide-surface > *')
    const stats = await page.evaluate(async () => {
      const e = window.__slides
      const find = query => e.run({ cmd: 'find', query }).length
      if (find('Budget') !== 1000) throw Error('Missing frame matches')
      const middle = (xs) => xs.sort((a, b) => a - b)[xs.length >> 1]
      const replaces = []
      const undos = []
      let phases
      for (let k = 0; k < 5; k++) {
        const replace = await window.__perfProbe.measure(() => e.run({ cmd: 'replaceAll', text: 'Plan' }))
        if (replace.result.changed !== 1000 || find('Plan') !== 1000) throw Error('Replace All missed frames')
        const undo = await window.__perfProbe.measure(() => e.run({ cmd: 'undo' }))
        if (find('Budget') !== 1000) throw Error('Undo missed frames')
        replaces.push(replace.ms)
        undos.push(undo.ms)
        phases ??= { replace: replace.mainThread, undo: undo.mainThread }
      }
      return { replaceMs: middle(replaces), undoMs: middle(undos), phases }
    })
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, ...rest, mainThread: summarizeMainThread(phases), errors: logs, failures }))
  } else if (type === 'pptx') {
    const file = target ?? `${root}generated/large-deck.pptx`
    if (warm) await page.waitForTimeout(3000)
    await resetProbe(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForFunction(() => window.__slides, null, { timeout: 60000 })
    const readyMs = performance.now() - tOpen
    await page.waitForSelector('.view[data-active="true"] .sc-slide .slide-surface > *', { timeout: 60000 })
    const firstPaintMs = performance.now() - tOpen
    const openMT = await finishProbe(page)
    const stats = await page.evaluate(async () => {
      const e = window.__slides
      const probe = window.__perfProbe
      const totalSlides = e.slides.length

      const nextTick = () => new Promise((r) => setTimeout(r, 0))

      const switchPhase = await probe.measure(async () => {
        const switchTimes = []
        for (let i = 0; i < Math.min(20, totalSlides); i++) {
          const idx = (i * 6) % totalSlides
          const t = performance.now()
          e.run({ cmd: 'setActive', index: idx })
          e.html(idx)
          switchTimes.push(performance.now() - t)
          await nextTick()
        }
        return switchTimes.sort((a, b) => a - b)
      })

      e.run({ cmd: 'setActive', index: 5 })
      const firstId = e.elements[0]?.id
      const editPhase = await probe.measure(async () => {
        const editRuns = []
        if (firstId != null) {
          const numericId = Number(firstId)
          for (let i = 0; i < 15; i++) {
            const t = performance.now()
            e.run({ cmd: 'moveFrames', ids: [numericId], dx: 5, dy: 2 })
            editRuns.push(performance.now() - t)
            await nextTick()
          }
        }
        return editRuns.sort((a, b) => a - b)
      })

      const reorderPhase = await probe.measure(async () => {
        const reorderRuns = []
        for (let i = 0; i < 5; i++) {
          const t = performance.now()
          e.run({ cmd: 'moveSlide', from: i % 2 === 0 ? 5 : 10, to: i % 2 === 0 ? 10 : 5 })
          reorderRuns.push(performance.now() - t)
          await nextTick()
        }
        return reorderRuns.sort((a, b) => a - b)
      })

      const strip = document.querySelector('.view[data-active="true"] .sidebar-scroll')
      const scrollPhase = await probe.measure(async () => {
        if (!strip) return { filmstripScrollMs: null, filmstripScrollTop: 0 }
        const t = performance.now()
        strip.scrollTop = strip.scrollHeight * 0.5
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
        return { filmstripScrollMs: performance.now() - t, filmstripScrollTop: strip.scrollTop }
      })

      const savePhase = await probe.measure(() => e.save())

      const switchTimes = switchPhase.result
      const editRuns = editPhase.result
      const reorderRuns = reorderPhase.result
      return {
        slides: totalSlides,
        switchMedianMs: switchTimes[Math.floor(switchTimes.length / 2)],
        switchP90Ms: switchTimes[Math.floor(switchTimes.length * 0.9)],
        editMedianMs: editRuns.length ? editRuns[Math.floor(editRuns.length / 2)] : null,
        editP90Ms: editRuns.length ? editRuns[Math.floor(editRuns.length * 0.9)] : null,
        reorderMedianMs: reorderRuns[Math.floor(reorderRuns.length / 2)],
        filmstripScrollMs: scrollPhase.result.filmstripScrollMs,
        filmstripScrollTop: scrollPhase.result.filmstripScrollTop,
        saveMs: savePhase.ms,
        savedBytes: savePhase.result.byteLength,
        domThumbnails: document.querySelectorAll('.view[data-active="true"] .slide-item').length,
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
        phases: {
          slideSwitch: switchPhase.mainThread,
          shapeEdit: editPhase.mainThread,
          reorder: reorderPhase.mainThread,
          filmstripScroll: scrollPhase.mainThread,
          save: savePhase.mainThread,
        },
      }
    })
    if (stats.slides > 20 && !(stats.filmstripScrollTop > 0)) {
      failures.push(`filmstrip did not scroll (filmstripScrollTop=${stats.filmstripScrollTop})`)
    }
    const { phases, ...rest } = stats
    const mainThread = summarizeMainThread({ open: openMT, ...phases })
    console.log(JSON.stringify({ type, file, warm, appMs, readyMs, firstPaintMs, ...rest, mainThread, engineLog: infos.slice(-8), errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'ppt') {
    // An old .ppt: converted, opened, drawn on every slide once, and saved.
    const file = target ?? `${root}generated/normal-deck.ppt`
    await resetProbe(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForFunction(() => window.__slides, null, { timeout: 60000 })
    await page.waitForSelector('.view[data-active="true"] .sc-slide .slide-surface > *', { timeout: 60000 })
    const firstPaintMs = performance.now() - tOpen
    const openMT = await finishProbe(page)
    const stats = await page.evaluate(async () => {
      const e = window.__slides
      const drawn = await window.__perfProbe.measure(async () => {
        for (let i = 0; i < e.slides.length; i++) {
          e.html(i)
          await new Promise((r) => setTimeout(r, 0))
        }
      })
      const saved = await window.__perfProbe.measure(() => e.save())
      return { slides: e.slides.length, drawMs: drawn.ms, saveMs: saved.ms, savedBytes: saved.result.byteLength, phases: { draw: drawn.mainThread, save: saved.mainThread } }
    })
    const { phases, ...rest } = stats
    const mainThread = summarizeMainThread({ open: openMT, ...phases })
    console.log(JSON.stringify({ type, file, appMs, firstPaintMs, ...rest, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'import') {
    // A document from another app: converted, opened and saved. Main may not know its type yet, and
    // then it opens no tab for it.
    const file = target ?? `${root}generated/normal-report.rtf`
    let importPeakMb = 0
    const sampler = process.platform === 'linux' ? setInterval(() => (importPeakMb = Math.max(importPeakMb, pageMemoryMb())), 50) : null
    await resetProbe(page)
    const tOpen = performance.now()
    await open(page, file)
    if (!(await page.evaluate((file) => window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === file), file))) {
      console.log(JSON.stringify({ type, file, converts: null, errors: logs, failures }, null, 2))
    } else {
      await page.waitForSelector('.docx-page-content span', { timeout: 60000 })
      const firstPaintMs = performance.now() - tOpen
      const openMT = await finishProbe(page)
      const stats = await page.evaluate(async () => {
        const saved = await window.__perfProbe.measure(() => window.__docxEditor.save())
        return { saveMs: saved.ms, savedBytes: saved.result.byteLength, phases: { save: saved.mainThread } }
      })
      const { phases, ...rest } = stats
      const mainThread = summarizeMainThread({ open: openMT, ...phases })
      console.log(JSON.stringify({ type, file, appMs, firstPaintMs, ...rest, ...(importPeakMb ? { importPeakMb } : {}), mainThread, errors: logs, failures }, null, 2))
    }
    clearInterval(sampler)
    if (failures.length) process.exitCode = 1
  } else if (type === 'pptx-pdf') {
    const file = target ?? `${root}generated/mixed-deck.pptx`
    await open(page, file)
    await page.waitForSelector('.sc-slide .slide-surface > *')
    const stats = await page.evaluate(async () => {
      const { convert } = await window.__loadPdfOcrTestApi()
      const ws = window.__workspace.useWorkspace.getState()
      const tab = ws.tabs.find((t) => t.id === ws.activeId)
      const deck = window.__slides
      deck.run({ cmd: 'beginEdit', id: 2, x: null, y: null })
      deck.run({ cmd: 'insertText', text: 'Unsaved review' })
      if (!deck.elements[0].text.includes('Unsaved review')) throw Error('Title did not change')
      await new Promise(requestAnimationFrame)
      const phase = await window.__perfProbe.measure(() => convert.tabToPdf(tab))
      // Opening the PDF in a second viewer here would include its memory in the export measurement.
      if (new TextDecoder().decode(phase.result.subarray(0, 5)) !== '%PDF-') throw Error('Expected PDF output')
      return { exportMs: phase.ms, outputBytes: phase.result.length, mainThread: phase.mainThread }
    })
    console.log(JSON.stringify({ type, file, appMs, ...stats, mainThread: summarizeMainThread({ export: stats.mainThread }), errors: logs, failures }, null, 2))
  } else if (type === 'pptx-comments') {
    // Typing in front of words with comments, on a deck with five comments on each slide, and saving it.
    await open(page, target ?? `${root}generated/normal-deck.pptx`)
    await page.waitForFunction(() => window.__slides, null, { timeout: 60000 })
    const stats = await page.evaluate(async () => {
      const e = window.__slides
      await e.loadCommands?.()
      const probe = window.__perfProbe
      const middle = (runs) => runs.map((r) => r.ms).sort((a, b) => a - b)[Math.floor(runs.length / 2)]
      // Builds from before slides had comments type without them.
      const can = !!e.comment
      // With a change on every slide, as comments are, so that what they add to a save shows beside it.
      e.slides.forEach((_, i) => {
        e.run({ cmd: 'setActive', index: i })
        e.run({ cmd: 'moveFrames', ids: [Number(e.elements[0].id)], dx: 5, dy: 2 })
      })
      const save = await probe.measure(() => e.save().length)
      const adds = []
      const words = e.slides.map((_, i) => JSON.parse(e.doc.elements(i)).find((el) => (el.type === 'text' || el.type === 'shape') && el.text.length > 6))
      for (let i = 0; can && i < e.slides.length; i++) {
        for (let n = 0; n < 5; n++) {
          const target = words[i] ? { frame: words[i].id, range: [n, 3], quote: words[i].text.slice(n, n + 3) } : { quote: '' }
          adds.push(await probe.measure(() => {
            const error = e.comment(i, { do: 'add', target, author: 'Cy', text: 'Is this right?' })
            if (error) throw Error(error)
          }))
        }
      }
      const at = words.findIndex(Boolean)
      e.run({ cmd: 'setActive', index: at })
      e.run({ cmd: 'selectText', id: Number(words[at].id), anchor: [[0], 0], focus: [[0], 0] })
      const keys = []
      for (let i = 0; i < 60; i++) keys.push(await probe.measure(() => e.run({ cmd: 'insertText', text: 'a' })))
      const written = can ? await probe.measure(() => e.save().length) : null
      return { comments: can ? e.slides.reduce((n, s) => n + (s.comments?.length ?? 0), 0) : null, slides: e.slides.length, typeMs: middle(keys), addMs: can ? middle(adds) : null, saveMs: save.ms, commentSaveMs: written?.ms ?? null, phases: { type: keys.at(-1).mainThread, save: save.mainThread } }
    })
    if (stats.comments !== null && stats.comments !== stats.slides * 5) throw new Error(`${stats.comments} comments on ${stats.slides} slides`)
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, appMs, ...rest, mainThread: summarizeMainThread(phases), errors: logs, failures }))
  } else if (type === 'pptx-copy-slides') {
    // Ten slides copied and pasted in the same deck, five times, and the deck saved with them.
    await open(page, target ?? `${root}generated/normal-deck.pptx`)
    await page.waitForFunction(() => window.__slides, null, { timeout: 60000 })
    const stats = await page.evaluate(async () => {
      const e = window.__slides
      const probe = window.__perfProbe
      const middle = (runs) => runs.map((r) => r.ms).sort((a, b) => a - b)[Math.floor(runs.length / 2)]
      const count = e.slides.length
      const save = await probe.measure(() => e.save().length)
      // Builds from before slides could be copied only save.
      if (!e.doc.copySlides) return { copies: null, saveMs: save.ms, phases: { save: save.mainThread } }
      const [copies, pastes] = [[], []]
      for (let i = 0; i < 5; i++) {
        const copy = await probe.measure(() => e.doc.copySlides(Uint32Array.from({ length: Math.min(10, count) }, (_, n) => n)))
        copies.push(copy)
        pastes.push(await probe.measure(() => e.pasteSlides(copy.result, count - 1)))
        await new Promise(requestAnimationFrame)
        if (i < 4) e.run({ cmd: 'undo' })
      }
      const pasted = await probe.measure(() => e.save().length)
      return { copies: e.slides.length - count, slides: count, saveMs: save.ms, copyMs: middle(copies), pasteMs: middle(pastes), pastedSaveMs: pasted.ms, phases: { copy: copies.at(-1).mainThread, paste: pastes.at(-1).mainThread } }
    })
    if (stats.copies !== null && stats.copies !== Math.min(10, stats.slides)) throw new Error(`${stats.copies} slides pasted`)
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, appMs, ...rest, mainThread: summarizeMainThread(phases), errors: logs, failures }))
  } else if (type === 'pptx-animations') {
    // Five animations on each slide of a deck, typing and saving with and without them, and a click of the slideshow.
    await open(page, target ?? `${root}generated/normal-deck.pptx`)
    await page.waitForFunction(() => window.__slides, null, { timeout: 60000 })
    const stats = await page.evaluate(async () => {
      const e = window.__slides
      await e.loadCommands?.()
      const probe = window.__perfProbe
      const middle = (runs) => runs.map((r) => r.ms).sort((a, b) => a - b)[Math.floor(runs.length / 2)]
      // Builds from before animations could be changed have no command for it.
      const can = !!e.animate
      const words = JSON.parse(e.doc.elements(0)).find((el) => (el.type === 'text' || el.type === 'shape') && el.text.length > 6)
      const type = async () => {
        e.run({ cmd: 'setActive', index: 0 })
        e.run({ cmd: 'selectText', id: Number(words.id), anchor: [[0], 0], focus: [[0], 0] })
        const keys = []
        for (let i = 0; i < 60; i++) keys.push(await probe.measure(() => e.run({ cmd: 'insertText', text: 'a' })))
        e.run({ cmd: 'endEdit' })
        return keys
      }
      const plain = await type()
      // With a change on every slide, as animations are, so that what they add to a save shows beside it.
      e.slides.forEach((_, i) => {
        e.run({ cmd: 'setActive', index: i })
        e.run({ cmd: 'moveFrames', ids: [Number(e.elements[0].id)], dx: 5, dy: 2 })
      })
      const save = await probe.measure(() => e.save().length)
      const target = '<p:tgtEl><p:spTgt/></p:tgtEl>'
      const markup = `<p:cTn xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" presetID="10" presetClass="entr" presetSubtype="0" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:set><p:cBhvr><p:cTn dur="1" fill="hold"/>${target}<p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set><p:animEffect transition="in" filter="fade"><p:cBhvr><p:cTn dur="500"/>${target}</p:cBhvr></p:animEffect></p:childTnLst></p:cTn>`
      const adds = []
      for (let i = 0; can && i < e.slides.length; i++) {
        const frames = JSON.parse(e.doc.elements(i))
        for (let n = 0; n < 5; n++) {
          adds.push(await probe.measure(() => {
            const { error } = e.animate(i, { do: 'add', frame: Number(frames[n % frames.length].id), markup })
            if (error) throw Error(error)
          }))
        }
      }
      const animated = can ? await type() : null
      const written = can ? await probe.measure(() => e.save().length) : null
      e.run({ cmd: 'setActive', index: 0 })
      return { animations: can ? e.slides.reduce((n, _, i) => n + e.animations(i).reduce((m, s) => m + s.effects.length, 0), 0) : null, slides: e.slides.length, typeMs: middle(plain), saveMs: save.ms, addMs: can ? middle(adds) : null, animatedTypeMs: animated && middle(animated), animatedSaveMs: written?.ms ?? null, phases: { type: (animated ?? plain).at(-1).mainThread, save: save.mainThread } }
    })
    if (stats.animations !== null && stats.animations !== stats.slides * 5) throw new Error(`${stats.animations} animations on ${stats.slides} slides`)
    // From a key in the slideshow to its animation running.
    let playMs = null
    if (stats.animations !== null) {
      await page.evaluate(() => { const w = window.__workspace; w.getEditor(w.useWorkspace.getState().activeId).actions['pptx.present-start']() })
      await page.locator('.present .slide-surface').first().waitFor()
      await page.waitForTimeout(500)
      const runs = []
      for (let i = 0; i < 5; i++) {
        runs.push(await page.evaluate(async () => {
          const start = performance.now()
          window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
          while (!document.querySelector('.present')?.getAnimations({ subtree: true }).some((a) => a.playState === 'running')) {
            if (performance.now() - start > 5000) throw Error('Nothing plays')
            await new Promise((done) => setTimeout(done))
          }
          return performance.now() - start
        }))
        await page.waitForTimeout(700)
      }
      playMs = runs.sort((a, b) => a - b)[2]
    }
    const { phases, ...rest } = stats
    console.log(JSON.stringify({ type, appMs, ...rest, playMs, mainThread: summarizeMainThread(phases), errors: logs, failures }))
  } else if (type === 'pptx-charts') {
    await open(page, `${root}generated/chart-slide.pptx`)
    await page.waitForSelector('.sc-stage [data-id=chart]')
    await resetProbe(page)
    const stats = await page.evaluate(async () => {
      const e = window.__slides
      if (document.querySelectorAll('.sc-stage [data-id=chart]').length !== 2 || !e.html(0).includes('Source')) {
        throw Error('Expected two charts and a SmartArt process')
      }
      e.run({ cmd: 'beginEdit', id: 2, x: null, y: null })
      const times = []
      // Long enough that one garbage collection doesn't decide the 90th percentile.
      const text = 'Weekly sales review for every region, with last year beside it'
      for (const key of text) {
        const start = performance.now()
        e.run({ cmd: 'insertText', text: key })
        e.html(0)
        times.push(performance.now() - start)
        await new Promise(requestAnimationFrame)
      }
      if (!e.elements[0].text.includes(text)) throw Error('Title did not change')
      times.sort((a, b) => a - b)
      return { editMedianMs: times[Math.floor(times.length / 2)], editP90Ms: times[Math.floor(times.length * 0.9)] }
    })
    const mainThread = summarizeMainThread({ typing: await finishProbe(page) })
    console.log(JSON.stringify({ type, ...stats, mainThread, errors: logs, failures }, null, 2))
  } else if (type === 'pptx-photos') {
    // A deck of camera photos: what the thumbnails cost, and typing in a text box that grows.
    const file = `${root}generated/photo-deck.pptx`
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .sc-slide .slide-surface > *', { timeout: 60000 })
    const firstPaintMs = performance.now() - tOpen
    // Every picture in the thumbnails is there and decoded.
    const picturesMs = await page.evaluate(async (from) => {
      const pictures = () => [...document.querySelectorAll('.view[data-active="true"] .slide-item img')]
      while (!pictures().length || !pictures().every((img) => img.src && img.complete)) await new Promise(requestAnimationFrame)
      await Promise.all(pictures().map((img) => img.decode()))
      return performance.timeOrigin + performance.now() - from
    }, performance.timeOrigin + tOpen)
    const stats = await page.evaluate(async () => {
      const e = window.__slides
      const box = e.elements.find((x) => x.type !== 'image' && x.text.length > 20)
      const height = () => e.elements.find((x) => x.id === box.id).height
      const from = height()
      e.run({ cmd: 'beginEdit', id: Number(box.id), x: null, y: null })
      e.run({ cmd: 'moveCaret', to: 'end', extend: false })
      const times = []
      for (const letter of ' more words that make the box grow as they are typed'.repeat(6)) {
        const t = performance.now()
        e.run({ cmd: 'insertText', text: letter })
        times.push(performance.now() - t)
        if (times.length % 10 === 0) await new Promise((r) => setTimeout(r, 0))
      }
      times.sort((a, b) => a - b)
      return { medianKeyMs: times[times.length >> 1], p95KeyMs: times[Math.floor(times.length * 0.95)], grewPx: height() - from }
    })
    const mainThread = summarizeMainThread({ all: await finishProbe(page) })
    console.log(JSON.stringify({ type, file, appMs, firstPaintMs, picturesMs, ...stats, mainThread, errors: logs, failures }, null, 2))
  } else if (type === 'pptx-photo-tour') {
    // Going through a deck of camera photos, in the editor and then the slideshow: how soon each
    // slide's photos show, and what stays in memory after.
    const file = target ?? `${root}generated/photo-deck.pptx`
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .sc-slide .slide-surface > *', { timeout: 60000 })
    await page.getByRole('textbox', { name: 'Slide', exact: true }).focus()
    const stats = await page.evaluate(async () => {
      const frame = () => new Promise(requestAnimationFrame)
      const slides = window.__slides.slides.length
      const turn = async (key, surface, there) => {
        const start = performance.now()
        document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { ...key, bubbles: true, cancelable: true }))
        for (;;) {
          await frame()
          if (performance.now() - start > 5000) throw new Error('a slide or its photos did not show')
          if (!there()) continue
          const root = document.querySelector(surface)
          const pictures = [...root.querySelectorAll('.im img')]
          if (!root.firstElementChild || !pictures.every((img) => img.src)) continue
          await Promise.all(pictures.map((img) => img.decode().catch(() => {})))
          return performance.now() - start
        }
      }
      const median = (a) => a.sort((x, y) => x - y)[a.length >> 1]
      const [editor, show] = [[], []]
      for (let i = 1; i < slides; i++) {
        editor.push(await turn({ key: 'PageDown', code: 'PageDown' }, '.view[data-active="true"] .sc-slide .slide-surface', () => window.__slides.state.active === i))
        await new Promise((r) => setTimeout(r, 250))
      }
      const hud = (n) => document.querySelector('.present-hud')?.textContent.trim().startsWith(`${n} /`)
      const stage = '.present .slide-swap-layer:last-child .slide-surface'
      await turn({ key: 'Enter', code: 'Enter', ctrlKey: true, shiftKey: true }, stage, () => hud(1))
      for (let i = 1; i < slides; i++) {
        await new Promise((r) => setTimeout(r, 250))
        show.push(await turn({ key: 'ArrowRight', code: 'ArrowRight' }, stage, () => hud(i + 1)))
      }
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
      while (document.querySelector('.present')) await frame()
      return { slides, editorPhotoMs: median(editor), showPhotoMs: median(show) }
    })
    console.log(JSON.stringify({ type, file, ...stats, errors: logs, failures }, null, 2))
  } else if (type === 'pptx-navigation') {
    // Jump outside the mounted filmstrip. Timing setActive alone misses the frame when
    // the new canvas is ready but the sidebar is still showing an empty window.
    const file = `${root}generated/large-deck.pptx`
    await open(page, file)
    await page.waitForSelector('.slide-item.active .slide-surface > *', { timeout: 60000 })
    await page.getByRole('textbox', { name: 'Slide', exact: true }).focus()
    const stats = await page.evaluate(async () => {
      const list = document.querySelector('.slide-list')
      const strip = list.closest('.sidebar-scroll')
      const frame = () => new Promise(requestAnimationFrame)
      const times = []
      for (let i = 0; i < 10; i++) {
        const key = i % 2 ? 'Home' : 'End'
        const index = i % 2 ? 0 : window.__slides.slides.length - 1
        const title = `Slide ${String(index + 1).padStart(3, '0')}:`
        await frame()
        const start = performance.now()
        document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }))
        for (;;) {
          await frame()
          if (performance.now() - start > 5000) throw new Error(`${key} did not show ${title} on the canvas and in the filmstrip`)
          const thumb = list.querySelector(`.slide-item.active[data-index="${index}"] .slide-surface`)
          if (!thumb?.textContent.includes(title) || !document.querySelector('.sc-slide .slide-surface')?.textContent.includes(title)) continue
          const rect = thumb.getBoundingClientRect()
          const box = strip.getBoundingClientRect()
          if (rect.bottom > box.top && rect.top < box.bottom) break
        }
        times.push(performance.now() - start)
      }
      times.sort((a, b) => a - b)
      return { jumpMedianMs: times[Math.floor(times.length / 2)] }
    })
    console.log(JSON.stringify({ type, file, ...stats, errors: logs, failures }, null, 2))
  } else if (type === 'pptx-present') {
    // The slideshow: starting it, and turning each slide.
    const file = target ?? `${root}generated/normal-deck.pptx`
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .sc-slide .slide-surface > *', { timeout: 60000 })
    await page.getByRole('textbox', { name: 'Slide', exact: true }).focus()
    const stats = await page.evaluate(async () => {
      const frame = () => new Promise(requestAnimationFrame)
      const slides = window.__slides.slides.length
      const shown = async (key, at) => {
        await frame()
        const start = performance.now()
        document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { ...key, bubbles: true, cancelable: true }))
        for (;;) {
          await frame()
          if (performance.now() - start > 5000) throw new Error(`the slideshow did not show slide ${at + 1}`)
          const surface = document.querySelector('.present .slide-swap-layer:last-child .slide-surface')
          if (surface?.firstElementChild && document.querySelector('.present-hud')?.textContent.trim().startsWith(`${at + 1} /`)) return performance.now() - start
        }
      }
      const median = (a) => a.sort((x, y) => x - y)[Math.floor(a.length / 2)]
      const starts = []
      const turns = []
      const start = { key: 'Enter', code: 'Enter', ctrlKey: true, shiftKey: true }
      for (let run = 0; run < 5; run++) {
        starts.push(await shown(start, 0))
        for (let i = 1; i < Math.min(slides, 12); i++) turns.push(await shown({ key: 'ArrowRight', code: 'ArrowRight' }, i))
        window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
        while (document.querySelector('.present')) await frame()
      }
      return { presentMs: median(starts), turnMedianMs: median(turns) }
    })
    console.log(JSON.stringify({ type, file, ...stats, errors: logs, failures }, null, 2))
  } else if (type === 'docx-version-search') {
    // Searching a full history (300 versions) for text only the older half has: until the newest of
    // those shows, and until every version is read. Main may have no search box yet.
    const file = target ?? `${root}generated/normal-document.docx`
    const old = readFileSync(file)
    const zip = await JSZip.loadAsync(old)
    zip.file('word/document.xml', (await zip.file('word/document.xml').async('string')).replaceAll('measure003y4', 'rewritten'))
    const now = await zip.generateAsync({ type: 'nodebuffer', compression: 'DEFLATE' })
    await page.evaluate(({ file, files }) => {
      const bytes = files.map((b64) => Uint8Array.from(atob(b64), (c) => c.charCodeAt(0)))
      const versions = Array.from({ length: 300 }, (_, i) => ({ id: String(i), hash: String(i), time: Date.now() - i * 3_600_000, size: 1, source: 'save' }))
      const invoke = window.__TAURI_INTERNALS__.invoke
      window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
        if (args?.path !== file) return invoke(cmd, args, opts)
        if (cmd === 'history_list') return versions
        // (A copy each time, as the app sends.)
        if (cmd === 'history_read') return bytes[Number(args.id) < 150 ? 0 : 1].slice().buffer
        return invoke(cmd, args, opts)
      }
    }, { file, files: [now, old].map((b) => b.toString('base64')) })
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .docx-page-content span', { timeout: 60000 })
    await page.evaluate(() => window.__fake.emit('menu', 'version-history'))
    await page.waitForSelector('.vh-canvas:not([data-loading]) .vp-page span')
    const box = page.getByRole('textbox', { name: 'Find text in versions' })
    if (!(await box.count())) {
      console.log(JSON.stringify({ type, file, searches: null, errors: logs, failures }, null, 2))
    } else {
      const openMb = process.platform === 'linux' ? pageMemoryMb() : 0
      let searchPeakMb = 0
      const sampler = process.platform === 'linux' ? setInterval(() => (searchPeakMb = Math.max(searchPeakMb, pageMemoryMb())), 50) : null
      await box.focus()
      await resetProbe(page)
      const times = await page.evaluate(async () => {
        const until = async (ok) => {
          const start = performance.now()
          while (!ok()) {
            if (performance.now() - start > 60000) throw Error('The search did not finish')
            await new Promise((r) => setTimeout(r, 5))
          }
        }
        const start = performance.now()
        document.execCommand('insertText', false, 'MEASURE003y4')
        await until(() => document.querySelector('.vh-tick[data-found]'))
        const firstMs = performance.now() - start
        await until(() => document.querySelector('.vh-found').textContent === 'In 150 versions')
        return { firstMs, searchMs: performance.now() - start }
      })
      const mainThread = summarizeMainThread({ search: await finishProbe(page) })
      clearInterval(sampler)
      console.log(JSON.stringify({ type, file, searches: 1, ...times, ...(searchPeakMb ? { openMb, searchPeakMb } : {}), mainThread, errors: logs, failures }, null, 2))
    }
  } else if (type === 'pptx-history') {
    const files = [1, 2, 3, 0].map((v) => `${root}generated/slide-history-${v}.pptx`)
    await open(page, files.at(-1))
    await page.waitForSelector('.view[data-active="true"] .sc-slide .slide-surface > *', { timeout: 60000 })
    const stats = await page.evaluate(async (files) => {
      const { module, doc } = window.__slides
      const part = doc.slideId(83)
      const initial = doc.slideHash(part)
      const versions = await Promise.all(files.map(async (file) => {
        const res = await fetch(`/__fs?path=${encodeURIComponent(file)}`)
        if (!res.ok) throw new Error(`Failed to read ${file}: ${res.status}`)
        return new Uint8Array(await res.arrayBuffer())
      }))
      const start = performance.now()
      const hashes = versions.map((bytes) => module.slideState(bytes, part))
      const slideStateMs = (performance.now() - start) / versions.length
      if (!initial || hashes.at(-1) !== initial || new Set(hashes).size !== versions.length) {
        throw new Error('Expected a different slide title in each version and the original slide last')
      }
      let restoreMs = 0
      for (const [i, bytes] of versions.entries()) {
        const t = performance.now()
        const result = doc.restoreSlide(bytes, part)
        restoreMs += performance.now() - t
        if (result !== 'done' || doc.slideHash(part) !== hashes[i]) throw new Error(`Restore of ${files[i]} failed: ${result}`)
      }
      return { slideStateMs, restoreSlideMs: restoreMs / versions.length }
    }, files)
    console.log(JSON.stringify({ type, ...stats, errors: logs, failures }, null, 2))
  } else if (type === 'pdf-copy') {
    // Select more pages than the viewer keeps in memory. Time Copy until the app hands off
    // the text, without writing a benchmark document to the user's clipboard.
    const file = `${root}generated/large-document.pdf`
    await open(page, file)
    await page.waitForSelector('.page[data-loaded="true"] .text-layer[data-ready]', { timeout: 60000 })
    await page.locator('.pdf-container').focus()
    await page.keyboard.press('ControlOrMeta+a')
    await page.waitForSelector('.text-selected')
    const copyMs = await page.evaluate(async () => {
      let copied
      const capture = (text) => {
        copied = { text, end: performance.now() }
      }
      Object.defineProperty(navigator, 'clipboard', { value: { writeText: async (text) => capture(text) } })
      const data = new DataTransfer()
      const event = new ClipboardEvent('copy', { bubbles: true, cancelable: true, clipboardData: data })
      const start = performance.now()
      document.activeElement.dispatchEvent(event)
      if (!event.defaultPrevented) throw Error('The PDF viewer did not handle Copy')
      if (data.getData('text/plain')) capture(data.getData('text/plain'))
      while (!copied) {
        if (performance.now() - start > 30000) throw Error('Copy did not finish')
        await new Promise(requestAnimationFrame)
      }
      const tokens = copied.text.match(/pdfpage\d{3}row\d{2}/g) ?? []
      if (tokens.length !== 150 * 18) throw Error(`Copied ${tokens.length} of 2700 rows`)
      for (const [i, token] of tokens.entries()) {
        const page = String(Math.floor(i / 18) + 1).padStart(3, '0')
        if (token !== `pdfpage${page}row${String(i % 18).padStart(2, '0')}`) throw Error(`Unexpected copy order at ${token}`)
      }
      return copied.end - start
    })
    console.log(JSON.stringify({ type, file, copyMs, errors: logs, failures }, null, 2))
  } else if (type === 'pdf') {
    const file = target ?? `${root}generated/large-document.pdf`
    if (warm) await page.waitForTimeout(3000)
    await watchPdfWorker(page)
    const workerIdle = () => pdfWorkerIdle(page)
    await resetProbe(page)
    const openedAt = await page.evaluate(() => performance.now())
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas.page-base', { timeout: 60000 })
    const firstPaintMs = performance.now() - tOpen
    const openMT = await finishProbe(page)
    // Opening goes on to read every page's text in the background, which Find then uses. How far
    // that is when Find starts, and drawing the page Find jumps to, are races that made searchMs
    // swing. So the reading is timed on its own, and Find starts on the page of its first match
    // with the worker idle.
    await workerIdle()
    const textReadyMs = (await page.evaluate(() => window.__pdfWorker.answeredAt())) - openedAt
    await page.evaluate(() => {
      const scroller = document.querySelector('.view[data-active="true"] .pdf-container')
      scroller.scrollTop = (scroller.scrollHeight * 4) / 150
    })
    await page.waitForSelector('.view[data-active="true"] .page[data-page-number="5"][data-loaded="true"] canvas.page-base', { timeout: 15000 })
    await workerIdle()

    await resetProbe(page)
    // On a Mac the app leaves ⌘F to its menu bar, so send what the menu sends.
    if (process.platform === 'darwin') await page.evaluate(() => window.__fake.emit('menu', 'find'))
    else await page.keyboard.press('Control+f')
    const findInput = page.locator('.view[data-active="true"] .find-bar input, .find-bar input').first()
    await findInput.waitFor({ state: 'visible', timeout: 10000 })
    const tSearch = performance.now()
    await findInput.fill('quarterly revenue forecast')
    await page.waitForFunction(
      () => {
        const bar = document.querySelector('.view[data-active="true"] .find-bar, .find-bar')
        const el = bar?.querySelector('.count')
        const txt = el?.textContent ?? ''
        return !!bar && !bar.hasAttribute('data-searching') && /\bof\s+30\b/.test(txt)
      },
      null,
      { timeout: 30000 },
    )
    const searchMs = performance.now() - tSearch
    await workerIdle()
    const tRepeatSearch = performance.now()
    await findInput.fill('pdfpage140row05')
    await page.waitForFunction(
      () => {
        const bar = document.querySelector('.view[data-active="true"] .find-bar, .find-bar')
        const el = bar?.querySelector('.count')
        const txt = el?.textContent ?? ''
        return !!bar && !bar.hasAttribute('data-searching') && /\bof\s+1\b/.test(txt)
      },
      null,
      { timeout: 30000 },
    )
    const repeatSearchMs = performance.now() - tRepeatSearch
    // Going to the match asks for the thumbnails around its page first, then for the page, which
    // mustn't wait for all of them.
    await page.waitForFunction(() => document.querySelector('.view[data-active="true"] .page[data-page-number="140"][data-loaded="true"] canvas.page-base'), null, { timeout: 15000 })
    const thumbnailsFirst = await page.evaluate(() => window.__pdfWorker.thumbnailsFirst())
    const searchMT = await finishProbe(page)

    // Jumps to a part of the document, and times until a page in view is drawn. What's left from
    // before, such as thumbnails, would be drawn first in some runs, so it's done by then.
    const jump = async (to) => {
      await workerIdle()
      return page.evaluate((to) => window.__perfProbe.measure(async () => {
        const scroller = document.querySelector('.view[data-active="true"] .pdf-container')
        const ready = () => {
          const view = scroller.getBoundingClientRect()
          return [...scroller.querySelectorAll('.page[data-loaded="true"]')].some((p) => {
            const r = p.getBoundingClientRect()
            return r.top < view.bottom && r.bottom > view.top && p.querySelector('canvas.page-base')
          })
        }
        const start = performance.now()
        scroller.scrollTop = scroller.scrollHeight * to
        while (!ready() && performance.now() - start < 10000) await new Promise((r) => requestAnimationFrame(r))
        return scroller.scrollTop > 0 && ready() ? performance.now() - start : null
      }), to)
    }
    const mid = await jump(0.5)
    const end = await jump(0.95)
    const stats = await page.evaluate(() => ({
      pages: document.querySelectorAll('.view[data-active="true"] .page').length,
      loadedPages: document.querySelectorAll('.view[data-active="true"] .page[data-loaded="true"]').length,
      canvasCount: document.querySelectorAll('.view[data-active="true"] canvas.page-base').length,
      heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
    }))
    const [scrollMidMs, scrollEndMs] = [mid.result, end.result]
    if (scrollMidMs == null || scrollEndMs == null) failures.push('the PDF did not scroll or draw visible pages')
    const mainThread = summarizeMainThread({ open: openMT, search: searchMT, scrollMid: mid.mainThread, scrollEnd: end.mainThread })
    console.log(JSON.stringify({ type, file, warm, appMs, firstPaintMs, textReadyMs, searchMs, repeatSearchMs, thumbnailsFirst, scrollMidMs, scrollEndMs, ...stats, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'pdf-edit') {
    // Search, highlight a match, save the annotated PDF, and export a flattened copy.
    // Exercises PDF annotation redraw, save queuing, flatten speed, and annotation peak memory.
    const file = target ?? `${root}generated/normal-paper.pdf`
    const normal = file.endsWith('normal-paper.pdf')
    await watchPdfWorker(page)
    await resetProbe(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] .text-layer[data-ready]', { timeout: 60000 })
    const firstPaintMs = performance.now() - tOpen
    const openMT = await finishProbe(page)
    // As in `pdf`: Find starts with every page's text read, on the page of its first match, and
    // each later step once the worker has finished the one before.
    await pdfWorkerIdle(page)
    if (!normal) {
      await page.evaluate(() => {
        const scroller = document.querySelector('.view[data-active="true"] .pdf-container')
        scroller.scrollTop = (scroller.scrollHeight * 4) / 150
      })
      await page.waitForSelector('.view[data-active="true"] .page[data-page-number="5"][data-loaded="true"] canvas.page-base', { timeout: 15000 })
      await pdfWorkerIdle(page)
    }

    if (process.platform === 'darwin') await page.evaluate(() => window.__fake.emit('menu', 'find'))
    else await page.keyboard.press('Control+f')
    const input = page.locator('.view[data-active="true"] .find-bar input, .find-bar input').first()
    await input.waitFor({ state: 'visible', timeout: 10000 })
    await resetProbe(page)
    const find = async (q, count) => {
      const t = performance.now()
      await input.fill(q)
      await page.waitForFunction(
        (n) => {
          const b = document.querySelector('.view[data-active="true"] .find-bar, .find-bar')
          return b && !b.hasAttribute('data-searching') && new RegExp(`\\bof\\s+${n}\\b`).test(b.querySelector('.count')?.textContent ?? '')
        },
        count,
        { timeout: 30000 },
      )
      return performance.now() - t
    }
    const searchMs = await find(normal ? 'Section heading on page 2' : 'quarterly revenue forecast', normal ? 8 : 30)
    await pdfWorkerIdle(page)
    const repeatSearchMs = await find(normal ? '3.3 Section heading' : 'pdfpage140row05', 1)
    const targetPage = normal ? 3 : 140
    await page.waitForSelector(`.view[data-active="true"] .page[data-page-number="${targetPage}"][data-loaded="true"] canvas.page-base`, { timeout: 15000 })
    await page.waitForSelector(`.view[data-active="true"] .page[data-page-number="${targetPage}"] .text-selected`, { timeout: 15000 })
    await page.keyboard.press('Escape')
    // Let neighbor-page renders triggered by jumping to the match settle before timing Highlight.
    await pdfWorkerIdle(page)

    const highlightEl = await page.getByRole('button', { name: 'Highlight', exact: true }).elementHandle()
    const editMs = await page.evaluate(async (btn) => {
      const ws = window.__workspace.useWorkspace
      const start = performance.now()
      const done = new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error('Highlight did not mark tab dirty')), 15000)
        const unsub = ws.subscribe((s) => {
          if (s.tabs.some((t) => t.dirty)) {
            clearTimeout(timer)
            unsub()
            resolve()
          }
        })
      })
      btn.click()
      if (!ws.getState().tabs.some((t) => t.dirty)) await done
      return performance.now() - start
    }, highlightEl)

    await pdfWorkerIdle(page)
    const saveMs = await page.evaluate(async () => {
      const start = performance.now()
      const ok = await window.__workspace.useWorkspace.getState().save()
      if (!ok || !window.__fake.writes.length) throw Error('PDF save failed')
      window.__fake.savePath = '/tmp/perf-flattened.pdf'
      return performance.now() - start
    })
    const flat = page.getByText(/Save flattened copy/).first()
    await flat.scrollIntoViewIfNeeded()
    const flatEl = await flat.elementHandle()
    const exportMs = await page.evaluate(async (el) => {
      const btn = el.closest('button') ?? el
      const start = performance.now()
      btn.click()
      const deadline = start + 30000
      while (!window.__fake.files.has('/tmp/perf-flattened.pdf')) {
        if (performance.now() > deadline) throw new Error('Flattened PDF did not finish')
        await new Promise((r) => setTimeout(r, 2))
      }
      return performance.now() - start
    }, flatEl)
    const actionsMT = await finishProbe(page)

    const output = await page.evaluate(() => {
      const f = window.__fake
      const saved = f.files.get(f.writes[0].path)
      const flattened = f.files.get('/tmp/perf-flattened.pdf')
      const decode = (bytes) => new TextDecoder('latin1').decode(bytes)
      if (!saved?.length || !/\/Subtype\s*\/Highlight\b/.test(decode(saved))) throw Error('Saved PDF is missing the Highlight annotation')
      if (!flattened?.length || !decode(flattened.subarray(0, 8)).startsWith('%PDF-')) throw Error('Flattened copy is not a valid PDF')
      return { savedBytes: saved.length, outputBytes: flattened.length }
    })
    const mainThread = summarizeMainThread({ open: openMT, actions: actionsMT })
    console.log(JSON.stringify({ type, file, appMs, firstPaintMs, searchMs, repeatSearchMs, editMs, saveMs, exportMs, ...output, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'pdf-fill') {
    // Fills a form's fields in ordinary letters, one after another, and saves. Not in others: those
    // load the exporter and a font, which would count here as memory that filling in a form takes.
    const count = 40
    const file = '/tmp/perf-form.pdf'
    await page.evaluate(
      ({ file, count }) => {
        const da = '/DA (/Helv 11 Tf 0 g)'
        const ids = Array.from({ length: count }, (_, i) => i + 5)
        const objects = [
          `<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [${ids.map((n) => `${n} 0 R`).join(' ')}] ${da} /DR << /Font << /Helv 4 0 R >> >> >> >>`,
          '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
          `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [${ids.map((n) => `${n} 0 R`).join(' ')}] >>`,
          '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>',
          ...ids.map((_, i) => {
            const [x, y] = [40 + (i % 2) * 270, 750 - (i >> 1) * 36]
            return `<< /Type /Annot /Subtype /Widget /FT /Tx /T (Field ${i + 1}) ${da} /F 4 /P 3 0 R /Rect [${x} ${y} ${x + 250} ${y + 18}] >>`
          }),
        ]
        let out = '%PDF-1.7\n'
        const offsets = objects.map((o, i) => {
          const at = out.length
          out += `${i + 1} 0 obj\n${o}\nendobj\n`
          return at
        })
        const xref = out.length
        out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('')}`
        out += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
        window.__fake.files.set(file, Object.assign(new TextEncoder().encode(out), { mtime: 1 }))
      },
      { file, count },
    )
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] .form-field.text', { timeout: 60000 })
    const firstPaintMs = performance.now() - tOpen
    await page.waitForTimeout(500)
    await resetProbe(page)
    // Until the field's page has been drawn again with what was typed.
    const fill = (from, to, text) =>
      page.evaluate(
        async ({ from, to, text }) => {
          const start = performance.now()
          for (let i = from; i < to; i++) {
            const drawn = new Promise((resolve, reject) => {
              const timer = setTimeout(() => reject(new Error(`Field ${i + 1} was not drawn`)), 15000)
              document.addEventListener('pagerendered', () => (clearTimeout(timer), resolve()), { once: true })
            })
            const el = document.querySelector(`.form-field.text[aria-label="Field ${i + 1}"]`)
            el.focus()
            // A key at a time, which the app hears about.
            for (let n = 1; n <= text.length; n++) {
              el.value = text.slice(0, n)
              el.dispatchEvent(new InputEvent('input', { bubbles: true }))
            }
            el.blur()
            await drawn
          }
          return performance.now() - start
        },
        { from, to, text },
      )
    const fillMs = await fill(0, count - 1, 'Anna Zoë Smith')
    const saveMs = await page.evaluate(async () => {
      const start = performance.now()
      if (!(await window.__workspace.useWorkspace.getState().save()) || !window.__fake.writes.length) throw Error('PDF save failed')
      return performance.now() - start
    })
    const actionsMT = await finishProbe(page)
    const outputBytes = await page.evaluate(() => window.__fake.files.get(window.__fake.writes[0].path).length)
    const memory = await page.evaluate(() => [...window.__pdfEngines].at(-1).call('memory', []))
    const mainThread = summarizeMainThread({ actions: actionsMT })
    console.log(JSON.stringify({ type, file, appMs, firstPaintMs, fillMs, saveMs, outputBytes, memory, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'pdf-sign') {
    // Initials every page of a normal PDF by hand, signs the last one, and saves. The saved size
    // shows whether a repeated picture is stored once.
    const file = target ?? `${root}generated/normal-paper.pdf`
    await page.evaluate(() => {
      // Noise doesn't compress, so each copy of a picture shows in the saved size.
      const picture = (id, kind, width, height) => {
        const c = document.createElement('canvas')
        c.width = width
        c.height = height
        const ctx = c.getContext('2d')
        const px = ctx.createImageData(width, height)
        let seed = width
        for (let i = 0; i < px.data.length; i++) px.data[i] = i % 4 === 3 ? 255 : (seed = (Math.imul(seed, 1103515245) + 12345) & 0x7fffffff) >> 16 & 255
        ctx.putImageData(px, 0, 0)
        return { id, kind, png: c.toDataURL('image/png'), width, height }
      }
      localStorage.setItem('workspace.signatures', JSON.stringify([picture('perf-sig', 'signature', 300, 90), picture('perf-ini', 'initials', 160, 90)]))
    })
    await page.reload()
    await page.waitForFunction(() => window.__workspace)
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] .text-layer[data-ready]', { timeout: 60000 })
    await page.evaluate(() => {
      const s = window.__workspace.useWorkspace.getState()
      if (!s.rightOpen.pdf) s.toggleRight('pdf')
    })
    const count = readFileSync(file, 'latin1').match(/\/Type\s*\/Page\b/g).length
    await resetProbe(page)
    const place = async (n, title, y) => {
      const sheet = page.locator(`.view[data-active="true"] .page[data-page-number="${n}"]`)
      // Pages far from the view aren't in the document until it scrolls near them.
      while (!(await sheet.count())) {
        await page.evaluate(() => document.querySelector('.view[data-active="true"] .pdf-container').scrollBy(0, 600))
        await page.waitForTimeout(30)
      }
      await sheet.evaluate((el) => el.scrollIntoView({ block: 'start' }))
      await page.locator(`.sign-pick:has(img[alt="${title}"])`).click()
      const layer = sheet.locator('.tool-layer.place')
      await layer.waitFor({ state: 'visible', timeout: 10000 })
      await layer.click({ position: { x: 200, y } })
      await layer.waitFor({ state: 'detached', timeout: 10000 })
    }
    for (let n = 1; n <= count; n++) await place(n, 'Initials', 120)
    await place(count, 'Signature', 240)
    const saveMs = await page.evaluate(async () => {
      const start = performance.now()
      const ok = await window.__workspace.useWorkspace.getState().save()
      if (!ok || !window.__fake.writes.length) throw Error('PDF save failed')
      return performance.now() - start
    })
    const actionsMT = await finishProbe(page)
    const output = await page.evaluate(() => {
      const f = window.__fake
      const saved = f.files.get(f.writes.at(-1).path)
      const text = new TextDecoder('latin1').decode(saved)
      return { outputBytes: saved.length, stamps: text.match(/\/Subtype\s*\/Stamp\b/g)?.length ?? 0, pictures: text.match(/\/Subtype\s*\/Image\b/g)?.length ?? 0 }
    })
    if (output.stamps !== count + 1) failures.push(`expected ${count + 1} stamps in the saved PDF, found ${output.stamps}`)
    const mainThread = summarizeMainThread({ actions: actionsMT })
    console.log(JSON.stringify({ type, file, appMs, pages: count, saveMs, ...output, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'pdf-fonts') {
    // Opens a 20-page PDF whose Cyrillic, Greek and Czech text is in a font the file doesn't have.
    // Its fonts are read before the file opens, and a bundled font is loaded for those letters.
    const file = '/tmp/perf-missing-fonts.pdf'
    await page.evaluate((file) => {
      const pages = 20
      const objects = ['<< /Type /Catalog /Pages 2 0 R >>', '']
      const font = (names) =>
        `<< /Type /Font /Subtype /TrueType /BaseFont /Arial /FirstChar 65 /LastChar 69 /Widths [700 700 700 700 700] /FontDescriptor 3 0 R /Encoding << /Type /Encoding /BaseEncoding /WinAnsiEncoding /Differences [65 ${names}] >> >>`
      objects.push('<< /Type /FontDescriptor /FontName /Arial /Flags 32 /FontBBox [-600 -300 2000 1000] /ItalicAngle 0 /Ascent 905 /Descent -212 /CapHeight 716 /StemV 80 >>')
      objects.push(font('/afii10017 /afii10018 /afii10019 /afii10020 /afii10021'), font('/Alpha /Beta /Gamma /Delta /Omega'), font('/Ccaron /scaron /zcaron /ecaron /rcaron'))
      objects.push('<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>')
      const kids = []
      for (let i = 0; i < pages; i++) {
        const lines = Array.from({ length: 30 }, (_, l) => `/${['C', 'G', 'Z', 'H'][l % 4]} 12 Tf 0 -22 Td (${l % 4 === 3 ? `Page ${i + 1} line ${l}` : 'ABCDE ABCDE ABCDE'}) Tj`).join(' ')
        const content = `BT 72 760 Td ${lines} ET`
        objects.push(`<< /Length ${content.length} >>\nstream\n${content}\nendstream`)
        objects.push(`<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents ${objects.length} 0 R /Resources << /Font << /C 4 0 R /G 5 0 R /Z 6 0 R /H 7 0 R >> >> >>`)
        kids.push(objects.length)
      }
      objects[1] = `<< /Type /Pages /Kids [${kids.map((n) => `${n} 0 R`).join(' ')}] /Count ${pages} >>`
      let out = '%PDF-1.7\n'
      const offsets = objects.map((o, i) => {
        const at = out.length
        out += `${i + 1} 0 obj\n${o}\nendobj\n`
        return at
      })
      const xref = out.length
      out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('')}`
      out += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
      window.__fake.files.set(file, Object.assign(new TextEncoder().encode(out), { mtime: 1 }))
    }, file)
    await resetProbe(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas.page-base', { timeout: 60000 })
    const firstPaintMs = performance.now() - tOpen
    const openMT = await finishProbe(page)
    // The first line is Cyrillic. Main's build leaves it blank, so this is only reported.
    const cyrillicInk = await page.evaluate(async () => {
      const engine = [...window.__pdfEngines].at(-1)
      const [first] = await engine.call('rotate', [[], 0])
      const bitmap = await engine.call('render', [first.key, 1, { x: 70, y: 40, w: 120, h: 20 }])
      const canvas = new OffscreenCanvas(bitmap.width, bitmap.height)
      const c = canvas.getContext('2d')
      for (const band of bitmap.bands) c.drawImage(band.image, 0, band.y)
      const d = c.getImageData(0, 0, bitmap.width, bitmap.height).data
      let n = 0
      for (let i = 0; i < d.length; i += 4) if (d[i] < 128) n++
      return n
    })
    const memory = await page.evaluate(() => [...window.__pdfEngines].at(-1).call('memory', []))
    const mainThread = summarizeMainThread({ open: openMT })
    console.log(JSON.stringify({ type, file, appMs, firstPaintMs, cyrillicInk, memory, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'pdf-form-save') {
    // Opens a form that keeps its small objects in object streams, as most PDFs written since 2005
    // do, fills in a field, deletes a page and saves. The saved size shows whether the save keeps
    // them packed, and the time covers taking the deleted page's fields and bookmarks out.
    const file = target ?? `${root}generated/form-objects.pdf`
    await page.evaluate(() => {
      const s = window.__workspace.useWorkspace.getState()
      if (!s.rightOpen.pdf) s.toggleRight('pdf')
    })
    await watchPdfWorker(page)
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .page[data-page-number="1"][data-loaded="true"] canvas.page-base', { timeout: 60000 })
    await resetProbe(page)
    const field = page.locator('.view[data-active="true"] .page[data-page-number="1"] input.form-field:not([readonly])').first()
    // Notes and links sit over some fields, so the field is focused rather than clicked.
    await field.focus()
    await page.keyboard.type('Filled in by the benchmark')
    await page.keyboard.press('Tab')
    await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.id === window.__workspace.useWorkspace.getState().activeId)?.dirty, null, { timeout: 15000 })
    const thumb = page.locator('.view[data-active="true"] .thumb[data-page="2"]')
    await thumb.waitFor({ timeout: 15000 })
    await thumb.click({ button: 'right' })
    await page.getByRole('menuitem', { name: 'Delete page' }).click()
    await page.waitForFunction(() => !document.querySelector('.view[data-active="true"] .thumb[data-page="80"]'), null, { timeout: 15000 })
    // Deleting a page draws others again. Whether that came before the save or after it was a matter
    // of chance, and nearly doubled the time.
    await pdfWorkerIdle(page)
    const saveMs = await page.evaluate(async () => {
      const start = performance.now()
      const ok = await window.__workspace.useWorkspace.getState().save()
      if (!ok || !window.__fake.writes.length) throw Error('PDF save failed')
      return performance.now() - start
    })
    const actionsMT = await finishProbe(page)
    const output = await page.evaluate(() => {
      const f = window.__fake
      const saved = f.files.get(f.writes.at(-1).path)
      return { outputBytes: saved.length, objectStreams: (new TextDecoder('latin1').decode(saved).match(/\/Type\/ObjStm\b/g) ?? []).length }
    })
    const mainThread = summarizeMainThread({ actions: actionsMT })
    console.log(JSON.stringify({ type, file, appMs, saveMs, ...output, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'pdf-grid') {
    const file = `${root}generated/dense-grid.pdf`
    const start = performance.now()
    await open(page, file)
    await page.waitForSelector('.page[data-loaded="true"] .text-layer[data-ready]', { timeout: 60000 })
    const textMs = performance.now() - start
    console.log(JSON.stringify({ type, file, textMs, errors: logs, failures }, null, 2))
  } else if (type === 'pdf-jpeg') {
    // Request thumbnails across the album. Each page needs a fresh JPEG lookup.
    const file = `${root}generated/jpeg-album.pdf`
    const stats = await page.evaluate(async (file) => {
      const { PdfEngine } = await window.__loadPdfOcrTestApi()
      const bytes = await (await fetch(`/__fs?path=${encodeURIComponent(file)}`)).arrayBuffer()
      const reader = await PdfEngine.create()
      try {
        const { pages } = await reader.call('open', [bytes, ''])
        let photos = 0
        const start = performance.now()
        for (let i = 0; i < pages.length; i += 8) {
          const bitmap = await reader.call('render', [pages[i].key, 0.25, null])
          if (bitmap.photo) photos++
          for (const band of bitmap.bands) band.image?.close()
        }
        if (photos !== 128) throw Error(`Decoded ${photos} of 128 JPEG pages as photos`)
        return { photos, thumbnailsMs: performance.now() - start }
      } finally {
        reader.destroy()
      }
    }, file)
    console.log(JSON.stringify({ type, file, ...stats, errors: logs, failures }, null, 2))
  } else if (type === 'photo-pdf') {
    // Scrolls across a 24-page raster photo PDF to catch viewer page-cache bloat and scroll stalls.
    const file = target ?? `${root}generated/photo-document.pdf`
    await resetProbe(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas.page-base', { timeout: 60000 })
    const firstPaintMs = performance.now() - tOpen
    const openMT = await finishProbe(page)

    const stats = await page.evaluate(async () => {
      const probe = window.__perfProbe
      const scroller = document.querySelector('.view[data-active="true"] .pdf-container')
      if (!scroller) throw Error('Missing .pdf-container')
      const waitVisible = async () => {
        const view = scroller.getBoundingClientRect()
        const ready = () =>
          [...scroller.querySelectorAll('.page[data-loaded="true"]')].some((p) => {
            const r = p.getBoundingClientRect()
            return r.top < view.bottom && r.bottom > view.top && p.querySelector('canvas.page-base')
          })
        const deadline = performance.now() + 10000
        while (!ready() && performance.now() < deadline) await new Promise((r) => requestAnimationFrame(r))
        return ready()
      }
      const scrollPhase = await probe.measure(async () => {
        const times = []
        for (const frac of [0.2, 0.4, 0.6, 0.8, 0.95]) {
          const t = performance.now()
          scroller.scrollTop = scroller.scrollHeight * frac
          if (!(await waitVisible())) throw Error(`Photo PDF page at ${frac} did not paint`)
          times.push(performance.now() - t)
          await new Promise((r) => setTimeout(r, 120))
        }
        return times.sort((a, b) => a - b)
      })
      const times = scrollPhase.result
      return {
        pages: document.querySelectorAll('.view[data-active="true"] .page').length,
        loadedPages: document.querySelectorAll('.view[data-active="true"] .page[data-loaded="true"]').length,
        canvasCount: document.querySelectorAll('.view[data-active="true"] canvas.page-base').length,
        scrollMedianMs: times[Math.floor(times.length / 2)],
        scrollMaxMs: times[times.length - 1],
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
        scrollMT: scrollPhase.mainThread,
      }
    })
    const { scrollMT, ...rest } = stats
    const mainThread = summarizeMainThread({ open: openMT, scroll: scrollMT })
    console.log(JSON.stringify({ type, file, appMs, firstPaintMs, ...rest, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'pdf-recovery') {
    // Performs repeated edits on a PDF and measures background crash-recovery worker stalls,
    // IndexedDB write time, and bytes written across edits.
    const file = target ?? `${root}generated/photo-document.pdf`
    await page.evaluate(() => {
      const rec = {
        docsPuts: 0,
        opsPuts: 0,
        docsBytes: 0,
        opsBytes: 0,
        idbWriteMs: 0,
        events: [],
      }
      window.__pdfRecoveryPerf = rec
      const origPut = IDBObjectStore.prototype.put
      IDBObjectStore.prototype.put = function (value, ...rest) {
        const dbName = this.transaction?.db?.name
        if (dbName === 'writan-recovery' || dbName === 'writan-recovery-wal') {
          const started = performance.now()
          const bytes = dbName === 'writan-recovery' ? (value?.bytes?.byteLength ?? 0) : (value?.op?.length ?? 0)
          const tx = this.transaction
          if (!tx.__pdfRecTracked) {
            tx.__pdfRecTracked = true
            tx.addEventListener('complete', () => {
              const dt = performance.now() - started
              rec.idbWriteMs += dt
              rec.events.push({ db: dbName, bytes, ms: dt })
            })
          }
          if (dbName === 'writan-recovery') {
            rec.docsPuts++
            rec.docsBytes += bytes
          } else {
            rec.opsPuts++
            rec.opsBytes += bytes
          }
        }
        return origPut.call(this, value, ...rest)
      }
    })

    await resetProbe(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .page[data-page-number="1"][data-loaded="true"] canvas.page-base', { timeout: 60000 })
    const firstPaintMs = performance.now() - tOpen
    const openMT = await finishProbe(page)

    await page.evaluate(() => {
      const s = window.__workspace.useWorkspace.getState()
      if (!s.rightOpen.pdf) s.toggleRight('pdf')
      const eng = [...(window.__pdfEngines ?? [])][0]
      const perf = window.__pdfRecoveryPerf
      perf.saveCalls = 0
      perf.saveWorkerMs = 0
      if (eng) {
        const origCall = eng.call.bind(eng)
        eng.call = async (method, args, opts) => {
          const t0 = performance.now()
          const res = await origCall(method, args, opts)
          if (method === 'save') {
            perf.saveCalls++
            perf.saveWorkerMs += performance.now() - t0
          }
          return res
        }
      }
    })

    const drawBtn = page.getByRole('button', { name: 'Draw', exact: true })
    const selectBtn = page.getByRole('button', { name: 'Select', exact: true })
    await drawBtn.waitFor({ state: 'visible', timeout: 10000 })
    const drawAndCommit = async (offsetY) => {
      await drawBtn.click()
      const drawLayer = page.locator('.view[data-active="true"] .page[data-page-number="1"] .tool-layer.draw')
      await drawLayer.waitFor({ state: 'visible', timeout: 10000 })
      const box = await drawLayer.boundingBox()
      if (!box) throw new Error('Missing PDF draw layer bounding box')
      await page.mouse.move(box.x + 80, box.y + offsetY)
      await page.mouse.down()
      await page.mouse.move(box.x + 180, box.y + offsetY + 12, { steps: 4 })
      await page.mouse.up()
      await selectBtn.click()
    }
    await resetProbe(page)

    // Edit 1: establishes base snapshot (+ WAL op 1 on WAL builds, or full snapshot on main).
    await drawAndCommit(120)
    await page.waitForFunction(
      () => window.__pdfRecoveryPerf.docsPuts >= 1 && window.__pdfRecoveryPerf.events.some((e) => e.db === 'writan-recovery'),
      null,
      { timeout: 20000 },
    )
    await page.waitForTimeout(80)

    const afterEdit1 = await page.evaluate(() => {
      const p = window.__pdfRecoveryPerf
      return {
        puts: p.docsPuts + p.opsPuts,
        events: p.events.length,
        saveWorkerMs: p.saveWorkerMs,
        idbWriteMs: p.idbWriteMs,
        bytes: p.docsBytes + p.opsBytes,
      }
    })

    // Edits 2 & 3: steady-state edits (WAL deltas only vs repeated full PDF serializations).
    let prevEvents = afterEdit1.events
    for (let edit = 2; edit <= 3; edit++) {
      await drawAndCommit(120 + edit * 30)
      await page.waitForFunction((n) => window.__pdfRecoveryPerf.events.length > n, prevEvents, { timeout: 20000 })
      await page.waitForTimeout(80)
      prevEvents = await page.evaluate(() => window.__pdfRecoveryPerf.events.length)
    }
    const recoveryMT = await finishProbe(page)

    const stats = await page.evaluate((e1) => {
      const p = window.__pdfRecoveryPerf
      const totalBytes = p.docsBytes + p.opsBytes
      const recoveryWorkMs = Math.round((p.saveWorkerMs + p.idbWriteMs) * 10) / 10
      const steadyRecoveryMs = Math.round(((p.saveWorkerMs - e1.saveWorkerMs) + (p.idbWriteMs - e1.idbWriteMs)) * 10) / 10
      return {
        saveCalls: p.saveCalls,
        saveWorkerMs: Math.round(p.saveWorkerMs * 10) / 10,
        idbWriteMs: Math.round(p.idbWriteMs * 10) / 10,
        recoveryWorkMs,
        steadyRecoveryMs,
        recoveryBytes: totalBytes,
        steadyRecoveryBytes: totalBytes - e1.bytes,
        docsPuts: p.docsPuts,
        opsPuts: p.opsPuts,
      }
    }, afterEdit1)

    // Save and close the tab so retainedMb measures post-close cleanup (including WAL caches and
    // workers) without racing background scanned-page OCR completion between slow and fast builds.
    await page.evaluate(async () => {
      const ws = window.__workspace.useWorkspace.getState()
      const ok = await ws.save()
      if (!ok) throw new Error('PDF save after recovery edits failed')
      await ws.closeTab()
    })
    await page.waitForTimeout(150)

    const mainThread = summarizeMainThread({ open: openMT, recovery: recoveryMT })
    console.log(JSON.stringify({ type, file, appMs, firstPaintMs, ...stats, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'pdf-form') {
    // Opens an 80-page form whose pages also hold links, highlights, notes and ink, and times the
    // Form section's "filled" count, Next empty, and the recount after filling fields in. Counts
    // the requests the PDF worker gets for them. The worker answers formFields for as many pages
    // as it reads in 10 ms, so a slow machine takes more requests for the same pages. A request for
    // exactly the pages an answer left out therefore isn't counted again.
    const file = target ?? `${root}generated/form-document.pdf`
    const count = (filled) => `${filled} of 751 filled`
    await page.evaluate(() => {
      const s = window.__workspace.useWorkspace.getState()
      if (!s.rightOpen.pdf) s.toggleRight('pdf')
      const requests = {}
      // Requests the worker hasn't answered, and when it last answered one.
      const pending = new Set()
      let answeredAt = performance.now()
      // Each formFields request's pages, and how many of them its answer covered.
      const forms = []
      // The first `sent` of them, without those that only ask for what an earlier answer left out.
      const formPasses = (sent) => {
        const left = []
        for (const { keys, got } of forms) if (got && got < keys.length) left.push(keys.slice(got).join())
        return forms.slice(0, sent).filter(({ keys }) => {
          const at = left.indexOf(keys.join())
          if (at !== -1) left.splice(at, 1)
          return at === -1
        }).length
      }
      const post = Worker.prototype.postMessage
      Worker.prototype.postMessage = function (msg, ...rest) {
        if (msg && typeof msg === 'object' && typeof msg.method === 'string') {
          requests[msg.method] = (requests[msg.method] ?? 0) + 1
          if (msg.method === 'formFields') forms.push({ id: msg.id, keys: msg.args[0], got: 0 })
          pending.add(msg.id)
          if (!this.__perfWatched) {
            this.__perfWatched = true
            this.addEventListener('message', (e) => {
              if (pending.delete(e.data?.id)) answeredAt = performance.now()
              const form = forms.find((f) => f.id === e.data?.id)
              if (form) form.got = e.data.result?.length ?? 0
            })
          }
        }
        if (msg && typeof msg === 'object' && 'cancel' in msg) pending.delete(msg.cancel)
        return post.call(this, msg, ...rest)
      }
      // When the count first reads each value, and when a field was last left.
      const seen = {}
      const watch = () => {
        const text = document.querySelector('.view[data-active="true"] .block-count')?.textContent
        if (text && seen[text] === undefined) seen[text] = { at: performance.now(), requests: { ...requests } }
      }
      new MutationObserver(watch).observe(document, { childList: true, subtree: true, characterData: true })
      document.addEventListener('blur', (e) => { if (e.target?.classList?.contains('form-field')) window.__fieldLeftAt = performance.now() }, true)
      window.__pdfForm = { requests, seen, formPasses, idleMs: () => (pending.size ? 0 : performance.now() - answeredAt) }
    })
    await resetProbe(page)
    const opened = await page.evaluate((path) => {
      window.__pdfForm.openedAt = performance.now()
      void window.__workspace.useWorkspace.getState().openPaths([path])
      return window.__pdfForm.openedAt
    }, file)
    await page.waitForSelector('.view[data-active="true"] .page[data-page-number="1"][data-loaded="true"] canvas.page-base', { timeout: 60000 })
    const firstPaintMs = await page.evaluate((t) => performance.now() - t, opened)
    await page.waitForFunction((text) => window.__pdfForm.seen[text], count(451), { timeout: 60000 })
    const ready = await page.evaluate((text) => {
      const seen = window.__pdfForm.seen[text]
      return { ...seen, formPasses: window.__pdfForm.formPasses(seen.requests.formFields) }
    }, count(451))
    const formReadyMs = ready.at - opened
    const formRequests = (ready.requests.annotations ?? 0) + ready.formPasses
    const openMT = await finishProbe(page)

    await resetProbe(page)
    // Go to the first empty field five times, from page 1 each time. The first jump also starts the
    // page's drawing, its text and ten thumbnails in an order that varies from run to run, which
    // moved it between 27 and 110 ms on one build, so the median of the five is the jump's time.
    const jumps = []
    for (let k = 0; k < 5; k++) {
      if (k) {
        await page.evaluate(() => {
          document.activeElement.blur()
          document.querySelector('.view[data-active="true"] .pdf-container').scrollTop = 0
        })
        await page.waitForFunction(
          () => window.__pdfForm.idleMs() > 200 && !document.querySelector('.view[data-active="true"] .page[data-page-number="51"]') && document.querySelector('.view[data-active="true"] .page[data-page-number="1"][data-loaded="true"] canvas.page-base'),
          null,
          { timeout: 20000 },
        )
      }
      jumps.push(
        await page.evaluate(async () => {
          const button = [...document.querySelectorAll('.view[data-active="true"] button')].find((b) => b.textContent?.trim() === 'Next empty')
          if (!button) throw Error('Missing Next empty')
          const start = performance.now()
          button.click()
          const deadline = start + 15000
          const arrived = () => document.activeElement?.classList.contains('form-field') && document.activeElement.closest('.page[data-page-number="51"]')
          while (!arrived()) {
            if (performance.now() > deadline) throw Error('Next empty did not reach page 51')
            await new Promise((r) => requestAnimationFrame(r))
          }
          return performance.now() - start
        }),
      )
    }
    const nextEmptyMs = [...jumps].sort((a, b) => a - b)[2]
    // Fill five text fields on page 51 in turn (Tab leaves each one and saves it). Each recount
    // is timed on its own, once page 51 has drawn and the worker has finished what it had. The
    // page's redraw and its annotations, which the count waits for, reach the worker together and
    // run in either order, so the fastest of the five is the recount's own time.
    await page.waitForSelector('.view[data-active="true"] .page[data-page-number="51"][data-loaded="true"] canvas.page-base', { timeout: 15000 })
    const before = await page.evaluate(() => ({ ...window.__pdfForm.requests }))
    const recounts = []
    let after = before
    for (let k = 0; k < 5; k++) {
      await page.waitForFunction(() => window.__pdfForm.idleMs() > 200, null, { timeout: 20000 })
      await page.keyboard.type(`Filled in by the benchmark ${k + 1}`)
      await page.keyboard.press('Tab')
      await page.waitForFunction((text) => window.__pdfForm.seen[text], count(452 + k), { timeout: 30000 })
      const seen = await page.evaluate((text) => ({ ms: window.__pdfForm.seen[text].at - window.__fieldLeftAt, requests: window.__pdfForm.seen[text].requests }), count(452 + k))
      recounts.push(seen.ms)
      after = seen.requests
    }
    const recountMs = Math.min(...recounts)
    const recountRequests = (after.annotations ?? 0) + (after.formFields ?? 0) - (before.annotations ?? 0) - (before.formFields ?? 0)
    const editMT = await finishProbe(page)
    const mainThread = summarizeMainThread({ open: openMT, edit: editMT })
    console.log(JSON.stringify({ type, file, appMs, firstPaintMs, formReadyMs, formRequests, nextEmptyMs, jumps, recountMs, recounts, recountRequests, requests: await page.evaluate(() => window.__pdfForm.requests), mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'pdf-zoom') {
    // Above the whole-page resolution, zoom stretches the old drawing until sharp tiles arrive.
    const file = target ?? `${root}generated/normal-paper.pdf`
    await open(page, file)
    await page.waitForSelector('.page[data-page-number="1"][data-loaded="true"] canvas.page-base', { timeout: 60000 })
    const zoomMs = await page.evaluate(async () => {
      const scroller = document.querySelector('.view[data-active="true"] .pdf-container')
      const paper = scroller.querySelector('.page[data-page-number="1"]')
      const view = scroller.getBoundingClientRect()
      const x = view.left + view.width / 2
      const y = view.top + view.height / 2
      const dpr = Math.min(devicePixelRatio, 2)
      // A tile from the previous zoom can still cover the centre, but at the wrong resolution.
      const sharp = () =>
        [...paper.querySelectorAll('canvas.page-tile')].some((tile) => {
          const r = tile.getBoundingClientRect()
          return r.left <= x && r.right > x && r.top <= y && r.bottom > y && Math.abs(r.width * dpr - tile.width) < 2
        })
      const waitForTile = async (before) => {
        const start = performance.now()
        do {
          await new Promise(requestAnimationFrame)
          if (performance.now() - start > 10000) throw Error('The zoomed page did not sharpen')
        } while (paper.offsetWidth === before || !sharp())
      }
      // Six wheel notches reach the tiled range even at 1x. Time one more step from the zoom bar.
      const width = paper.offsetWidth
      for (let i = 0; i < 6; i++) {
        scroller.dispatchEvent(new WheelEvent('wheel', { ctrlKey: true, deltaY: -100, clientX: x, clientY: y, cancelable: true }))
      }
      await waitForTile(width)
      const before = paper.offsetWidth
      const button = document.querySelector('.view[data-active="true"] button[aria-label^="Zoom in"]')
      const start = performance.now()
      button.click()
      await waitForTile(before)
      return performance.now() - start
    })
    console.log(JSON.stringify({ type, file, zoomMs, errors: logs, failures }, null, 2))
  } else if (type === 'pdf-reviewed') {
    // A normal tagged paper with notes, comments and attached files: open it, let the check of
    // every page finish, and pick a note on the page in view.
    const file = target ?? `${root}generated/reviewed-paper.pdf`
    await watchPdfWorker(page)
    await resetProbe(page)
    const openedAt = await page.evaluate(() => performance.now())
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas.page-base', { timeout: 60000 })
    const firstPaintMs = performance.now() - tOpen
    await pdfWorkerIdle(page)
    const checkedMs = (await page.evaluate(() => window.__pdfWorker.answeredAt())) - openedAt
    const pickMs = await page.evaluate(async () => {
      const times = []
      for (let i = 0; i < 5; i++) {
        const start = performance.now()
        document.querySelector('.view[data-active="true"] .page[data-page-number="1"] .annot-hit').dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, cancelable: true }))
        while (!document.querySelector('.annot-selection')) await new Promise(requestAnimationFrame)
        times.push(performance.now() - start)
        window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
        while (document.querySelector('.annot-selection')) await new Promise(requestAnimationFrame)
      }
      return times.sort((a, b) => a - b)[2]
    })
    const mainThread = summarizeMainThread({ open: await finishProbe(page) })
    console.log(JSON.stringify({ type, file, firstPaintMs, checkedMs, pickMs, mainThread, errors: logs, failures }, null, 2))
  } else if (type === 'pdf-comment') {
    // A normal paper with comments on every page: read it through, so every page's comments have
    // been looked at, delete a highlight, undo that, delete it for good, and save. With --edit,
    // edit a comment and save again.
    const file = target ?? `${root}generated/reviewed-paper.pdf`
    await watchPdfWorker(page)
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas.page-base', { timeout: 60000 })
    const pages = await page.evaluate(async () => {
      const scroller = document.querySelector('.view[data-active="true"] .pdf-container')
      const all = [...document.querySelectorAll('.view[data-active="true"] .canvas-bar .faint')].map((el) => Number(/^\/ (\d+)$/.exec(el.textContent.trim())?.[1])).find(Boolean)
      for (let n = 1; n <= all; n++) {
        // Only pages near the window are there.
        scroller.scrollTop = ((n - 1) / all) * scroller.scrollHeight
        const start = performance.now()
        while (!scroller.querySelector(`.page[data-page-number="${n}"] .annot-hit`)) {
          if (performance.now() - start > 10000) throw Error(`The comments on page ${n} didn’t show`)
          await new Promise(requestAnimationFrame)
        }
      }
      scroller.scrollTop = 0
      return all
    })
    await pdfWorkerIdle(page)
    await resetProbe(page)
    /** Do something, and time it until the worker has answered everything it led to. */
    const timed = async (act) => {
      const start = await page.evaluate(() => performance.now())
      await act()
      await pdfWorkerIdle(page)
      return (await page.evaluate(() => window.__pdfWorker.answeredAt())) - start
    }
    /** Click a highlight on page 1 whose comment has no replies: every build deletes those the same way. */
    const pick = async () => {
      const paper = await page.locator('.view[data-active="true"] .page[data-page-number="1"]').boundingBox()
      const unit = paper.width / 612
      await page.mouse.click(paper.x + 170 * unit, paper.y + (792 - 506) * unit)
      await page.waitForSelector('.view[data-active="true"] .page[data-page-number="1"] .annot-selection', { timeout: 10000 })
    }
    const middle = (xs) => [...xs].sort((a, b) => a - b)[xs.length >> 1]
    const deletes = []
    const undos = []
    for (let i = 0; i < 3; i++) {
      await pick()
      deletes.push(await timed(() => page.keyboard.press('Delete')))
      undos.push(await timed(() => page.keyboard.press('Control+z')))
    }
    await pick()
    await timed(() => page.keyboard.press('Delete'))
    const save = () =>
      page.evaluate(async () => {
        const start = performance.now()
        const ok = await window.__workspace.useWorkspace.getState().save()
        const { files, writes } = window.__fake
        if (!ok || !writes.length) throw Error('PDF save failed')
        return { saveMs: performance.now() - start, outputBytes: files.get(writes.at(-1).path).length }
      })
    const { saveMs, outputBytes } = await save()
    const actionsMT = await finishProbe(page)
    // Older builds can't change a comment, so a comparison leaves this out: --edit adds it.
    const extra = {}
    if (process.argv.includes('--edit')) {
      const card = page.locator('.view[data-active="true"] .annot-note')
      const note = page.locator('.view[data-active="true"] .page[data-page-number="2"] .annot-hit').first()
      await note.waitFor()
      await note.dispatchEvent('pointerdown')
      await card.getByRole('button', { name: 'Edit comment' }).click()
      await card.locator('textarea').fill('Changed by the benchmark')
      extra.editMs = await timed(() => page.keyboard.press('Control+Enter'))
      extra.savedAgainMs = (await save()).saveMs
    }
    const mainThread = summarizeMainThread({ actions: actionsMT })
    console.log(JSON.stringify({ type, file, pages, deleteMs: middle(deletes), undoMs: middle(undos), saveMs, outputBytes, ...extra, mainThread, errors: logs, failures }, null, 2))
  } else if (type === 'pdf-searchable') {
    // A normal scan, 20 pages of 450 words: wait until its text is read, with an instant stand-in for
    // the recognizer, then save a searchable copy. That uses the words already read.
    const file = target ?? `${root}generated/scanned-report.pdf`
    await page.evaluate(() => {
      window.pagesRead = 0
      window.__ocrFakeEngine = (input) => {
        window.pagesRead++
        const unit = input.width / 612
        const box = (x, y, w, h) => ({ x: x * unit, y: y * unit, w: w * unit, h: h * unit })
        const lines = Array.from({ length: 45 }, (_, l) => {
          const y = 60 + l * 15
          const words = Array.from({ length: 10 }, (_, w) => {
            const text = ['report', 'total', 'Quarterly', 'sales', 'café', `item${l}`, 'the', 'of', 'figures', `${l * w}`][w]
            const bbox = box(54 + w * 50, y, 44, 11)
            const base = bbox.y + bbox.h * 0.8
            return { text, bbox, baseline: base, baselineLine: { x0: bbox.x, y0: base, x1: bbox.x + bbox.w, y1: base + 1 }, orientedHeightPx: bbox.h, confidence: 95, rtl: false, fontSizePx: bbox.h }
          })
          return { text: words.map((w) => w.text).join(' '), bbox: box(54, y, 494, 11), confidence: 95, rtl: false, words }
        })
        const text = lines.map((l) => l.text).join('\n')
        const bbox = box(54, 60, 494, 671)
        return { pageIndex: 0, widthPx: input.width, heightPx: input.height, text, meanConfidence: 95, detectedRotation: 0, elapsedMs: 0, blocks: [{ bbox, confidence: 95, paragraphs: [{ text, bbox, confidence: 95, rtl: false, lines }] }] }
      }
    })
    const opened = performance.now()
    await open(page, file)
    // Reading stops for a moment between the batches of pages found to be scans.
    await page.waitForFunction(() => window.pagesRead === 20 && !/Reading scans/.test(document.body.innerText), null, { timeout: 60000, polling: 20 })
    const readMs = performance.now() - opened
    const button = page.getByRole('button', { name: 'Save searchable copy…' })
    const result = { textCopy: null }
    if (await button.count()) {
      await resetProbe(page)
      let copyPeakMb = 0
      const sampler = setInterval(() => (copyPeakMb = Math.max(copyPeakMb, pageMemoryMb())), 50)
      result.textCopy = true
      Object.assign(result, await button.evaluate(async (el) => {
        const path = '/tmp/perf-searchable.pdf'
        window.__fake.savePath = path
        const start = performance.now()
        el.click()
        while (!window.__fake.files.has(path)) {
          if (performance.now() - start > 60000) throw Error('No copy was saved')
          await new Promise((r) => setTimeout(r, 4))
        }
        if (window.pagesRead !== 20) throw Error('Pages were read twice')
        return { copyMs: performance.now() - start, outputBytes: window.__fake.files.get(path).length }
      }))
      clearInterval(sampler)
      result.copyPeakMb = copyPeakMb || null
      result.mainThread = summarizeMainThread({ copy: await finishProbe(page) })
    }
    console.log(JSON.stringify({ type, file, readMs, ...result, errors: logs, failures }, null, 2))
  } else if (type === 'pdf-layers') {
    // A normal paper with layers: open it, duplicate a page and undo that a few times, keep one
    // copy, save, and flatten.
    const file = target ?? `${root}generated/layered-paper.pdf`
    await page.evaluate(() => {
      const s = window.__workspace.useWorkspace.getState()
      if (!s.rightOpen.pdf) s.toggleRight('pdf')
    })
    await watchPdfWorker(page)
    const t0 = performance.now()
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas.page-base', { timeout: 60000 })
    const firstPaintMs = performance.now() - t0
    await pdfWorkerIdle(page)
    await resetProbe(page)
    /** Do something, and time it until the document has `pages` and the worker has drawn them. */
    const timed = async (pages, act) => {
      const start = await page.evaluate(() => performance.now())
      await act()
      await page.locator('.view[data-active="true"] .canvas-bar').getByText(`/ ${pages}`, { exact: true }).waitFor({ timeout: 15000 })
      await pdfWorkerIdle(page)
      return (await page.evaluate(() => window.__pdfWorker.answeredAt())) - start
    }
    const middle = (xs) => [...xs].sort((a, b) => a - b)[xs.length >> 1]
    const duplicate = () => timed(13, () => page.locator('.view[data-active="true"]').getByRole('button', { name: 'Duplicate', exact: true }).click())
    const duplicates = []
    for (let i = 0; i < 3; i++) {
      duplicates.push(await duplicate())
      await timed(12, () => page.keyboard.press('Control+z'))
    }
    await duplicate()
    const { saveMs, outputBytes } = await page.evaluate(async () => {
      const start = performance.now()
      const ok = await window.__workspace.useWorkspace.getState().save()
      const { files, writes } = window.__fake
      if (!ok || !writes.length) throw Error('PDF save failed')
      return { saveMs: performance.now() - start, outputBytes: files.get(writes.at(-1).path).length }
    })
    const flattenMs = await page.evaluate(async () => {
      const start = performance.now()
      await [...window.__pdfEngines].at(-1).call('flatten', [])
      return performance.now() - start
    })
    const mainThread = summarizeMainThread({ actions: await finishProbe(page) })
    console.log(JSON.stringify({ type, file, firstPaintMs, duplicateMs: middle(duplicates), saveMs, flattenMs, outputBytes, mainThread, errors: logs, failures }, null, 2))
  } else if (type === 'pdf-select') {
    // A normal paper: open it, wait for its text, scroll to the middle, and drag a selection down
    // a column and into the next. Works with any build: the old text layer or the new one.
    const file = target ?? `${root}generated/normal-paper.pdf`
    const TEXT = '.text-layer span[data-run], .text-layer[data-ready]'
    if (warm) await page.waitForTimeout(3000)
    await resetProbe(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas.page-base', { timeout: 60000 })
    const firstPaintMs = performance.now() - tOpen
    await page.waitForSelector(`.view[data-active="true"] ${TEXT.split(', ').map((s) => `.page[data-page-number="1"] ${s}`).join(', ')}`, { timeout: 30000 })
    const textMs = performance.now() - tOpen
    const openMT = await finishProbe(page)

    // Scroll halfway and time until a page in view can be selected.
    await resetProbe(page)
    const scrollMs = await page.evaluate(async (TEXT) => {
      const scroller = document.querySelector('.view[data-active="true"] .pdf-container')
      const t = performance.now()
      scroller.scrollTop = scroller.scrollHeight * 0.5
      const view = scroller.getBoundingClientRect()
      const ready = () =>
        [...scroller.querySelectorAll('.page')].some((page) => {
          const r = page.getBoundingClientRect()
          return r.top < view.bottom && r.bottom > view.top && page.querySelector(TEXT)
        })
      while (!ready() && performance.now() - t < 10000) await new Promise((r) => requestAnimationFrame(r))
      return ready() ? performance.now() - t : null
    }, TEXT)
    const scrollMT = await finishProbe(page)

    // A drag from the top of the left column of the page in view, down it and across into the
    // right column, in 40 moves.
    const spot = await page.evaluate(() => {
      const scroller = document.querySelector('.view[data-active="true"] .pdf-container')
      const view = scroller.getBoundingClientRect()
      const page = [...scroller.querySelectorAll('.page')].find((p) => {
        const r = p.getBoundingClientRect()
        return r.top >= view.top - 1 && r.top < view.top + view.height / 2
      }) ?? [...scroller.querySelectorAll('.page')].find((p) => p.getBoundingClientRect().bottom > view.top + 100)
      page.scrollIntoView({ block: 'start' })
      const r = page.getBoundingClientRect()
      return { x: r.x, y: r.y, u: r.width / 612, bottom: Math.min(r.bottom, view.bottom) }
    })
    await page.waitForTimeout(300)
    const at = (x, y) => ({ x: spot.x + x * spot.u, y: Math.min(spot.bottom - 4, spot.y + (792 - y) * spot.u) })
    const from = at(56, 740)
    await resetProbe(page)
    const tSelect = performance.now()
    await page.mouse.move(from.x, from.y)
    await page.mouse.down()
    for (let i = 1; i <= 40; i++) {
      // Down the left column for 30 moves, then across into the right one.
      const p = i <= 30 ? at(200, 740 - (i / 30) * 300) : at(200 + ((i - 30) / 10) * 250, 440)
      await page.mouse.move(p.x, p.y)
    }
    await page.mouse.up()
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
    const selectMs = performance.now() - tSelect
    const selectMT = await finishProbe(page)
    const heapMb = await page.evaluate(() => (performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null))
    const mainThread = summarizeMainThread({ open: openMT, scroll: scrollMT, select: selectMT })
    if (scrollMs == null) failures.push('no page in view could be selected after scrolling')
    console.log(JSON.stringify({ type, file, warm, appMs, firstPaintMs, textMs, scrollMs, selectMs, heapMb, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'xlsx-pdf' || type === 'xlsx-pdf-heights') {
    const file = target ?? `${root}generated/normal-sheet.xlsx`
    await open(page, file)
    await page.waitForSelector('.sg-cells > *', { timeout: 30000 })
    const stats = await page.evaluate(async (resize) => {
      const { convert, PdfEngine, pdfText } = await window.__loadPdfOcrTestApi()
      const { activeId } = window.__workspace.useWorkspace.getState()
      const e = window.__sheets
      e.run({ cmd: 'input', sheet: 0, row: 0, col: 0, text: 'Draft' })
      if (resize) {
        for (const row of [0, 31, 67]) e.run({ cmd: 'rowHeight', sheet: 0, row, px: 55 })
        if (!e.geometryOf(0).info.heights.length) throw new Error('Row resize did not apply')
      }
      const rows = e.geometryOf(0).info.content[0]
      window.__fake.savePath = '/draft.pdf'
      const phase = await window.__perfProbe.measure(() => convert.convertAndDeliver(activeId, 'pdf', 'save'))
      const bytes = window.__fake.files.get('/draft.pdf')
      if (!phase.result || !bytes?.length) throw new Error('Spreadsheet PDF was not saved')
      // Check the delivered file, not the input grid. Keep PDFium and text extraction outside the timer.
      const reader = await PdfEngine.create()
      try {
        const { pages } = await reader.call('open', [bytes.slice().buffer, ''])
        const text = async ({ key, width, height }) =>
          pdfText.textOf(pdfText.buildPageText(await reader.call('glyphs', [key]), [], width, height))
        if (pages.length < 2 || !(await text(pages[0])).includes('Draft') || !(await text(pages.at(-1))).includes(String(rows * 97 + 20))) {
          throw new Error('Spreadsheet PDF lost the unsaved edit or the last cell')
        }
        return { exportMs: phase.ms, pages: pages.length, outputBytes: bytes.length, mainThread: phase.mainThread }
      } finally {
        reader.destroy()
      }
    }, type === 'xlsx-pdf-heights')
    console.log(JSON.stringify({ type, file, appMs, ...stats, mainThread: summarizeMainThread({ export: stats.mainThread }), errors: logs, failures }, null, 2))
  } else if (type === 'xlsx-print') {
    const file = target ?? `${root}generated/print-sheet.xlsx`
    await open(page, file)
    await page.waitForSelector('.sg-cells > *', { timeout: 30000 })
    let printPeakMb = 0
    const sampler = process.platform === 'linux' ? setInterval(() => (printPeakMb = Math.max(printPeakMb, pageMemoryMb())), 50) : null
    const stats = await page.evaluate(async () => {
      const { useWorkspace, getEditor } = window.__workspace
      const editor = getEditor(useWorkspace.getState().activeId)
      if (!editor.print) return { prints: null }
      const rows = window.__sheets.geometryOf(0).info.content[0]
      window.print = () => {}
      const phase = await window.__perfProbe.measure(() => editor.print())
      const pages = document.querySelectorAll('#print-root .print-page')
      if (pages.length < 2 || !pages[pages.length - 1].textContent.includes(String(rows * 97 + 20))) throw new Error('The printed pages lost the last cell')
      return { prints: true, printMs: phase.ms, pages: pages.length, mainThread: phase.mainThread }
    }).finally(() => clearInterval(sampler))
    console.log(JSON.stringify({ type, file, appMs, ...stats, ...(printPeakMb ? { printPeakMb } : {}), mainThread: stats.mainThread ? summarizeMainThread({ print: stats.mainThread }) : null, errors: logs, failures }, null, 2))
  } else if (type === 'xlsx-markdown') {
    const file = target ?? `${root}generated/normal-sheet.xlsx`
    await open(page, file)
    await page.waitForSelector('.sg-cells > *', { timeout: 30000 })
    const stats = await page.evaluate(async () => {
      const { convert } = await window.__loadPdfOcrTestApi()
      const { activeId } = window.__workspace.useWorkspace.getState()
      const e = window.__sheets
      e.run({ cmd: 'input', sheet: 0, row: 0, col: 0, text: 'New|draft' })
      let copied
      Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: async (s) => { copied = s } } })
      const copy = await window.__perfProbe.measure(() => convert.copyTabAsMarkdown(activeId))
      if (!copied?.startsWith('| New\\|draft | 99 |') || !copied.endsWith(`| ${e.geometryOf(0).info.content[0] * 97 + 20} |\n`)) {
        throw new Error('Copy as Markdown lost the edited first cell or the last row')
      }
      return { copyMs: copy.ms, outputBytes: copied.length, copy: copy.mainThread }
    })
    const { copy, ...metrics } = stats
    console.log(JSON.stringify({ type, file, appMs, ...metrics, mainThread: summarizeMainThread({ copy }), errors: logs, failures }, null, 2))
  } else if (type === 'formula-csv') {
    const file = target ?? `${root}generated/cached-formulas.xlsx`
    const stats = await page.evaluate(async (file) => {
      const { convertClient } = await window.__loadPdfOcrTestApi()
      const response = await fetch(`/__fs?path=${encodeURIComponent(file)}`)
      const bytes = new Uint8Array(await response.arrayBuffer())
      const csv = await window.__perfProbe.measure(() => convertClient.convertDocumentOffThread(bytes, 'cached-formulas.xlsx', 'csv'))
      const text = new TextDecoder().decode(csv.result)
      if (!text.startsWith('2\r\n2\r\n3\r\n4\r\n3\r\n') || !text.endsWith('3\r\n20000\r\n')) {
        throw Error('CSV lost a calculated or cached result')
      }
      return { csvMs: csv.ms, mainThread: csv.mainThread }
    }, file)
    console.log(JSON.stringify({ type, file, appMs, ...stats, mainThread: summarizeMainThread({ csv: stats.mainThread }), errors: logs, failures }))
  } else if (type === 'xlsx-csv') {
    const file = target ?? `${root}generated/normal-sheet.xlsx`
    await open(page, file)
    await page.waitForSelector('.sg-cells > *', { timeout: 30000 })
    const stats = await page.evaluate(async () => {
      const { convert } = await window.__loadPdfOcrTestApi()
      const ws = window.__workspace.useWorkspace.getState()
      const tab = ws.tabs.find((t) => t.id === ws.activeId)
      const e = window.__sheets
      e.run({ cmd: 'input', sheet: 0, row: 0, col: 0, text: 'New, draft' })
      const csv = await window.__perfProbe.measure(() => convert.convertTab(tab, 'csv'))
      const text = new TextDecoder().decode(csv.result.bytes)
      if (!text.startsWith('"New, draft",99,') || !text.endsWith(`${e.geometryOf(0).info.content[0] * 97 + 20}\r\n`)) {
        throw new Error('CSV did not include the edited first cell and the last row')
      }
      return { csvMs: csv.ms, outputBytes: csv.result.bytes.length, mainThread: csv.mainThread }
    })
    console.log(JSON.stringify({ type, file, appMs, ...stats, mainThread: summarizeMainThread({ csv: stats.mainThread }), errors: logs, failures }, null, 2))
  } else if (type === 'xlsx' || type === 'excel-xlsx') {
    // excel-xlsx: a workbook as Excel saves it (row attributes, a shared string table), typing
    // text, so saving adds a shared string.
    const excel = type === 'excel-xlsx'
    const file = target ?? `${root}generated/${excel ? 'excel-sheet' : 'large-sheet'}.xlsx`
    if (warm) await page.waitForTimeout(3000)
    await resetProbe(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForFunction(() => window.__sheets, null, { timeout: 30000 })
    const readyMs = performance.now() - tOpen
    await page.waitForSelector('.sg-cells > *', { timeout: 30000 })
    const firstPaintMs = performance.now() - tOpen
    const openMT = await finishProbe(page)
    const stats = await page.evaluate(async (excel) => {
      const e = window.__sheets
      const probe = window.__perfProbe
      const st = e.state
      const g = e.geometryOf(st.sheet)
      const nextTick = () => new Promise((r) => setTimeout(r, 0))
      // Time the styled sheet through the grid commit and layout. The synchronous
      // command alone ends before React has painted the changed cell.
      const cells = document.querySelector('.view[data-active="true"] .sg-cells')
      const painted = (expected) => new Promise((resolve, reject) => {
        const observer = new MutationObserver(() => {
          if (!cells.textContent.includes(expected)) return
          observer.disconnect()
          clearTimeout(timeout)
          cells.getBoundingClientRect()
          resolve(performance.now())
        })
        const timeout = setTimeout(() => {
          observer.disconnect()
          reject(Error(`Grid did not paint ${expected}`))
        }, 5000)
        observer.observe(cells, { childList: true, characterData: true, subtree: true })
      })
      const edits = []
      const typingPhase = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 30; i++) {
          const commit = excel && painted(`Note ${i}`)
          const t = performance.now()
          e.run({ cmd: 'input', sheet: st.sheet, row: st.focus[0], col: st.focus[1], text: excel ? `Note ${i}` : '1' })
          runs.push(performance.now() - t)
          if (commit) edits.push((await commit) - t)
          await nextTick()
        }
        return runs
      })
      // Move past the buffer on every step. Wait for a new order number near
      // the bottom of the viewport before starting the next scroll.
      const rapid = excel && await probe.measure(async () => {
        const box = cells.closest('.sg-scroller')
        const times = []
        for (let row = 32; row <= 384; row += 32) {
          const top = g.y(row)
          const last = g.rowAt(top + box.clientHeight)
          const commit = painted(`SO-${String(last).padStart(6, '0')}`)
          const t = performance.now()
          box.scrollTop = top
          times.push((await commit) - t)
        }
        return times.sort((a, b) => a - b)
      })
      const scrollPhase = await probe.measure(async () => {
        const box = document.querySelector('.view[data-active="true"] .sg-scroller')
        if (!box) return null
        // Two frames can pass before the cells scrolled to are drawn, so wait for those too.
        let stop
        const drawn = new Promise((resolve, reject) => {
          const observer = new MutationObserver(() => resolve())
          const timeout = setTimeout(() => reject(Error('Grid did not draw the cells scrolled to')), 5000)
          stop = () => (observer.disconnect(), clearTimeout(timeout))
          observer.observe(cells, { childList: true, subtree: true })
        })
        const t = performance.now()
        box.scrollTop = box.scrollHeight * 0.5
        await Promise.all([drawn, new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))]).finally(stop)
        return box.scrollTop > 0 ? performance.now() - t : null
      })
      const savePhase = await probe.measure(() => e.save())
      return {
        ...(excel && {
          editPaintMs: edits.sort((a, b) => a - b)[Math.floor(edits.length / 2)],
          scrollPaintMs: rapid.result[Math.floor(rapid.result.length / 2)],
        }),
        rows: g.info.rows,
        cols: g.info.cols,
        keyRuns: typingPhase.result,
        scrollMs: scrollPhase.result,
        saveMs: savePhase.ms,
        savedBytes: savePhase.result.byteLength,
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
        phases: {
          ...(excel && { rapidScroll: rapid.mainThread }),
          typing: typingPhase.mainThread,
          scroll: scrollPhase.mainThread,
          save: savePhase.mainThread,
        },
      }
    }, excel)
    if (stats.scrollMs == null) failures.push('the spreadsheet did not scroll')
    const { phases, keyRuns, ...others } = stats
    const rest = { ...others, ...keyTimes(keyRuns) }
    const mainThread = summarizeMainThread({ open: openMT, ...phases })
    budget('ready', readyMs, 'PERF_BUDGET_OPEN_MS')
    budget('first paint', firstPaintMs, 'PERF_BUDGET_PAINT_MS')
    budget('median key', rest.medianKeyMs, 'PERF_BUDGET_KEY_MS')
    console.log(JSON.stringify({ type, file, warm, appMs, readyMs, firstPaintMs, ...rest, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'markdown-find') {
    const file = target ?? `${root}generated/large-notes.md`
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .md-body h1')
    await page.evaluate(() => {
      const ws = window.__workspace
      ws.getEditor(ws.useWorkspace.getState().activeId).find()
    })
    const bar = page.locator('.view[data-active="true"] .find-bar')
    await bar.locator('input').waitFor()
    await resetProbe(page)
    const query = 'mdtoken'
    // Typed inside the page: through Playwright, each key's round trip took longer than the search
    // and swung with whatever the note was still drawing. Emptying the note's index in between, as
    // closing Find does, makes every round read the note again.
    const rounds = []
    for (let k = 0; k < 5; k++) {
      if (k) {
        await page.keyboard.press('Escape')
        await bar.waitFor({ state: 'detached' })
        await page.evaluate(() => {
          const ws = window.__workspace
          ws.getEditor(ws.useWorkspace.getState().activeId).find()
        })
        await bar.locator('input').waitFor()
      }
      rounds.push(
        await bar.locator('input').evaluate(async (input, query) => {
          const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set
          const type = (text) => {
            set.call(input, text)
            input.dispatchEvent(new Event('input', { bubbles: true }))
          }
          type('')
          await new Promise((r) => requestAnimationFrame(() => setTimeout(r, 0)))
          const start = performance.now()
          for (let i = 1; i <= query.length; i++) {
            type(query.slice(0, i))
            await null
          }
          return performance.now() - start
        }, query),
      )
    }
    const queryMs = middle(rounds)
    const count = await bar.locator('.count').textContent()
    if (!count.endsWith(' of 120')) throw Error(`Unexpected Markdown Find count: ${count}`)
    // Walk back through the end of the note, then forward through the wrap.
    const navigationMs = await bar.evaluate((el) => {
      const prev = el.querySelector('button[aria-label^="Previous"]')
      const next = el.querySelector('button[aria-label^="Next"]')
      const start = performance.now()
      for (let i = 0; i < 12; i++) prev.click()
      for (let i = 0; i < 12; i++) next.click()
      return performance.now() - start
    })
    const mainThread = summarizeMainThread({ find: await finishProbe(page) })
    if (await page.evaluate(() => window.getSelection()?.toString()) !== query) throw Error('Markdown Find did not select its match')
    console.log(JSON.stringify({ type, file, appMs, queryMs, navigationMs, mainThread, errors: logs, failures }, null, 2))
  } else if (type === 'xlsx-layout') {
    const file = target ?? `${root}generated/large-sheet.xlsx`
    if (warm) await page.waitForTimeout(3000)
    await resetProbe(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForFunction(() => window.__sheets, null, { timeout: 30000 })
    const readyMs = performance.now() - tOpen
    await page.waitForSelector('.sg-cells > *', { timeout: 30000 })
    const firstPaintMs = performance.now() - tOpen
    const openMT = await finishProbe(page)
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      const probe = window.__perfProbe
      const nextTick = () => new Promise((r) => setTimeout(r, 0))
      const median = (arr) => {
        const s = [...arr].sort((a, b) => a - b)
        return s[Math.floor(s.length / 2)]
      }

      const resizePhase = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 3; i++) {
          let t = performance.now()
          e.run({ cmd: 'columnWidth', sheet: 0, col: i, px: 120 + i * 10 })
          runs.push(performance.now() - t)
          e.doc.recoveryStart()
          await nextTick()
          t = performance.now()
          e.run({ cmd: 'rowHeight', sheet: 0, row: i, px: 28 + i * 4 })
          runs.push(performance.now() - t)
          if (i < 2) e.doc.recoveryStart()
          await nextTick()
        }
        return runs
      })

      // Measure a single crash-recovery WAL delta after one row resize (matches the app's idle checkpoint).
      const recoveryPhase = await probe.measure(() => e.doc.recoveryTake() ?? '')

      const mergePhase = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 3; i++) {
          const range = { r0: i * 2, c0: 21, r1: i * 2 + 1, c1: 22 }
          let t = performance.now()
          e.run({ cmd: 'merge', sheet: 0, range })
          runs.push(performance.now() - t)
          e.doc.recoveryStart()
          await nextTick()
          t = performance.now()
          e.run({ cmd: 'merge', sheet: 0, range })
          runs.push(performance.now() - t)
          e.doc.recoveryStart()
          await nextTick()
        }
        return runs
      })

      const sheetTabPhase = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 2; i++) {
          let t = performance.now()
          e.run({ cmd: 'addSheet' })
          runs.push(performance.now() - t)
          e.doc.recoveryStart()
          await nextTick()
          const last = e.sheets.length - 1
          t = performance.now()
          e.run({ cmd: 'moveSheet', from: last, to: 0 })
          runs.push(performance.now() - t)
          e.doc.recoveryStart()
          await nextTick()
          t = performance.now()
          e.run({ cmd: 'undo' })
          runs.push(performance.now() - t)
          e.doc.recoveryStart()
          await nextTick()
          t = performance.now()
          e.run({ cmd: 'undo' })
          runs.push(performance.now() - t)
          e.doc.recoveryStart()
          await nextTick()
        }
        return runs
      })

      return {
        resizeMedianMs: median(resizePhase.result),
        mergeMedianMs: median(mergePhase.result),
        sheetTabMedianMs: median(sheetTabPhase.result),
        recoveryTakeMs: recoveryPhase.ms,
        recoveryBytes: recoveryPhase.result.length,
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
        phases: {
          resize: resizePhase.mainThread,
          merge: mergePhase.mainThread,
          sheetTab: sheetTabPhase.mainThread,
          recovery: recoveryPhase.mainThread,
        },
      }
    })
    const { phases, ...rest } = stats
    const mainThread = summarizeMainThread({ open: openMT, ...phases })
    console.log(JSON.stringify({ type, file, warm, appMs, readyMs, firstPaintMs, ...rest, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'xlsx-find') {
    // Typing in Find in a big sheet. The first letter looks through every cell and matches many of
    // them, and the others narrow that down, so they're timed apart.
    const file = target ?? `${root}generated/large-export.csv`
    await open(page, file)
    await page.waitForSelector('.sg-cells > *', { timeout: 60000 })
    await page.evaluate(() => {
      const ws = window.__workspace
      ws.getEditor(ws.useWorkspace.getState().activeId).find()
    })
    const bar = page.locator('.view[data-active="true"] .find-bar')
    await bar.locator('input').waitFor()
    await resetProbe(page)
    const stats = await bar.evaluate(async (bar) => {
      const input = bar.querySelector('input')
      const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set
      const frame = () => new Promise((r) => requestAnimationFrame(() => setTimeout(r, 0)))
      const type = async (text) => {
        const start = performance.now()
        set.call(input, text)
        input.dispatchEvent(new Event('input', { bubbles: true }))
        await null
        bar.getBoundingClientRect()
        const ms = performance.now() - start
        await frame()
        return ms
      }
      const first = [], later = []
      let counts
      for (let round = 0; round < 7; round++) {
        await type('')
        counts = []
        for (let i = 1; i <= 4; i++) {
          ;(i === 1 ? first : later).push(await type('1234'.slice(0, i)))
          counts.push(Number(bar.querySelector('.count').textContent.split(' of ')[1]))
        }
      }
      return { first, later, counts, selected: window.__sheets.cell.display }
    })
    const mainThread = summarizeMainThread({ find: await finishProbe(page) })
    const { first, later, counts, selected } = stats
    if (counts.some((n, i) => !(n > 0) || n > counts[i - 1]) || !selected.includes('1234')) throw Error(`Find went wrong: ${counts}, on ${selected}`)
    console.log(JSON.stringify({ type, file, firstLetterMs: middle(first), laterLetterMs: middle(later), counts, mainThread, errors: logs, failures }, null, 2))
  } else if (type === 'office-password') {
    // A workbook protected with a password: from Unlock until its cells show, and saving it, which
    // protects it again. Both hash the password 100,000 times, in a worker. Main may not know how to
    // protect one yet, and then the file it saves here opens without asking.
    const file = target ?? `${root}generated/normal-sheet.xlsx`
    const bytes = [...readFileSync(file)]
    const cells = page.locator('.view[data-active="true"] .sg-cells > *').first()
    await page.evaluate(async (bytes) => {
      const ws = window.__workspace.useWorkspace.getState()
      ws.openUnsaved(new Uint8Array(bytes), 'protected.xlsx', { password: 'perf' })
    }, bytes)
    await cells.waitFor()
    await page.evaluate(async () => {
      const ws = window.__workspace.useWorkspace.getState()
      if (!(await ws.save(undefined, { to: '/tmp/protected.xlsx' }))) throw Error('It was not saved')
      await ws.closeTab()
    })
    const known = await page.evaluate(() => window.__fake.files.get('/tmp/protected.xlsx')[0] === 0xd0)
    if (!known) {
      console.log(JSON.stringify({ type, file, unlocks: null, errors: logs, failures }, null, 2))
    } else {
      const unlocks = [], savings = []
      let unlockPeakMb = 0
      const sampler = process.platform === 'linux' ? setInterval(() => (unlockPeakMb = Math.max(unlockPeakMb, pageMemoryMb())), 50) : null
      await resetProbe(page)
      for (let round = 0; round < 7; round++) {
        await open(page, '/tmp/protected.xlsx')
        const box = page.locator('.view[data-active="true"] .center-state .dialog')
        await box.locator('input').fill('perf')
        unlocks.push(await box.locator('button').evaluate(async (button) => {
          const start = performance.now()
          button.click()
          while (!document.querySelector('.view[data-active="true"] .sg-cells > *')) {
            if (performance.now() - start > 30000) throw Error('It did not open')
            await new Promise((r) => requestAnimationFrame(r))
          }
          return performance.now() - start
        }))
        savings.push(await page.evaluate(async (round) => {
          window.__sheets.run({ cmd: 'input', sheet: 0, row: 2, col: 1, text: String(round) })
          const start = performance.now()
          if (!(await window.__workspace.useWorkspace.getState().save())) throw Error('It was not saved')
          return performance.now() - start
        }, round))
        if (!(await page.evaluate(() => window.__fake.files.get('/tmp/protected.xlsx')[0] === 0xd0))) throw Error('It lost its password')
        await page.evaluate(() => window.__workspace.useWorkspace.getState().closeTab())
      }
      clearInterval(sampler)
      const mainThread = summarizeMainThread({ rounds: await finishProbe(page) })
      console.log(JSON.stringify({ type, file, unlocks: unlocks.length, unlockMs: middle(unlocks), saveMs: middle(savings), ...(unlockPeakMb ? { unlockPeakMb } : {}), mainThread, errors: logs, failures }, null, 2))
    }
  } else if (type === 'xlsx-sparse-cf-styles') {
    const file = target ?? `${root}generated/sparse-cf-styles.xlsx`
    if (warm) await page.waitForTimeout(3000)
    await resetProbe(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForFunction(() => window.__sheets, null, { timeout: 30000 })
    const readyMs = performance.now() - tOpen
    await page.waitForSelector('.sg-cells > *', { timeout: 30000 })
    const firstPaintMs = performance.now() - tOpen
    const openMT = await finishProbe(page)
    const stats = await page.evaluate(async () => {
      const e = window.__sheets
      const probe = window.__perfProbe
      const nextTick = () => new Promise((r) => setTimeout(r, 0))
      const median = (arr) => {
        const s = [...arr].sort((a, b) => a - b)
        return s[Math.floor(s.length / 2)]
      }

      // 1. Sparse grid geometry: resize rows on a 200,000-row sparse sheet and query far offsets.
      const g0 = e.geometryOf(0)
      if (g0.info.rows < 200000) throw Error(`Expected >= 200000 rows, got ${g0.info.rows}`)
      const sparseResizePhase = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 8; i++) {
          const prevY = e.geometryOf(0).y(199999)
          const t = performance.now()
          e.run({ cmd: 'rowHeight', sheet: 0, row: 3 + i, px: 34 + i * 2 })
          const g = e.geometryOf(0)
          const nextY = g.y(199999)
          const hit = g.rowAt(nextY + 5)
          runs.push(performance.now() - t)
          if (nextY <= prevY || hit !== 199999) throw Error(`Sparse geometry mismatch: nextY=${nextY}, prevY=${prevY}, hit=${hit}`)
          await nextTick()
        }
        return runs
      })

      // 2. Conditional formatting targeted invalidation + pre-parsed CFVO: edit outside CF ranges
      //    and repaint the CF-heavy viewport.
      const cfPhase = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 15; i++) {
          const t = performance.now()
          e.run({ cmd: 'input', sheet: 0, row: 2 + (i % 5), col: 8, text: `note-${i}` })
          e.paint(0, 0, 45, 0, 10)
          runs.push(performance.now() - t)
          await nextTick()
        }
        return runs
      })

      // 3. StyleSheet hash-map deduplication: apply 250 distinct styles then re-apply all 250.
      const bulkStylePhase = await probe.measure(() => {
        const patches = []
        for (let i = 0; i < 250; i++) {
          const hex = (((0x20 + ((i * 23) % 0xd0)) << 16) | ((0x30 + ((i * 41) % 0xc0)) << 8) | (0x40 + ((i * 59) % 0xb0)))
            .toString(16)
            .padStart(6, '0')
            .toUpperCase()
          patches.push({ fill: hex, bold: i % 2 === 0, numberFormat: i % 5 === 0 ? `0.${'0'.repeat((i % 6) + 1)}` : '0.00' })
        }
        for (let pass = 0; pass < 2; pass++) {
          for (let i = 0; i < patches.length; i++) {
            e.run({ cmd: 'format', sheet: 0, range: { r0: 2 + i, c0: 9 + pass, r1: 2 + i, c1: 9 + pass }, patch: patches[i] })
          }
        }
      })

      const savePhase = await probe.measure(() => e.save())
      return {
        sparseResizeMedianMs: median(sparseResizePhase.result),
        cfEditPaintMedianMs: median(cfPhase.result),
        bulkStyleMs: bulkStylePhase.ms,
        saveMs: savePhase.ms,
        savedBytes: savePhase.result.byteLength,
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
        phases: {
          sparseResize: sparseResizePhase.mainThread,
          cfEditPaint: cfPhase.mainThread,
          bulkStyle: bulkStylePhase.mainThread,
          save: savePhase.mainThread,
        },
      }
    })
    const { phases, ...rest } = stats
    const mainThread = summarizeMainThread({ open: openMT, ...phases })
    console.log(JSON.stringify({ type, file, warm, appMs, readyMs, firstPaintMs, ...rest, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'markdown') {
    const file = target ?? `${root}generated/large-notes.md`
    await resetProbe(page)
    const tOpen = performance.now()
    await open(page, file)
    // Check visibility each frame. A selector retry can land 100 ms after the heading
    // appears, folding the later equation drawing into the first paint measurement.
    await page.waitForFunction(
      () => {
        const heading = document.querySelector('.view[data-active="true"] .md-body h1')
        if (!heading || getComputedStyle(heading).visibility !== 'visible') return false
        const { width, height } = heading.getBoundingClientRect()
        return width > 0 && height > 0
      },
      null,
      { polling: 'raf', timeout: 30000 },
    )
    const firstPaintMs = performance.now() - tOpen
    // Measure until every equation is drawn as well as the note's initial paint.
    const hasMath = await page.locator('.view[data-active="true"] .md-body [data-tex]').count()
    const mathPaintMs = hasMath
      ? await page
          .waitForFunction(
            () => [...document.querySelectorAll('.view[data-active="true"] .md-body [data-tex]')].every((e) => e.querySelector('svg')),
            null,
            { timeout: 15000 },
          )
          .then(() => performance.now() - tOpen)
          .catch(() => null)
      : null
    const openMT = await finishProbe(page)

    // Switch to split view to measure live typing + preview update and dual-pane scrolling.
    await page.evaluate(() => {
      const ws = window.__workspace
      const id = ws.useWorkspace.getState().activeId
      ws.getEditor(id)?.viewMode?.('split')
    })
    await page.waitForSelector('.view[data-active="true"] .cm-content', { timeout: 15000 })
    const cm = page.locator('.view[data-active="true"] .cm-content').first()
    // Start in visible prose, rather than whichever list, fence or table is at the pane's centre.
    const prose = cm.locator('.cm-line').filter({ hasText: /^(This section tracks|Paragraph 0:)/ }).first()
    if (await prose.count()) await prose.click({ position: { x: 10, y: 9 } })
    else await cm.click()

    await resetProbe(page)
    const keyRuns = []
    const mdMarker = 'writanmdperf'
    const typingText = 'latency check for live markdown ' + mdMarker
    for (const ch of typingText) {
      const t = performance.now()
      await page.keyboard.type(ch)
      keyRuns.push(performance.now() - t)
    }
    keyRuns.sort((a, b) => a - b)
    const waitForPreview = (marker) => page.waitForFunction(
      (text) => {
        const body = document.querySelector('.view[data-active="true"] .md-body')
        return body?.textContent?.includes(text) && body.getBoundingClientRect().height > 0
      },
      marker,
      { timeout: 15000 },
    )
    await waitForPreview(mdMarker)

    // A burst times dispatch, usually before the preview timer even fires. Also time each
    // key through the frame with its updated preview, including debounce and worker time.
    const previewRuns = []
    let marker = mdMarker
    for (const ch of 'preview') {
      marker += ch
      const t = performance.now()
      await page.keyboard.type(ch)
      await waitForPreview(marker)
      previewRuns.push(performance.now() - t)
    }
    previewRuns.sort((a, b) => a - b)
    const typingMT = await finishProbe(page)

    const scrollStats = await page.evaluate(async () => {
      const probe = window.__perfProbe
      const preview = document.querySelector('.view[data-active="true"] .md-preview')
      const editorScroller = document.querySelector('.view[data-active="true"] .cm-scroller')
      const scrollPhase = await probe.measure(async () => {
        const times = []
        for (const frac of [0.25, 0.5, 0.75, 0.95]) {
          const t = performance.now()
          if (preview) preview.scrollTop = preview.scrollHeight * frac
          if (editorScroller) editorScroller.scrollTop = editorScroller.scrollHeight * frac
          await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
          times.push(performance.now() - t)
        }
        return times.sort((a, b) => a - b)
      })
      const times = scrollPhase.result
      return {
        scrollMedianMs: times[Math.floor(times.length / 2)],
        scrollP99Ms: times[times.length - 1],
        headings: document.querySelectorAll('.view[data-active="true"] .md-body h2').length,
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
        scrollMT: scrollPhase.mainThread,
      }
    })
    const { scrollMT, ...rest } = scrollStats
    const extra = await page.evaluate(async () => {
      const ws = window.__workspace.useWorkspace.getState()
      const tab = ws.tabs.find((t) => t.id === ws.activeId)
      const saved = await window.__perfProbe.measure(() => window.__workspace.getEditor(tab.id).getBytes())
      if (!new TextDecoder().decode(saved.result).includes('writanmdperfpreview')) throw Error('Markdown save lost the typed text')
      const { convert } = await window.__loadPdfOcrTestApi()
      const exp = await window.__perfProbe.measure(() => convert.convertTab(tab, 'docx'))
      const out = exp.result?.bytes
      if (!out?.length || out[0] !== 0x50 || out[1] !== 0x4b) throw Error('Markdown to DOCX did not return a valid ZIP')
      return { saveMs: saved.ms, exportMs: exp.ms, savedBytes: saved.result.byteLength, outputBytes: out.byteLength, save: saved.mainThread, convert: exp.mainThread }
    })
    const { save: saveMT, convert: convertMT, ...extraMetrics } = extra
    const mainThread = summarizeMainThread({ open: openMT, typing: typingMT, scroll: scrollMT, save: saveMT, convert: convertMT })
    console.log(
      JSON.stringify(
        {
          type,
          file,
          appMs,
          firstPaintMs,
          ...(mathPaintMs === null ? {} : { mathPaintMs }),
          medianPreviewMs: previewRuns[Math.floor(previewRuns.length / 2)],
          medianKeyMs: keyRuns[Math.floor(keyRuns.length / 2)],
          p90KeyMs: keyRuns[Math.floor(keyRuns.length * 0.9)],
          p99KeyMs: keyRuns[Math.min(keyRuns.length - 1, Math.floor(keyRuns.length * 0.99))],
          ...rest,
          ...extraMetrics,
          mainThread,
          errors: logs,
          failures,
        },
        null,
        2,
      ),
    )
    if (failures.length) process.exitCode = 1
  } else if (type === 'pdf-text') {
    const stats = await page.evaluate(async (dir) => {
      const { exporter } = await window.__loadPdfOcrTestApi()
      const read = async (name) => {
        const res = await fetch('/__fs?path=' + encodeURIComponent(dir + name))
        if (!res.ok) throw new Error('Missing ' + name)
        return new Uint8Array(await res.arrayBuffer())
      }
      const doc = await read('cjk.docx')
      const scan = await read('scan.tif')
      const cjk = await window.__perfProbe.measure(() => exporter.exportWordToPdf(doc, 'cjk.docx'))
      // Keep recognition outside the measurement. Use repeated words with distinct OCR boxes.
      const words = Array.from({ length: 600 }, (_, i) => ({
        text: ['Café', 'total', 'sales', 'report'][i % 4], rtl: false,
        xPt: (i % 15) * 60, yPt: Math.floor(i / 15) * 16, wPt: 42, hPt: 11 + i / 1000,
      }))
      const scanPdf = await window.__perfProbe.measure(() => exporter.exportImageToPdf(scan, 'scan.tif', {
        pageIndex: 0, pageWidthPt: 900, pageHeightPt: 675, words,
      }))
      for (const phase of [cjk, scanPdf]) {
        if (phase.result.length < 100 || phase.result[0] !== 0x25) throw new Error('Missing PDF output')
      }
      return {
        cjkMs: cjk.ms, cjkBytes: cjk.result.length, scanMs: scanPdf.ms, scanBytes: scanPdf.result.length,
        mainThread: { cjk: cjk.mainThread, scan: scanPdf.mainThread },
      }
    }, root + 'generated/')
    console.log(JSON.stringify({ type, appMs, ...stats, mainThread: summarizeMainThread(stats.mainThread), errors: logs, failures }, null, 2))
  } else if (type === 'pdf-export') {
    const normalWordFile = `${root}generated/normal-document.docx`
    const wordFile = `${root}generated/image-heavy.docx`
    const normalSlidesFile = `${root}generated/normal-deck.pptx`
    const slidesFile = `${root}generated/large-deck.pptx`
    const imageFiles = Array.from({ length: 12 }, (_, i) => `${root}generated/images/img${String(i + 1).padStart(2, '0')}.png`)
    const stats = await page.evaluate(async ({ normalWordFile, wordFile, normalSlidesFile, slidesFile, imageFiles }) => {
      const api = await window.__loadPdfOcrTestApi()
      const probe = window.__perfProbe
      const readBytes = async (p) => {
        const res = await fetch(`/__fs?path=${encodeURIComponent(p)}`)
        if (!res.ok) throw new Error(`Failed to read ${p}: ${res.status}`)
        return new Uint8Array(await res.arrayBuffer())
      }
      const isPdf = (bytes) => bytes.length > 100 && bytes[0] === 0x25 && bytes[1] === 0x50 && bytes[2] === 0x44 && bytes[3] === 0x46

      const [normalWordBytes, wordBytes, normalSlidesBytes, slidesBytes, imgBuffers] = await Promise.all([
        readBytes(normalWordFile),
        readBytes(wordFile),
        readBytes(normalSlidesFile),
        readBytes(slidesFile),
        Promise.all(imageFiles.map((p, idx) => readBytes(p).then((bytes) => ({ bytes, nameOrMime: `img${idx + 1}.png` })))),
      ])

      const normalFirstPhase = await probe.measure(() => api.exporter.exportWordToPdf(normalWordBytes, 'normal-document.docx'))
      if (!isPdf(normalFirstPhase.result)) throw new Error('exportWordToPdf (normal) did not return valid PDF bytes')

      // Repeat export immediately to ensure decoded WOFF2 fonts stay cached between exports.
      const normalRepeatPhase = await probe.measure(() => api.exporter.exportWordToPdf(normalWordBytes, 'normal-document.docx'))
      if (!isPdf(normalRepeatPhase.result)) throw new Error('exportWordToPdf (repeat) did not return valid PDF bytes')

      const wordPhase = await probe.measure(() => api.exporter.exportWordToPdf(wordBytes, 'image-heavy.docx'))
      if (!isPdf(wordPhase.result)) throw new Error('exportWordToPdf did not return valid PDF bytes')

      // The first deck loads the engine. Chromium doesn't report a long task that continues straight
      // from compiling WebAssembly, so without this, reading the large deck counted as a long task
      // only when a font happened to load after the engine.
      // `open normal deck to PDF` checks this deck's own long tasks.
      const normalSlidesPhase = await probe.measure(() => api.exporter.exportSlidesToPdf(normalSlidesBytes, 'normal-deck.pptx'))
      if (!isPdf(normalSlidesPhase.result)) throw new Error('exportSlidesToPdf (normal) did not return valid PDF bytes')

      const slidesPhase = await probe.measure(() => api.exporter.exportSlidesToPdf(slidesBytes, 'large-deck.pptx'))
      if (!isPdf(slidesPhase.result)) throw new Error('exportSlidesToPdf did not return valid PDF bytes')

      const imagesPhase = await probe.measure(() => api.exporter.exportImagesToPdf(imgBuffers))
      if (!isPdf(imagesPhase.result)) throw new Error('exportImagesToPdf did not return valid PDF bytes')

      return {
        wordNormal: {
          ms: Math.round(normalFirstPhase.ms * 10) / 10,
          inputBytes: normalWordBytes.byteLength,
          outputBytes: normalFirstPhase.result.byteLength,
          mainThread: normalFirstPhase.mainThread,
        },
        wordRepeat: {
          ms: Math.round(normalRepeatPhase.ms * 10) / 10,
          inputBytes: normalWordBytes.byteLength,
          outputBytes: normalRepeatPhase.result.byteLength,
          mainThread: normalRepeatPhase.mainThread,
        },
        wordImageHeavy: {
          ms: Math.round(wordPhase.ms * 10) / 10,
          inputBytes: wordBytes.byteLength,
          outputBytes: wordPhase.result.byteLength,
          mainThread: wordPhase.mainThread,
        },
        slidesNormal: {
          ms: Math.round(normalSlidesPhase.ms * 10) / 10,
          inputBytes: normalSlidesBytes.byteLength,
          outputBytes: normalSlidesPhase.result.byteLength,
        },
        slidesLarge: {
          ms: Math.round(slidesPhase.ms * 10) / 10,
          inputBytes: slidesBytes.byteLength,
          outputBytes: slidesPhase.result.byteLength,
          mainThread: slidesPhase.mainThread,
        },
        imagesBatch12: {
          ms: Math.round(imagesPhase.ms * 10) / 10,
          inputBytes: imgBuffers.reduce((a, b) => a + b.bytes.byteLength, 0),
          outputBytes: imagesPhase.result.byteLength,
          mainThread: imagesPhase.mainThread,
        },
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
      }
    }, { normalWordFile, wordFile, normalSlidesFile, slidesFile, imageFiles })

    const mainThread = summarizeMainThread({
      wordNormal: stats.wordNormal.mainThread,
      wordRepeat: stats.wordRepeat.mainThread,
      wordImageHeavy: stats.wordImageHeavy.mainThread,
      slidesLarge: stats.slidesLarge.mainThread,
      imagesBatch12: stats.imagesBatch12.mainThread,
    })
    console.log(JSON.stringify({ type, appMs, ...stats, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'ocr-docx') {
    // Time reconstruction in the conversion worker independently of recognition.
    const stats = await page.evaluate(async () => {
      const { toDocx } = await window.__loadPdfOcrTestApi()
      const blocks = Array.from({ length: 2000 }, (_, i) => {
        const col = i % 8
        const row = Math.floor(i / 8)
        const bbox = { x: 40 + col * 290, y: 40 + row * 18, w: 250, h: 16 }
        const line = { text: `Column ${col} entry ${row}`, bbox, confidence: 99, rtl: false, words: [] }
        return { bbox, confidence: 99, paragraphs: [{ text: line.text, bbox, confidence: 99, rtl: false, lines: [line] }] }
      })
      const page = { pageIndex: 0, widthPx: 2360, heightPx: 4580, text: '', meanConfidence: 99, detectedRotation: 0, elapsedMs: 0, blocks }
      const phase = await window.__perfProbe.measure(() => toDocx.ocrResultsToDocx([page], 'Recognized columns'))
      const bytes = phase.result
      if (bytes.length < 1000 || bytes[0] !== 0x50 || bytes[1] !== 0x4b) throw new Error('Expected a DOCX zip')
      return { convertMs: phase.ms, outputBytes: bytes.length, mainThread: phase.mainThread }
    })
    console.log(JSON.stringify({ type, appMs, ...stats, mainThread: summarizeMainThread({ convert: stats.mainThread }), errors: logs }))
  } else if (['pdf-docx', 'pdf-docx-ai', 'pdf-docx-math'].includes(type)) {
    // With a network (tables, or formulas in the paper that has some), the time and memory go under names of their own: a build without it has
    // nothing to compare them with. 'pdf-docx' converts the same paper without it.
    const model = { 'pdf-docx-ai': 'tableModel', 'pdf-docx-math': 'mathModel' }[type]
    const ai = !!model
    let modelPeakMb = 0
    const sampler = ai && process.platform === 'linux' ? setInterval(() => (modelPeakMb = Math.max(modelPeakMb, pageMemoryMb())), 50) : null
    const stats = await page.evaluate(async ({ file, model }) => {
      const { pdfToDocx } = await window.__loadPdfOcrTestApi()
      const res = await fetch(`/__fs?path=${encodeURIComponent(file)}`)
      if (!res.ok) throw new Error(`Failed to read ${file}: ${res.status}`)
      const pdfBytes = new Uint8Array(await res.arrayBuffer())
      const phase = await window.__perfProbe.measure(() => pdfToDocx.pdfToDocx({ pdfBytes, title: 'dense-layout', tableModel: model === 'tableModel', mathModel: model === 'mathModel' }))
      const bytes = phase.result
      if (bytes.length < 1000 || bytes[0] !== 0x50 || bytes[1] !== 0x4b) throw new Error('Expected a DOCX zip')
      // Whether this build has the network at all: main may not.
      const has = performance.getEntriesByType('resource').some((r) => r.name.includes(model) && (r.responseStatus ?? 200) === 200)
      return { convertMs: phase.ms, outputBytes: bytes.length, mainThread: phase.mainThread, hasModel: has }
    }, { file: target ?? `${root}generated/${{ tableModel: 'normal-paper', mathModel: 'formulas' }[model] ?? 'dense-layout'}.pdf`, model })
    clearInterval(sampler)
    const mainThread = summarizeMainThread({ convert: stats.mainThread })
    if (!ai) console.log(JSON.stringify({ type, appMs, ...stats, mainThread, errors: logs }))
    else {
      const { convertMs, hasModel, outputBytes } = stats
      const timed = hasModel ? { modelMs: convertMs, mainThread, ...(modelPeakMb ? { modelPeakMb } : {}) } : { modelMs: null, mainThread: null }
      console.log(JSON.stringify({ type, appMs, [model]: hasModel, outputBytes, ...timed, errors: logs }))
    }
  } else if (type === 'convert') {
    const docxFile = `${root}generated/large-document.docx`
    const xlsxFile = `${root}generated/formula-workbook.xlsx`
    const mdFile = `${root}generated/large-notes.md`
    const pdfFile = `${root}generated/convert-sample.pdf`
    const stats = await page.evaluate(async ({ docxFile, xlsxFile, mdFile, pdfFile }) => {
      const api = await window.__loadPdfOcrTestApi()
      const probe = window.__perfProbe
      const readBytes = async (p) => {
        const res = await fetch(`/__fs?path=${encodeURIComponent(p)}`)
        if (!res.ok) throw new Error(`Failed to read ${p}: ${res.status}`)
        return new Uint8Array(await res.arrayBuffer())
      }
      const isZip = (bytes) => bytes.length > 100 && bytes[0] === 0x50 && bytes[1] === 0x4b && bytes[2] === 0x03 && bytes[3] === 0x04

      const [docxBytes, xlsxBytes, mdBytes, pdfBytes] = await Promise.all([
        readBytes(docxFile),
        readBytes(xlsxFile),
        readBytes(mdFile),
        readBytes(pdfFile),
      ])

      const docxToMd = await probe.measure(() => api.convertClient.markdownOffThread(docxBytes, 'large-document.docx'))
      if (!docxToMd.result || docxToMd.result.length < 1000) throw new Error('docx->md output unexpectedly short')

      const xlsxToMd = await probe.measure(() => api.convertClient.markdownOffThread(xlsxBytes, 'formula-workbook.xlsx'))
      if (!xlsxToMd.result || xlsxToMd.result.length < 1000) throw new Error('xlsx->md output unexpectedly short')

      const mdToDocx = await probe.measure(() => api.convertClient.convertDocumentOffThread(mdBytes, 'large-notes.md', 'docx'))
      if (!isZip(mdToDocx.result)) throw new Error('md->docx did not return valid DOCX zip')

      const pdfToDocx = await probe.measure(() => api.pdfToDocx.pdfToDocx({ pdfBytes, title: 'convert-sample' }))
      if (!isZip(pdfToDocx.result)) throw new Error('pdf->docx did not return valid DOCX zip')

      return {
        docxToMd: {
          ms: Math.round(docxToMd.ms * 10) / 10,
          inputBytes: docxBytes.byteLength,
          outputChars: docxToMd.result.length,
          mainThread: docxToMd.mainThread,
        },
        xlsxToMd: {
          ms: Math.round(xlsxToMd.ms * 10) / 10,
          inputBytes: xlsxBytes.byteLength,
          outputChars: xlsxToMd.result.length,
          mainThread: xlsxToMd.mainThread,
        },
        mdToDocx: {
          ms: Math.round(mdToDocx.ms * 10) / 10,
          inputBytes: mdBytes.byteLength,
          outputBytes: mdToDocx.result.byteLength,
          mainThread: mdToDocx.mainThread,
        },
        pdfToDocx: {
          ms: Math.round(pdfToDocx.ms * 10) / 10,
          inputBytes: pdfBytes.byteLength,
          outputBytes: pdfToDocx.result.byteLength,
          mainThread: pdfToDocx.mainThread,
        },
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
      }
    }, { docxFile, xlsxFile, mdFile, pdfFile })

    const mainThread = summarizeMainThread({
      docxToMd: stats.docxToMd.mainThread,
      xlsxToMd: stats.xlsxToMd.mainThread,
      mdToDocx: stats.mdToDocx.mainThread,
      pdfToDocx: stats.pdfToDocx.mainThread,
    })
    console.log(JSON.stringify({ type, appMs, ...stats, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'tiff-png') {
    await open(page, `${root}generated/normal-document.docx`)
    await page.waitForSelector('.docx-page-content span')
    await page.waitForFunction(() => !window.__docxEditor.progressive)
    await resetProbe(page)
    const stats = await page.evaluate(async (path) => {
      const res = await fetch(`/__fs?path=${encodeURIComponent(path)}`)
      if (!res.ok) throw Error(`Failed to read ${path}: ${res.status}`)
      const data = new DataTransfer()
      data.items.add(new File([await res.arrayBuffer()], 'scan.tif', { type: 'image/tiff' }))
      const input = document.querySelector('.wp-input')
      input.focus()
      // Measure the media worker round trip before Word decodes and resizes the PNG.
      const post = Worker.prototype.postMessage
      let timer
      try {
        return await new Promise((resolve, reject) => {
          timer = setTimeout(() => reject(Error('No TIFF to PNG worker reply')), 30000)
          Worker.prototype.postMessage = function (msg, ...args) {
            if (msg?.kind === 'tiffPng') {
              const start = performance.now()
              const reply = ({ data }) => {
                if (data.id !== msg.id) return
                this.removeEventListener('message', reply)
                if (data.kind !== 'tiffPng') reject(Error(data.error ?? 'Unexpected TIFF reply'))
                else resolve({ ms: performance.now() - start, outputBytes: data.bytes.byteLength })
              }
              this.addEventListener('message', reply)
            }
            return post.call(this, msg, ...args)
          }
          input.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
        })
      } finally {
        clearTimeout(timer)
        Worker.prototype.postMessage = post
      }
    }, target ?? `${root}generated/gray.tif`)
    await page.waitForSelector('.docx-page .im img')
    const mainThread = { total: await finishProbe(page) }
    console.log(JSON.stringify({ type, appMs, ...stats, mainThread, errors: logs, failures }, null, 2))
  } else if (type === 'media-pictures') {
    // Opens a Word document and a PowerPoint deck containing TIFF, EMF, and WMF pictures,
    // waiting until every picture decodes and paints on screen.
    const docxFile = `${root}generated/media-pictures.docx`
    const pptxFile = `${root}generated/media-pictures.pptx`
    await resetProbe(page)
    const tDocx = performance.now()
    await open(page, docxFile)
    await page.waitForFunction(() => window.__docxEditor, null, { timeout: 60000 })
    await page.waitForFunction(() => !window.__docxEditor?.progressive, null, { timeout: 60000 })
    // Scroll through the document so every page renders and starts decoding its pictures.
    const docxImages = await page.evaluate(async () => {
      const view = document.querySelector('.view[data-active="true"]')
      const scroller = view?.querySelector('.docx-viewport')
      const pages = view ? [...view.querySelectorAll('.docx-page')] : []
      let decoded = 0
      if (scroller && pages.length) {
        for (const p of pages) {
          p.scrollIntoView({ block: 'start' })
          await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
          const deadline = performance.now() + 30000
          let count = 0
          while (performance.now() < deadline) {
            const imgs = [...p.querySelectorAll('.im img')]
            const missing = p.querySelectorAll('.im.missing').length
            if (missing === 0 && imgs.length > 0 && imgs.every((i) => i.complete && i.naturalWidth > 0)) {
              count = imgs.length
              break
            }
            await new Promise((r) => setTimeout(r, 10))
          }
          decoded += count
        }
      }
      return decoded
    })
    const docxPicturesMs = performance.now() - tDocx
    const docxMT = await finishProbe(page)

    await resetProbe(page)
    const tPptx = performance.now()
    await open(page, pptxFile)
    await page.waitForFunction(() => window.__slides, null, { timeout: 60000 })
    const pptxImages = await page.evaluate(async () => {
      const e = window.__slides
      const total = e.slides.length
      let decoded = 0
      for (let i = 0; i < total; i++) {
        e.run({ cmd: 'setActive', index: i })
        const deadline = performance.now() + 30000
        let count = 0
        while (performance.now() < deadline) {
          const surface = document.querySelector('.view[data-active="true"] .sc-slide .slide-surface')
          const imgs = surface ? [...surface.querySelectorAll('.im img')] : []
          const missing = surface ? surface.querySelectorAll('.im.missing').length : 1
          if (missing === 0 && imgs.length > 0 && imgs.every((img) => img.complete && img.naturalWidth > 0)) {
            count = imgs.length
            break
          }
          await new Promise((r) => setTimeout(r, 10))
        }
        decoded += count
      }
      return decoded
    })
    const pptxPicturesMs = performance.now() - tPptx
    const pptxMT = await finishProbe(page)

    if (docxImages < 12) failures.push(`media-pictures.docx decoded ${docxImages} of 12 pictures`)
    if (pptxImages < 12) failures.push(`media-pictures.pptx decoded ${pptxImages} of 12 pictures`)
    const heapMb = await page.evaluate(() => (performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null))
    const mainThread = summarizeMainThread({ docx: docxMT, pptx: pptxMT })
    console.log(JSON.stringify({ type, appMs, docxPicturesMs, pptxPicturesMs, docxImages, pptxImages, heapMb, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'image-set') {
    // Opens 6 small (<1 MP, native <img>) and 6 large (>1 MP, decoded thumbnail) PNGs together,
    // scrolls the virtualized sidebar, switches images, and closes the set so retainedMb checks cleanup.
    const smallFiles = Array.from({ length: 6 }, (_, i) => `${root}generated/images/img${String(i + 1).padStart(2, '0')}.png`)
    const largeFiles = Array.from({ length: 6 }, (_, i) => `${root}generated/images-large/photo${String(i + 1).padStart(2, '0')}.png`)
    const imageFiles = [...smallFiles, ...largeFiles]
    await resetProbe(page)
    const tOpen = performance.now()
    await open(page, imageFiles)
    await page.waitForFunction(
      () => [...document.querySelectorAll('.image-set-thumb img')].some((img) => img.complete && img.naturalWidth > 0),
      null,
      { timeout: 30000 },
    )
    const firstPaintMs = performance.now() - tOpen

    const stats = await page.evaluate(async () => {
      const probe = window.__perfProbe
      const scroller = document.querySelector('.image-set-pane .sidebar-scroll')
      if (!scroller) throw Error('Missing .image-set-pane .sidebar-scroll')
      const waitMountedImgs = async () => {
        const deadline = performance.now() + 20000
        while (performance.now() < deadline) {
          const items = [...document.querySelectorAll('.image-set-item')]
          const imgs = items.map((el) => el.querySelector('.image-set-thumb img'))
          if (items.length > 0 && imgs.every((img) => img && img.complete && img.naturalWidth > 0)) return items.length
          await new Promise((r) => setTimeout(r, 15))
        }
        throw Error('ImageSet thumbnails did not finish decoding')
      }
      const thumbsPhase = await probe.measure(async () => {
        await waitMountedImgs()
        scroller.scrollTop = scroller.scrollHeight
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
        await waitMountedImgs()
        scroller.scrollTop = 0
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
      })
      const ws = window.__workspace.useWorkspace
      const ids = ws.getState().tabs.map((t) => t.id)
      const switchPhase = await probe.measure(async () => {
        const times = []
        for (const id of [ids[0], ids[5], ids[6], ids[11], ids[2], ids[8]].filter(Boolean)) {
          const t = performance.now()
          ws.getState().activate(id)
          await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
          times.push(performance.now() - t)
        }
        return times.sort((a, b) => a - b)
      })
      const closePhase = await probe.measure(async () => {
        const group = ws.getState().tabs[0]?.group
        if (group) await ws.getState().closeGroup(group)
        else for (const tab of [...ws.getState().tabs]) await ws.getState().closeTab(tab.id)
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
      })
      if (ws.getState().tabs.length !== 0) throw Error('ImageSet tabs did not close')
      const sw = switchPhase.result
      return {
        allThumbsMs: thumbsPhase.ms,
        switchMedianMs: sw[Math.floor(sw.length / 2)],
        closeMs: closePhase.ms,
        phases: { thumbs: thumbsPhase.mainThread, switch: switchPhase.mainThread, close: closePhase.mainThread },
      }
    })
    const openMT = await finishProbe(page)
    const { phases, ...rest } = stats
    const mainThread = summarizeMainThread({ open: openMT, ...phases })
    console.log(JSON.stringify({ type, appMs, firstPaintMs, ...rest, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'tab-lifecycle') {
    // Opens one normal file in each major editor, switches between all tabs, then closes every
    // tab so retainedMb catches leaks left behind after documents close.
    const docs = [
      { file: `${root}generated/normal-document.docx`, ready: '.view[data-active="true"] .docx-page-content span' },
      { file: `${root}generated/normal-sheet.xlsx`, ready: '.view[data-active="true"] .sg-cells > *' },
      { file: `${root}generated/normal-deck.pptx`, ready: '.view[data-active="true"] .sc-slide .slide-surface > *' },
      { file: `${root}generated/normal-paper.pdf`, ready: '.view[data-active="true"] .page[data-loaded="true"] canvas.page-base' },
    ]
    await resetProbe(page)
    const tOpen = performance.now()
    for (const doc of docs) {
      await open(page, doc.file)
      await page.waitForSelector(doc.ready, { timeout: 60000 })
    }
    const openAllMs = performance.now() - tOpen
    const openMT = await finishProbe(page)

    const stats = await page.evaluate(async () => {
      const probe = window.__perfProbe
      const ws = window.__workspace.useWorkspace
      const ids = ws.getState().tabs.map((t) => t.id)
      if (ids.length !== 4) throw Error(`Expected 4 open tabs, found ${ids.length}`)
      const switchPhase = await probe.measure(async () => {
        const times = []
        for (let round = 0; round < 2; round++) {
          for (const id of ids) {
            const t = performance.now()
            ws.getState().activate(id)
            await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
            times.push(performance.now() - t)
          }
        }
        return times.sort((a, b) => a - b)
      })
      const closePhase = await probe.measure(async () => {
        ws.setState({ tabs: ws.getState().tabs.map((t) => ({ ...t, dirty: false })) })
        for (const tab of [...ws.getState().tabs]) await ws.getState().closeTab(tab.id)
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
      })
      if (ws.getState().tabs.length !== 0) throw Error('Tabs did not all close')
      const sw = switchPhase.result
      return {
        switchMedianMs: sw[Math.floor(sw.length / 2)],
        switchMaxMs: sw[sw.length - 1],
        closeAllMs: closePhase.ms,
        phases: { switch: switchPhase.mainThread, close: closePhase.mainThread },
      }
    })
    // Allow cleanup timers and blob URL revocations to settle before retainedMb is sampled.
    await page.waitForTimeout(300)
    const { phases, ...rest } = stats
    const mainThread = summarizeMainThread({ open: openMT, ...phases })
    console.log(JSON.stringify({ type, appMs, openAllMs, ...rest, mainThread, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'big-paste') {
    // Pastes 2,500 paragraphs into the 300-page Word document to catch quadratic reflow regressions.
    const file = target ?? `${root}generated/large-document.docx`
    await open(page, file)
    await page.waitForSelector('.docx-page-content span', { timeout: 30000 })
    await page.waitForFunction(() => !window.__docxEditor?.progressive, null, { timeout: 30000 })
    const stats = await page.evaluate(async () => {
      const e = window.__docxEditor
      const beforePages = e.state.page.total
      const pasteText = Array.from(
        { length: 2500 },
        (_, i) => `Pasted paragraph ${i + 1}: Deterministic multi-paragraph paste payload exercising reflow and incremental pagination across lines.`,
      ).join('\n')
      const pastePhase = await window.__perfProbe.measure(() => {
        e.run({ cmd: 'paste', text: pasteText })
      })
      if (e.state.page.total <= beforePages) throw Error('Large paste did not expand the document')
      return { pasteMs: pastePhase.ms, pages: e.state.page.total, mainThread: pastePhase.mainThread }
    })
    console.log(JSON.stringify({ type, file, appMs, pasteMs: stats.pasteMs, pages: stats.pages, mainThread: summarizeMainThread({ paste: stats.mainThread }), errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else {
    const file = target ?? `${root}generated/large-document.docx`
    if (warm) await page.waitForTimeout(3000)
    await resetProbe(page)
    await watchWordPaint(page)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForFunction(() => window.__docxEditor, null, { timeout: 30000 })
    const readyMs = performance.now() - tOpen
    await page.waitForSelector('.docx-page-content span', { timeout: 30000 })
    // Wait for progressive pagination to settle so startup layout stays in the open phase.
    await page.waitForFunction(() => !window.__docxEditor?.progressive, null, { timeout: 30000 })
    const fullLayoutMs = performance.now() - tOpen
    const firstPaintMs = await wordPaintMs(page)
    const openMT = await finishProbe(page)
    const stats = await page.evaluate(async () => {
      const e = window.__docxEditor
      const probe = window.__perfProbe
      const nextTick = () => new Promise((r) => setTimeout(r, 0))

      const typingPhase = await probe.measure(async () => {
        const runs = []
        for (let i = 0; i < 30; i++) {
          const t = performance.now()
          e.run({ cmd: 'insertText', text: 'x' })
          runs.push(performance.now() - t)
          await nextTick()
        }
        return runs
      })

      const pasteText = Array.from(
        { length: 60 },
        (_, i) => `Pasted paragraph ${i + 1}: Deterministic multi-paragraph paste payload exercising reflow and incremental pagination across lines.`,
      ).join('\n')
      const pastePhase = await probe.measure(() => {
        e.run({ cmd: 'paste', text: pasteText })
      })

      // Scrolls halfway down and times until a page in view has drawn its text.
      const scroller = document.querySelector('.view[data-active="true"] .docx-viewport')
      const scrollPhase = await probe.measure(async () => {
        if (!scroller) return null
        const before = scroller.scrollTop
        const t = performance.now()
        scroller.scrollTop = scroller.scrollHeight * 0.5
        if (scroller.scrollTop === before) return null
        const view = scroller.getBoundingClientRect()
        const drawn = () =>
          [...scroller.querySelectorAll('.docx-page')].some((page) => {
            const r = page.getBoundingClientRect()
            return r.bottom > view.top && r.top < view.bottom && page.querySelector('.docx-page-content span')
          })
        while (!drawn() && performance.now() - t < 5000) await new Promise((r) => requestAnimationFrame(r))
        return drawn() ? performance.now() - t : null
      })

      const savePhase = await probe.measure(() => e.save())
      return {
        pages: e.state.page.total,
        keyRuns: typingPhase.result,
        pasteMs: pastePhase.ms,
        scrollMs: scrollPhase.result,
        saveMs: savePhase.ms,
        savedBytes: savePhase.result.byteLength,
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
        dom: {
          pageFrames: document.querySelectorAll('.docx-page').length,
          focusVeils: document.querySelectorAll('.wp-focus').length,
        },
        phases: {
          typing: typingPhase.mainThread,
          paste: pastePhase.mainThread,
          scroll: scrollPhase.mainThread,
          save: savePhase.mainThread,
        },
      }
    })
    const { phases, keyRuns, ...others } = stats
    const rest = { ...others, ...keyTimes(keyRuns) }
    const mainThread = summarizeMainThread({ open: openMT, ...phases })
    budget('ready', readyMs, 'PERF_BUDGET_OPEN_MS')
    budget('first paint', firstPaintMs, 'PERF_BUDGET_PAINT_MS')
    budget('median key', rest.medianKeyMs, 'PERF_BUDGET_KEY_MS')
    if (rest.scrollMs == null) failures.push('the document did not scroll, or no page in view drew its text')
    console.log(JSON.stringify({ type, file, warm, appMs, readyMs, firstPaintMs, fullLayoutMs, ...rest, mainThread, engineLog: infos.slice(-8), errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  }
} catch (e) {
  // What the page said before it failed, such as an engine error.
  if (logs.length) console.error(logs.join('\n'))
  throw e
} finally {
  // For scripts/perf-compare.mjs: the page's memory after full collections, once the scenario is
  // done. It is steadier than the peak, which depends on when the collector runs.
  if (process.env.PERF_RETAINED === '1' && process.platform === 'linux' && process.env.ENGINE !== 'webkit') {
    try {
      const cdp = await page.context().newCDPSession(page)
      await cdp.send('HeapProfiler.collectGarbage')
      await cdp.send('HeapProfiler.collectGarbage')
      await page.waitForTimeout(300)
      console.error(`retainedMb=${pageMemoryMb()}`)
    } catch {}
  }
  await browser.close()
}
