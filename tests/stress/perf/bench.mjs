// Scripted performance measurements for the fixed corpus. The runner (scripts/perf.mjs) owns
// the preview server; this file is written so its JSON can also feed a comparison harness.
import { fileURLToPath } from 'node:url'
import { launch, open } from '../ui/harness.mjs'

const root = fileURLToPath(new URL('.', import.meta.url))
const type = process.argv.find((a) => a.startsWith('--type='))?.slice(7) ?? 'docx'
const warm = process.argv.includes('--warm')
const target = process.argv.slice(2).find((a) => !a.startsWith('--'))
const failures = []
const budget = (name, value, env) => {
  const limit = Number(process.env[env])
  if (limit && value > limit) failures.push(`${name} ${Math.round(value)}ms over ${limit}ms`)
}

// The startup budget is for a session whose files are all Markdown: it must not load the Office
// engine. (A new install with no files at all warms it, expecting an Office file first.)
const init =
  type === 'startup'
    ? () => {
        localStorage.setItem('workspace.engineTiming', '1')
        localStorage.setItem('workspace.recents', JSON.stringify([{ path: '/notes/Ideas.md', kind: 'md', openedAt: Date.now() }]))
      }
    : () => localStorage.setItem('workspace.engineTiming', '1')
const { browser, page, logs } = await launch({ tauri: true, init })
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

  if (type === 'startup') {
    await page.waitForTimeout(2600)
    const resources = await page.evaluate(() => performance.getEntriesByType('resource').map((r) => ({ encoded: r.encodedBodySize, transfer: r.transferSize })))
    const out = {
      type,
      appMs,
      resources: resources.length,
      encodedBytes: resources.reduce((a, r) => a + r.encoded, 0),
      transferBytes: resources.reduce((a, r) => a + r.transfer, 0),
      errors: logs,
    }
    const byteBudget = Number(process.env.PERF_BUDGET_STARTUP_BYTES)
    if (byteBudget && out.encodedBytes > byteBudget) failures.push(`startup encodedBytes ${out.encodedBytes} over ${byteBudget}`)
    console.log(JSON.stringify({ ...out, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'formula-xlsx') {
    const file = target ?? `${root}generated/formula-workbook.xlsx`
    if (warm) await page.waitForTimeout(3000)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForFunction(() => window.__sheets, null, { timeout: 60000 })
    const readyMs = performance.now() - tOpen
    await page.waitForSelector('.sg-cells > *', { timeout: 60000 })
    const firstPaintMs = performance.now() - tOpen
    const stats = await page.evaluate(() => {
      const e = window.__sheets
      const sheets = e.sheets
      const deptIdx = sheets.findIndex((s) => s.name === 'Dept01')
      const lookupIdx = sheets.findIndex((s) => s.name === 'Lookup')

      // Measure switching across 10 sheets
      const switchTimes = []
      for (let i = 0; i < Math.min(10, sheets.length); i++) {
        const t = performance.now()
        e.run({ cmd: 'select', sheet: i, anchor: [0, 0], focus: [0, 0] })
        e.geometryOf(i)
        e.paint(i, 0, 40, 0, 12)
        switchTimes.push(performance.now() - t)
      }
      switchTimes.sort((a, b) => a - b)

      // Measure local sheet edits (Dept01!D2 -> cascades to Dept01 + Summary)
      const localRuns = []
      for (let i = 0; i < 10; i++) {
        const t = performance.now()
        e.run({ cmd: 'input', sheet: deptIdx, row: 1, col: 3, text: String(10 + i) })
        localRuns.push(performance.now() - t)
      }
      localRuns.sort((a, b) => a - b)

      // Measure global cascade edits (Lookup!C2 -> cascades across all 38 Dept sheets + Summary!)
      const globalRuns = []
      for (let i = 0; i < 5; i++) {
        const t = performance.now()
        e.run({ cmd: 'input', sheet: lookupIdx, row: 1, col: 2, text: String(25 + i) })
        globalRuns.push(performance.now() - t)
      }
      globalRuns.sort((a, b) => a - b)

      // Measure save
      const tSave = performance.now()
      const saved = e.save()
      const saveMs = performance.now() - tSave

      return {
        sheetCount: sheets.length,
        switchMedianMs: switchTimes[Math.floor(switchTimes.length / 2)],
        localEditMedianMs: localRuns[Math.floor(localRuns.length / 2)],
        localEditP90Ms: localRuns[Math.floor(localRuns.length * 0.9)],
        globalEditMedianMs: globalRuns[Math.floor(globalRuns.length / 2)],
        globalEditMaxMs: globalRuns[globalRuns.length - 1],
        saveMs,
        savedBytes: saved.byteLength,
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
      }
    })
    console.log(JSON.stringify({ type, file, warm, appMs, readyMs, firstPaintMs, ...stats, engineLog: infos.slice(-8), errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'pptx') {
    const file = target ?? `${root}generated/large-deck.pptx`
    if (warm) await page.waitForTimeout(3000)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForFunction(() => window.__slides, null, { timeout: 60000 })
    const readyMs = performance.now() - tOpen
    await page.waitForSelector('.view[data-active="true"] .sc-slide .slide-surface > *', { timeout: 60000 })
    const firstPaintMs = performance.now() - tOpen
    const stats = await page.evaluate(async () => {
      const e = window.__slides
      const totalSlides = e.slides.length

      // Measure switching across 20 slides
      const switchTimes = []
      for (let i = 0; i < Math.min(20, totalSlides); i++) {
        const idx = (i * 6) % totalSlides
        const t = performance.now()
        e.run({ cmd: 'setActive', index: idx })
        e.html(idx)
        switchTimes.push(performance.now() - t)
      }
      switchTimes.sort((a, b) => a - b)

      // Measure moving a shape 15 times on active slide
      e.run({ cmd: 'setActive', index: 5 })
      const firstId = e.elements[0]?.id
      const editRuns = []
      if (firstId != null) {
        const numericId = Number(firstId)
        for (let i = 0; i < 15; i++) {
          const t = performance.now()
          e.run({ cmd: 'moveFrames', ids: [numericId], dx: 5, dy: 2 })
          editRuns.push(performance.now() - t)
        }
      }
      editRuns.sort((a, b) => a - b)

      // Measure reordering a slide 5 times (exercises SStep::Deck + strip update)
      const reorderRuns = []
      for (let i = 0; i < 5; i++) {
        const t = performance.now()
        e.run({ cmd: 'moveSlide', from: i % 2 === 0 ? 5 : 10, to: i % 2 === 0 ? 10 : 5 })
        reorderRuns.push(performance.now() - t)
      }
      reorderRuns.sort((a, b) => a - b)

      // Measure filmstrip scroll (scrolls `.sidebar-scroll`, the actual scroll container)
      const strip = document.querySelector('.view[data-active="true"] .sidebar-scroll')
      let filmstripScrollMs = null
      let filmstripScrollTop = 0
      if (strip) {
        const t = performance.now()
        strip.scrollTop = strip.scrollHeight * 0.5
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
        filmstripScrollMs = performance.now() - t
        filmstripScrollTop = strip.scrollTop
      }

      // Measure save
      const tSave = performance.now()
      const saved = e.save()
      const saveMs = performance.now() - tSave

      return {
        slides: totalSlides,
        switchMedianMs: switchTimes[Math.floor(switchTimes.length / 2)],
        switchP90Ms: switchTimes[Math.floor(switchTimes.length * 0.9)],
        editMedianMs: editRuns.length ? editRuns[Math.floor(editRuns.length / 2)] : null,
        editP90Ms: editRuns.length ? editRuns[Math.floor(editRuns.length * 0.9)] : null,
        reorderMedianMs: reorderRuns[Math.floor(reorderRuns.length / 2)],
        filmstripScrollMs,
        filmstripScrollTop,
        saveMs,
        savedBytes: saved.byteLength,
        domThumbnails: document.querySelectorAll('.view[data-active="true"] .slide-item').length,
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
      }
    })
    if (stats.slides > 20 && !(stats.filmstripScrollTop > 0)) {
      failures.push(`filmstrip did not scroll (filmstripScrollTop=${stats.filmstripScrollTop})`)
    }
    console.log(JSON.stringify({ type, file, warm, appMs, readyMs, firstPaintMs, ...stats, engineLog: infos.slice(-8), errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'pdf') {
    const file = target ?? `${root}generated/large-document.pdf`
    if (warm) await page.waitForTimeout(3000)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas.page-base', { timeout: 60000 })
    const firstPaintMs = performance.now() - tOpen
    // Trigger full-document Find across all 150 pages via UI FindBar
    await page.keyboard.press('Control+f')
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
    // Follow-up search for a distinct term on page 140 (exercises cached search prefilter)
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
    const stats = await page.evaluate(async () => {
      const scroller = document.querySelector('.view[data-active="true"] .pdf-stage')
      let scrollMidMs = null
      let scrollEndMs = null
      if (scroller) {
        const tMid = performance.now()
        scroller.scrollTop = scroller.scrollHeight * 0.5
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
        scrollMidMs = performance.now() - tMid

        const tEnd = performance.now()
        scroller.scrollTop = scroller.scrollHeight * 0.95
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
        scrollEndMs = performance.now() - tEnd
      }
      return {
        pages: document.querySelectorAll('.view[data-active="true"] .page').length,
        loadedPages: document.querySelectorAll('.view[data-active="true"] .page[data-loaded="true"]').length,
        canvasCount: document.querySelectorAll('.view[data-active="true"] canvas.page-base').length,
        scrollMidMs,
        scrollEndMs,
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
      }
    })
    console.log(JSON.stringify({ type, file, warm, appMs, firstPaintMs, searchMs, repeatSearchMs, ...stats, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else if (type === 'xlsx') {
    const file = target ?? `${root}generated/large-sheet.xlsx`
    if (warm) await page.waitForTimeout(3000)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForFunction(() => window.__sheets, null, { timeout: 30000 })
    const readyMs = performance.now() - tOpen
    await page.waitForSelector('.sg-cells > *', { timeout: 30000 })
    const firstPaintMs = performance.now() - tOpen
    const stats = await page.evaluate(() => {
      const e = window.__sheets
      const st = e.state
      const g = e.geometryOf(st.sheet)
      const runs = []
      for (let i = 0; i < 30; i++) {
        const t = performance.now()
        e.run({ cmd: 'input', sheet: st.sheet, row: st.focus[0], col: st.focus[1], text: '1' })
        runs.push(performance.now() - t)
      }
      runs.sort((a, b) => a - b)
      return {
        rows: g.info.rows,
        cols: g.info.cols,
        medianKeyMs: runs[Math.floor(runs.length / 2)],
        p90KeyMs: runs[Math.floor(runs.length * 0.9)],
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
      }
    })
    budget('ready', readyMs, 'PERF_BUDGET_OPEN_MS')
    budget('first paint', firstPaintMs, 'PERF_BUDGET_PAINT_MS')
    budget('median key', stats.medianKeyMs, 'PERF_BUDGET_KEY_MS')
    console.log(JSON.stringify({ type, file, warm, appMs, readyMs, firstPaintMs, ...stats, errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  } else {
    const file = target ?? `${root}generated/large-document.docx`
    if (warm) await page.waitForTimeout(3000)
    const tOpen = performance.now()
    await open(page, file)
    await page.waitForFunction(() => window.__docxEditor, null, { timeout: 30000 })
    const readyMs = performance.now() - tOpen
    await page.waitForSelector('.docx-page-content span', { timeout: 30000 })
    const firstPaintMs = performance.now() - tOpen
    const stats = await page.evaluate(async () => {
      const e = window.__docxEditor
      const runs = []
      for (let i = 0; i < 30; i++) {
        const t = performance.now()
        e.run({ cmd: 'insertText', text: 'x' })
        runs.push(performance.now() - t)
      }
      runs.sort((a, b) => a - b)
      const scroller = document.querySelector('.view[data-active="true"] .canvas')?.parentElement
      let scrollMs = null
      if (scroller) {
        const t = performance.now()
        scroller.scrollTop = scroller.scrollHeight * 0.5
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
        scrollMs = performance.now() - t
      }
      return {
        pages: e.state.page.total,
        medianKeyMs: runs[Math.floor(runs.length / 2)],
        p90KeyMs: runs[Math.floor(runs.length * 0.9)],
        scrollMs,
        heapMb: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
        dom: {
          pageFrames: document.querySelectorAll('.docx-page').length,
          focusVeils: document.querySelectorAll('.wp-focus').length,
        },
      }
    })
    budget('ready', readyMs, 'PERF_BUDGET_OPEN_MS')
    budget('first paint', firstPaintMs, 'PERF_BUDGET_PAINT_MS')
    budget('median key', stats.medianKeyMs, 'PERF_BUDGET_KEY_MS')
    console.log(JSON.stringify({ type, file, warm, appMs, readyMs, firstPaintMs, ...stats, engineLog: infos.slice(-8), errors: logs, failures }, null, 2))
    if (failures.length) process.exitCode = 1
  }
} finally {
  await browser.close()
}
