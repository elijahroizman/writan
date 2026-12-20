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

  // ── 2. Lazy palette command (Settings) mounting after the palette closes
  await page.keyboard.press(`${mod}+k`)
  await page.locator('.palette-input').waitFor()
  await page.keyboard.type('Settings')
  await page.keyboard.press('Enter')
  await page.waitForSelector('.settings', { timeout: 10000 })
  await page.waitForTimeout(250)
  const inSettings = await page.evaluate(() => !!document.activeElement?.closest('.settings'))
  check('lazy Settings command from palette keeps focus in Settings', inSettings)

  await page.keyboard.press('/')
  await page.waitForFunction(() => !!document.activeElement?.closest('.settings-search'))
  await page.keyboard.type('theme')

  // ── 3. File opened while Settings is open does not steal focus from Settings
  const droppedDoc = join(S, 'S3-text-mixed-eol.txt')
  await open(page, droppedDoc)
  await page.waitForSelector('.view[data-active=true] .cm-content', { timeout: 15000 })
  await page.waitForTimeout(250)
  await page.keyboard.type('s')
  const settingsSearch = await page.evaluate(() => ({
    focused: !!document.activeElement?.closest('.settings-search'),
    value: document.querySelector('.settings-search input')?.value ?? '',
  }))
  check('file opened while Settings is open keeps focus in Settings search', settingsSearch.focused && settingsSearch.value === 'themes', JSON.stringify(settingsSearch))

  // Clear Settings search query, then close Settings: the newly opened text editor should now take focus.
  await page.keyboard.press('Escape')
  await page.keyboard.press('Escape')
  await page.waitForSelector('.settings', { state: 'detached' })
  await page.waitForTimeout(150)
  const droppedFocusedAfterDismiss = await page.evaluate(() => !!document.activeElement?.closest('.view[data-active=true] .cm-content'))
  await page.keyboard.type('after-settings-esc')
  const droppedText = await page.locator('.view[data-active=true] .cm-content').textContent()
  check(
    'closing Settings after a file opened focuses the new editor',
    droppedFocusedAfterDismiss && !!droppedText?.includes('after-settings-esc'),
    JSON.stringify({ droppedFocusedAfterDismiss, droppedText: droppedText?.slice(0, 60) }),
  )

  // ── 4. Convert with "Open in tab" focuses the newly opened tab: the text file, as Word
  const allTabsNow = await tabs(page)
  const docxTab = allTabsNow.find((t) => t.kind === 'docx')
  const textTab = allTabsNow.find((t) => t.kind === 'txt')
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), textTab.id)
  await page.waitForSelector('.view[data-active=true] .cm-content')

  await page.keyboard.press(`${mod}+k`)
  await page.locator('.palette-input').waitFor()
  await page.keyboard.type('Convert')
  await page.keyboard.press('Enter')
  await page.waitForSelector('.convert-dialog', { timeout: 10000 })
  await page.locator('#convert-docx').click()
  await page.waitForSelector('.convert-dialog', { state: 'detached', timeout: 15000 })
  await page.waitForFunction((before) => {
    const s = window.__workspace.useWorkspace.getState()
    return s.tabs.length > before && s.tabs.find((t) => t.id === s.activeId)?.kind === 'docx'
  }, allTabsNow.length, { timeout: 15000 })
  await page.waitForSelector('.view[data-active=true] .docx-page', { timeout: 15000 })
  await page.waitForTimeout(300)

  const convertFocused = await page.evaluate(() => !!document.activeElement?.closest('.view[data-active=true]'))
  check('Convert with "Open in tab" focuses the newly opened Word tab', convertFocused)
  await page.keyboard.type('converted-focus-ok')
  const typedInWord = await page
    .waitForFunction(() => document.querySelector('.view[data-active=true] .docx-page')?.textContent?.includes('converted-focus-ok'), null, { timeout: 5000 })
    .then(() => true, () => false)
  check('typing immediately enters the converted tab', typedInWord)

  // ── 5. Split view: switching panes via palette does not re-activate the other pane
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
  await page.waitForSelector('.view[data-active=true] .docx-page')
  const secondDocxId = await active(page)
  await page.evaluate(
    async ([leftId, rightId]) => {
      const ws = window.__workspace.useWorkspace.getState()
      ws.activate(leftId)
      await ws.splitWith(rightId)
      ws.activate(leftId)
    },
    [docxTab.id, secondDocxId],
  )
  await page.waitForSelector('.view[data-pane="left"][data-focused="true"]')
  await page.waitForSelector('.view[data-pane="right"]')

  await page.keyboard.press(`${mod}+k`)
  await page.locator('.palette-input').waitFor()
  await page.keyboard.type('Untitled')
  await page.keyboard.press('Enter')
  await page.waitForSelector('.palette', { state: 'detached' })
  await page.waitForTimeout(300)

  const splitActive = await active(page)
  const rightFocused = await page.evaluate(() => !!document.activeElement?.closest('.view[data-pane="right"][data-focused="true"]'))
  check('split view stays on the pane chosen in the palette', splitActive === secondDocxId && rightFocused, JSON.stringify({ splitActive, secondDocxId, rightFocused }))

  await page.evaluate(() => window.__workspace.useWorkspace.getState().splitWith(null))

  // ── 6. Excel chart selection keeps focus on the chart across tab switches and modals
  const xlsxTab = (await tabs(page)).find((t) => t.kind === 'xlsx')
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), xlsxTab.id)
  await page.waitForFunction(() => !!window.__sheets)
  await page.evaluate(() => {
    const s = window.__sheets
    s.run({ cmd: 'input', sheet: 0, row: 0, col: 0, text: 'A' })
    s.run({ cmd: 'input', sheet: 0, row: 0, col: 1, text: '10' })
    s.run({ cmd: 'input', sheet: 0, row: 1, col: 0, text: 'B' })
    s.run({ cmd: 'input', sheet: 0, row: 1, col: 1, text: '20' })
    s.run({ cmd: 'addChart', sheet: 0, range: { r0: 0, c0: 0, r1: 1, c1: 1 }, kind: 'column' })
  })
  const chart = page.locator('.view[data-active=true] .sg-chart').first()
  await chart.waitFor()
  await chart.click()
  const chartFocusedInitially = await page.evaluate(() => !!document.activeElement?.closest('.sg-chart'))
  check('clicking an Excel chart focuses the chart element', chartFocusedInitially)

  // Switch away and back: chart selection must stay focused instead of reverting to .sg-input.
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), docxTab.id)
  await page.waitForSelector('.view[data-active=true] .docx-page')
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), xlsxTab.id)
  await page.waitForSelector('.view[data-active=true] .sg-chart')
  await page.waitForTimeout(200)
  const chartFocusedAfterReturn = await page.evaluate(() => !!document.activeElement?.closest('.sg-chart'))
  check('returning to an Excel tab with a selected chart keeps chart focus', chartFocusedAfterReturn)

  // Activating an Excel tab with a selected chart while the palette is open exercises Grid's chart
  // focus effect behind the palette; dismissing the palette restores chart focus.
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), docxTab.id)
  await page.waitForSelector('.view[data-active=true] .docx-page')
  await page.keyboard.press(`${mod}+k`)
  await page.locator('.palette-input').waitFor()
  await startFocusLog()
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), xlsxTab.id)
  await page.waitForSelector('.view[data-active=true] .sg-chart')
  await page.waitForTimeout(200)
  const chartBehindPaletteLog = await stopFocusLog()
  const paletteKeptOverChart = await page.evaluate(() => document.activeElement?.classList.contains('palette-input') ?? false)
  check(
    'activating an Excel tab with a selected chart behind palette does not steal focus',
    paletteKeptOverChart && !chartBehindPaletteLog.some((e) => e.inView),
    JSON.stringify({ paletteKeptOverChart, chartBehindPaletteLog }),
  )
  await page.keyboard.press('Escape')
  await page.waitForSelector('.palette', { state: 'detached' })
  await page.waitForTimeout(150)
  check('dismissing palette restores focus to the selected Excel chart', await page.evaluate(() => !!document.activeElement?.closest('.sg-chart')))

  // ── 7. Locked-PDF password field: blocked behind palette, focused on normal open and tab return
  const lockedPdf = join(S, 'S2-password.pdf')
  await armReadGate(lockedPdf)
  await page.evaluate((p) => {
    void window.__workspace.useWorkspace.getState().openPaths([p])
  }, lockedPdf)
  await waitForHeldRead()

  await page.keyboard.press(`${mod}+k`)
  await page.locator('.palette-input').waitFor()
  await page.keyboard.type('pass')
  await startFocusLog()
  await releaseReadGate()
  await page.waitForSelector('.view[data-active=true] .password-box input[type="password"]', { timeout: 15000 })
  await page.waitForTimeout(250)
  await page.keyboard.type('word')
  const pdfFocusLog = await stopFocusLog()
  const pdfPaletteState = await page.evaluate(() => ({
    isPalette: document.activeElement?.classList.contains('palette-input') ?? false,
    value: document.querySelector('.palette-input')?.value ?? '',
  }))
  check(
    'locked-PDF password prompt does not steal focus from open palette',
    pdfPaletteState.isPalette && pdfPaletteState.value === 'password' && !pdfFocusLog.some((e) => e.inView),
    JSON.stringify({ pdfPaletteState, pdfFocusLog }),
  )
  await page.keyboard.press('Escape')
  await page.waitForSelector('.palette', { state: 'detached' })
  await page.waitForTimeout(150)
  check('dismissing palette focuses the locked-PDF password prompt that loaded behind it', await page.evaluate(() => !!document.activeElement?.closest('.password-box')))

  // Switching away and back to the locked PDF tab focuses the password input.
  const lockedTabId = await active(page)
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), docxTab.id)
  await page.waitForSelector('.view[data-active=true] .docx-page')
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), lockedTabId)
  await page.waitForSelector('.view[data-active=true] .password-box input[type="password"]')
  await page.waitForTimeout(150)
  check('switching back to a locked PDF tab focuses the password input', await page.evaluate(() => !!document.activeElement?.closest('.password-box')))

  // Normal open of a locked PDF (no modal open) focuses the password input immediately.
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().closeTab(id), lockedTabId)
  await open(page, lockedPdf)
  await page.waitForSelector('.view[data-active=true] .password-box input[type="password"]', { timeout: 15000 })
  await page.waitForTimeout(150)
  check('normal open of a locked PDF focuses the password input', await page.evaluate(() => !!document.activeElement?.closest('.password-box')))

  // ── 8. Non-modal panels (Share, Updates, Theme Editor) and background-tab modals
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), docxTab.id)
  await page.waitForSelector('.view[data-active=true] .docx-page')

  // Share panel: remounting the active editor behind Share panel keeps focus inside Share panel.
  await page.locator('.share-btn').click()
  await page.waitForSelector('.share-panel')
  await page.waitForTimeout(100)
  check('Share panel receives focus on open', await page.evaluate(() => !!document.activeElement?.closest('.share-panel')))
  await page.evaluate(async (id) => {
    const ed = window.__workspace.getEditor(id)
    const bytes = await ed.getBytes()
    window.__workspace.useWorkspace.getState().reloadBytes(id, bytes, false)
  }, docxTab.id)
  await page.waitForSelector('.view[data-active=true] .docx-page')
  await page.waitForTimeout(250)
  check('remounting active editor does not steal focus from Share panel', await page.evaluate(() => !!document.activeElement?.closest('.share-panel')))
  await page.keyboard.press('Escape')
  await page.waitForSelector('.share-panel', { state: 'detached' })

  // Delayed Update panel chunk mounting while the Command Palette is open must not steal focus.
  let releaseUpdateChunk = null
  const updateChunkBlocked = new Promise((r) => {
    releaseUpdateChunk = r
  })
  let sawUpdateChunk = false
  await page.route('**/UpdatePanel-*.js', async (route) => {
    sawUpdateChunk = true
    await updateChunkBlocked
    await route.continue()
  })
  await page.locator('.update-btn').click()
  await page.keyboard.press(`${mod}+k`)
  await page.locator('.palette-input').waitFor()
  await page.keyboard.type('upd')
  releaseUpdateChunk()
  await page.waitForSelector('.update-panel', { timeout: 15000 })
  await page.waitForTimeout(200)
  await page.keyboard.type('ate')
  const delayedUpdateState = await page.evaluate(() => ({
    isPalette: document.activeElement?.classList.contains('palette-input') ?? false,
    value: document.querySelector('.palette-input')?.value ?? '',
  }))
  await page.unroute('**/UpdatePanel-*.js')
  check(
    'delayed Update panel mount does not steal focus from open palette',
    sawUpdateChunk && delayedUpdateState.isPalette && delayedUpdateState.value === 'update',
    JSON.stringify({ sawUpdateChunk, delayedUpdateState }),
  )
  await page.keyboard.press('Escape')
  await page.waitForSelector('.palette', { state: 'detached' })
  if (await page.locator('.update-panel').count()) {
    await page.keyboard.press('Escape')
    await page.waitForSelector('.update-panel', { state: 'detached' })
  }

  // Update panel: receives focus on open and keeps it if the editor remounts behind it.
  await page.locator('.update-btn').click()
  await page.waitForSelector('.update-panel')
  await page.waitForTimeout(100)
  check('Update panel receives focus on open', await page.evaluate(() => !!document.activeElement?.closest('.update-panel')))
  await page.evaluate(async (id) => {
    const ed = window.__workspace.getEditor(id)
    const bytes = await ed.getBytes()
    window.__workspace.useWorkspace.getState().reloadBytes(id, bytes, false)
  }, docxTab.id)
  await page.waitForSelector('.view[data-active=true] .docx-page')
  await page.waitForTimeout(250)
  check('remounting active editor does not steal focus from Update panel', await page.evaluate(() => !!document.activeElement?.closest('.update-panel')))
  await page.keyboard.press('Escape')
  await page.waitForSelector('.update-panel', { state: 'detached' })

  // Theme Editor: clicking a tab in the titlebar still focuses the clicked tab's editor.
  await page.keyboard.press(`${mod}+,`)
  await page.waitForSelector('.settings')
  await page.locator('.settings-nav-item', { hasText: 'Appearance' }).click()
  await page.locator('button[title="Starts as a copy of the theme you’re using"]').click()
  await page.waitForSelector('[data-theme-editor]')
  await page.locator('.settings .settings-close, .modal-backdrop').first().click({ position: { x: 10, y: 10 } }).catch(() => {})
  if (await page.locator('.settings').count()) {
    await page.evaluate(() => document.querySelector('.modal-backdrop')?.dispatchEvent(new MouseEvent('mousedown', { bubbles: true })))
  }
  await page.waitForSelector('.settings', { state: 'detached' })
  await page.locator('[data-theme-editor] input').first().focus()
  const txtTab = (await tabs(page)).find((t) => t.path?.endsWith('S3-text-mixed-eol.txt'))
  // Its Word copy has the same title, and comes after it.
  await page.locator('.titlebar .tab', { hasText: txtTab.title }).first().click()
  await page.waitForSelector('.view[data-active=true] .cm-content')
  await page.waitForTimeout(200)
  const afterThemeTabClick = await page.evaluate(() => ({
    inCm: !!document.activeElement?.closest('.view[data-active=true] .cm-content'),
    activeTag: document.activeElement?.tagName,
    activeClass: document.activeElement?.className,
    activeId: window.__workspace.useWorkspace.getState().activeId,
    modals: Array.from(document.querySelectorAll('[aria-modal="true"], .modal-backdrop')).map((el) => el.className),
  }))
  check('clicking a tab while Theme Editor is open focuses the clicked tab', afterThemeTabClick.inCm, JSON.stringify(afterThemeTabClick))

  // Keyboard tab switch (Ctrl+2 / Cmd+2) while Theme Editor name input is focused moves focus to the target tab.
  const themeNameInput = page.locator('[data-theme-editor] input').first()
  await themeNameInput.focus()
  const nameBeforeSwitch = await themeNameInput.inputValue()
  const targetTabIndex = await page.evaluate((id) => {
    const ws = window.__workspace.useWorkspace.getState()
    const idx = ws.tabs.findIndex((t) => t.id === id)
    // Home is 1, tabs start at 2. Pick a different tab from the active one.
    return idx >= 0 && ws.tabs[idx].id !== ws.activeId ? idx + 2 : 2
  }, docxTab.id)
  await page.keyboard.press(`${mod}+Digit${targetTabIndex}`)
  await page.waitForTimeout(250)
  await page.keyboard.type('kbd')
  const afterThemeKeySwitch = await page.evaluate(() => ({
    inThemeEditor: !!document.activeElement?.closest('[data-theme-editor]'),
    inActiveView: !!document.activeElement?.closest('.view[data-active=true]'),
    themeName: document.querySelector('[data-theme-editor] input')?.value ?? '',
  }))
  check(
    'keyboard tab switch while Theme Editor is focused moves focus to the switched tab',
    !afterThemeKeySwitch.inThemeEditor && afterThemeKeySwitch.inActiveView && afterThemeKeySwitch.themeName === nameBeforeSwitch,
    JSON.stringify({ nameBeforeSwitch, afterThemeKeySwitch }),
  )
  await page.locator('[data-theme-editor] button[aria-label="Close"], [data-theme-editor] .icon-btn').first().click().catch(() => {})

  // Background-tab modal: a modal left open inside an inert background tab does not block another tab.
  const pdfTab = (await tabs(page)).find((t) => t.path?.endsWith('S1-pdf-evil-links.pdf'))
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), pdfTab.id)
  await page.waitForSelector('.view[data-active=true] .pdf-container')
  await page.locator('.view[data-active=true] button', { hasText: 'Sign' }).first().click()
  await page.locator('.view[data-active=true] button.sign-new', { hasText: 'Add signature' }).click()
  await page.waitForSelector('.view[data-active=true] .signature-dialog[aria-modal="true"]')
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), txtTab.id)
  await page.waitForSelector('.view[data-active=true] .cm-content')
  await page.waitForTimeout(200)
  check(
    'a modal left open in a background tab does not block focus on the active tab',
    await page.evaluate(() => !!document.activeElement?.closest('.view[data-active=true] .cm-content')),
  )
} finally {
  await done(browser, logs)
}
