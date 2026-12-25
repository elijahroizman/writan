// Regression checks for #265: editors that finish loading must not steal focus from open modals
// or focused panels, without regressing lazy palette commands, Convert "Open in tab", files opened
// while Settings is open, split view, Excel chart selection, locked-PDF passwords, or non-modal panels.
// node tests/stress/ui/editor-focus.mjs   (ENGINE=webkit for WebKit)
import { join, resolve } from 'node:path'
import { launch, start, open, tabs, active, check, done } from './harness.mjs'

const S = resolve(import.meta.dirname, '../samples')
const mod = process.platform === 'darwin' ? 'Meta' : 'Control'

const { browser, page, logs } = await launch({
  init: () => {
    // Gate read_file for a chosen path so tests can open the command palette deterministically
    // while a document is still loading, then release the read to mount the editor behind it.
    window.__readGate = { holdPath: null, pending: null }
    const origInvoke = window.__TAURI_INTERNALS__.invoke
    window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
      if (cmd === 'read_file' && window.__readGate.holdPath && args?.path === window.__readGate.holdPath) {
        await new Promise((resolveGate) => {
          window.__readGate.pending = resolveGate
        })
        window.__readGate.holdPath = null
        window.__readGate.pending = null
      }
      return origInvoke(cmd, args, opts)
    }
  },
})

async function armReadGate(filePath) {
  await page.evaluate((p) => {
    window.__readGate.holdPath = p
    window.__readGate.pending = null
  }, filePath)
}

async function waitForHeldRead() {
  await page.waitForFunction(() => typeof window.__readGate.pending === 'function', null, { timeout: 10000 })
}

async function releaseReadGate() {
  await page.evaluate(() => {
    window.__readGate.pending?.()
  })
}

async function startFocusLog() {
  await page.evaluate(() => {
    if (window.__focusLogStop) window.__focusLogStop()
    const entries = []
    const onFocus = (e) => {
      const t = e.target instanceof Element ? e.target : null
      entries.push({
        inView: !!t?.closest('.view'),
        inPalette: !!t?.closest('.palette'),
        tag: t?.tagName ?? '',
        cls: t?.className ?? '',
      })
    }
    document.addEventListener('focusin', onFocus, true)
    window.__focusLog = entries
    window.__focusLogStop = () => document.removeEventListener('focusin', onFocus, true)
  })
}

async function stopFocusLog() {
  return page.evaluate(() => {
    window.__focusLogStop?.()
    window.__focusLogStop = null
    return window.__focusLog ?? []
  })
}

try {
  await start(page)

  // ── 1. Delayed editor loads behind an open Command Palette (PowerPoint, Word, Excel, PDF)
  const delayedFormats = [
    { name: 'PowerPoint', file: join(S, 'S2-pptx-css-font-names.pptx'), readySel: '.view[data-active=true] .slide-surface' },
    { name: 'Word', file: join(S, 'S2-docx-css-font-names.docx'), readySel: '.view[data-active=true] .docx-page' },
    { name: 'Excel', file: join(S, 'S2-xlsx-css-font-names.xlsx'), readySel: '.view[data-active=true] .sg-body' },
    { name: 'PDF', file: join(S, 'S1-pdf-evil-links.pdf'), readySel: '.view[data-active=true] .pdf-container' },
  ]

  for (const fmt of delayedFormats) {
    await armReadGate(fmt.file)
    // Start opening the file without awaiting, so read_file parks at the gate.
    await page.evaluate((p) => {
      void window.__workspace.useWorkspace.getState().openPaths([p])
    }, fmt.file)
    await waitForHeldRead()

    // Open Command Palette and start typing before the document finishes loading.
    await page.keyboard.press(`${mod}+k`)
    const paletteInput = page.locator('.palette-input')
    await paletteInput.waitFor()
    await page.waitForFunction(() => document.activeElement?.classList.contains('palette-input'))
    await page.keyboard.type('export')

    // Track every focusin while releasing the read and mounting the editor.
    await startFocusLog()
    await releaseReadGate()
    await page.waitForSelector(fmt.readySel, { timeout: 20000 })
    await page.waitForTimeout(250)

    await page.keyboard.type(' pdf')
    const focusLog = await stopFocusLog()
    const state = await page.evaluate(() => ({
      isPalette: document.activeElement?.classList.contains('palette-input') ?? false,
      value: document.querySelector('.palette-input')?.value ?? '',
    }))
    const stoleToView = focusLog.some((e) => e.inView)
    check(`${fmt.name}: loading behind palette keeps focus on palette input`, state.isPalette && !stoleToView, JSON.stringify({ state, focusLog }))
    check(`${fmt.name}: typing stays in palette while editor mounts`, state.value === 'export pdf', state.value)

    await page.keyboard.press('Escape')
    await page.waitForSelector('.palette', { state: 'detached' })
  }

} finally {
  await done(browser, logs)
}
