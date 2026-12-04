// Locks in per-format Office WASM isolation, lazy Home screen loading (no collab/updater/themes/
// focus/arrivals chunks on startup), and retry after a transient WASM load failure.
import { resolve } from 'node:path'
import { launch, start, open, check, done } from './harness.mjs'

const SAMPLES = resolve(import.meta.dirname, '../samples')
const mdRecents = () => {
  localStorage.setItem('workspace.recents', JSON.stringify([{ path: '/notes/Ideas.md', kind: 'md', openedAt: Date.now() }]))
}

function trackRequests(page) {
  const urls = []
  page.on('request', (req) => urls.push(new URL(req.url()).pathname))
  return urls
}

const wasms = (urls) => [...new Set(urls.filter((u) => /\.wasm$/.test(u)).map((u) => u.split('/').pop()))]
const jsAssets = (urls) => [...new Set(urls.filter((u) => /\/assets\/[^/]+\.js$/.test(u)).map((u) => u.split('/').pop()))]

// 1. Cold Home screen with Markdown recents: zero Office WASM and zero deferred startup chunks.
{
  const { browser, page, logs } = await launch({ tauri: true, init: mdRecents })
  try {
    const urls = trackRequests(page)
    await start(page)
    // Wait past the idle preload window (timeout 3000ms) so background warm-ups would have fired.
    await page.waitForTimeout(3300)
    const loadedWasm = wasms(urls)
    const loadedJs = jsAssets(urls)
    check('Home screen fetches zero Office WASM modules', loadedWasm.length === 0, loadedWasm.join(', '))
    const forbidden = [/^(session|updater|UpdatePanel|themes|themeCss|FocusMode|Arrivals|cursors|identity)-/]
    const leaked = loadedJs.filter((f) => forbidden.some((re) => re.test(f)))
    check('Home screen defers collab/session, updater, themes, focus, arrivals, cursors, and identity chunks', leaked.length === 0, leaked.join(', '))

    // Opening a spreadsheet loads ONLY the sheets WASM module.
    await open(page, resolve(SAMPLES, 'S2-xlsx-hidden-first.xlsx'))
    await page.waitForFunction(() => window.__sheets?.sheets.length === 3)
    const afterXlsx = wasms(urls)
    check('opening .xlsx loads office_sheets_wasm only', afterXlsx.length === 1 && /^office_sheets_wasm_bg-/.test(afterXlsx[0]), afterXlsx.join(', '))
  } finally {
    await done(browser, logs)
  }
}

// 2. Fresh context opening .docx loads ONLY office_word_wasm, and recovers from a transient failure.
{
  const { browser, page, logs } = await launch({ tauri: true, init: mdRecents })
  try {
    const urls = trackRequests(page)
    let allowWordWasm = false
    let blockedCount = 0
    await page.route(/office_word_wasm_bg-.*\.wasm$/, async (route) => {
      if (!allowWordWasm) {
        blockedCount++
        await route.abort('failed')
        return
      }
      await route.continue()
    })
    await start(page)
    await open(page, resolve(SAMPLES, 'S2-docx-css-font-names.docx'))
    await page.locator('.view[data-active=true] .center-state', { hasText: /Couldn/ }).waitFor({ timeout: 10000 })
    check('transient Word WASM fetch failure surfaces error state without crashing app', blockedCount >= 1, `blocked=${blockedCount}`)

    // Re-enable network, close failed tab and reopen: loadEngine must retry instead of reusing the rejected promise.
    allowWordWasm = true
    await page.evaluate(() => {
      const ws = window.__workspace.useWorkspace.getState()
      for (const tab of [...ws.tabs]) ws.closeTab(tab.id)
    })
    await open(page, resolve(SAMPLES, 'S2-docx-css-font-names.docx'))
    await page.waitForFunction(() => !!window.__docxEditor, null, { timeout: 15000 })
    const afterDocx = wasms(urls)
    check('reopening .docx after transient WASM failure succeeds and loads office_word_wasm only', afterDocx.length === 1 && /^office_word_wasm_bg-/.test(afterDocx[0]), afterDocx.join(', '))
  } finally {
    // Expected failed-network console errors from the intentional route.abort above; never suppress pageerror.
    const unexpected = logs.filter((l) => l.startsWith('[pageerror]') || !/Failed to fetch|net::ERR_FAILED|WordDoc|WebAssembly/i.test(l))
    await done(browser, unexpected)
  }
}

// 3. Fresh context opening .pptx loads ONLY office_slides_wasm.
{
  const { browser, page, logs } = await launch({ tauri: true, init: mdRecents })
  try {
    const urls = trackRequests(page)
    await start(page)
    await open(page, resolve(SAMPLES, 'S1-pptx-evil-links.pptx'))
    await page.waitForFunction(() => !!window.__slides, null, { timeout: 15000 })
    const afterPptx = wasms(urls)
    check('opening .pptx loads office_slides_wasm only', afterPptx.length === 1 && /^office_slides_wasm_bg-/.test(afterPptx[0]), afterPptx.join(', '))
  } finally {
    await done(browser, logs)
  }
}
