// End-to-end tests for fine-grained React engine subscriptions across Sheets, Slides, and Word:
// - Sheets cell navigation stays isolated to leaf components with 1 commit per move (0 Workbench/canvas-bar renders)
// - Slides text caret moves re-render only SlideCanvas (10/10 renders on sc-viewport, 0 on shell/inspector/notes)
// - Slides shape nudges commit once per move (no SlideCanvas/NumberField double commit) and update X/Y fields
// - NumberField ignores non-numeric input, cancels on Escape, commits once on ArrowUp+blur (preserving fractional x), and commits once on Enter
// - PresentMode stays subscribed to slide visibility/order updates while presenting
// - Word outline highlights a newly created heading immediately when its heading list updates
// node tests/stress/ui/editor-subscriptions.mjs
import { launch, start, check, done } from './harness.mjs'

const fiberHookInit = () => {
  let totalCommits = 0
  let totalComponentRenders = 0
  let recording = false
  let prevFibers = new Set()
  let latestRoot = null
  const byHostClass = Object.create(null)

  function firstHostClass(fiber) {
    let cur = fiber.child
    let depth = 0
    while (cur && depth < 6) {
      if (cur.tag === 5 && cur.stateNode && typeof cur.stateNode.className === 'string') {
        return cur.stateNode.className
      }
      cur = cur.child
      depth++
    }
    return null
  }

  function collectAll(fiber, set) {
    if (!fiber) return
    set.add(fiber)
    collectAll(fiber.child, set)
    collectAll(fiber.sibling, set)
  }

  function walkRendered(fiber, nextFibers) {
    if (!fiber) return
    nextFibers.add(fiber)
    if (!prevFibers.has(fiber) && (fiber.flags & 1) !== 0 && fiber.type) {
      if (typeof fiber.type === 'function' || (typeof fiber.type === 'object' && fiber.type?.type)) {
        totalComponentRenders++
        const cls = firstHostClass(fiber)
        if (cls) {
          for (const token of cls.split(/\s+/)) {
            if (token) byHostClass[token] = (byHostClass[token] || 0) + 1
          }
        }
      }
    }
    walkRendered(fiber.child, nextFibers)
    walkRendered(fiber.sibling, nextFibers)
  }

  window.__renderStats = {
    reset() {
      totalCommits = 0
      totalComponentRenders = 0
      for (const k of Object.keys(byHostClass)) delete byHostClass[k]
      prevFibers = new Set()
      if (latestRoot) collectAll(latestRoot.current, prevFibers)
      recording = true
    },
    stop() {
      recording = false
      return { totalCommits, totalComponentRenders, byHostClass: { ...byHostClass } }
    },
  }

  window.__REACT_DEVTOOLS_GLOBAL_HOOK__ = {
    supportsFiber: true,
    inject() {
      return 1
    },
    onCommitFiberRoot(_id, root) {
      latestRoot = root
      if (!recording) return
      totalCommits++
      const nextFibers = new Set()
      walkRendered(root.current, nextFibers)
      prevFibers = nextFibers
    },
    onCommitFiberUnmount() {},
  }
}

const { browser, page, logs } = await launch({ init: fiberHookInit })

try {
  await start(page)

  // ── 1. Sheets: isolated cell navigation subscriptions
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => !!window.__sheets)
  await page.waitForSelector('.sg-cells')

  const sheetsStats = await page.evaluate(async () => {
    const e = window.__sheets
    const sheet = e.state.sheet
    e.run({ cmd: 'input', sheet, row: 0, col: 0, text: 'Alpha' })
    e.run({ cmd: 'input', sheet, row: 1, col: 1, text: 'Beta' })
    e.run({ cmd: 'select', sheet, anchor: [0, 0], focus: [0, 0] })
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))

    window.__renderStats.reset()
    for (let i = 1; i <= 10; i++) {
      e.run({ cmd: 'select', sheet, anchor: [i % 4, Math.floor(i / 4)], focus: [i % 4, Math.floor(i / 4)] })
      await new Promise((res) => setTimeout(res, 0))
    }
    const stats = window.__renderStats.stop()

    e.run({ cmd: 'select', sheet, anchor: [1, 1], focus: [1, 1] })
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
    const formulaValue = document.querySelector('.view[data-active="true"] .formula-input')?.value ?? ''
    const cellRef = document.querySelector('.view[data-active="true"] .formula-address')?.textContent ?? ''
    return { stats, formulaValue, cellRef }
  })
  check('Sheets cell moves commit once per move', sheetsStats.stats.totalCommits === 10, JSON.stringify(sheetsStats.stats))
  check(
    'Sheets cell moves skip Workbench/canvas-bar and render only Grid + formula/cell leaves',
    sheetsStats.stats.totalComponentRenders <= 55 &&
      (sheetsStats.stats.byHostClass.workbench ?? 0) === 0 &&
      (sheetsStats.stats.byHostClass['canvas-bar'] ?? 0) === 0 &&
      (sheetsStats.stats.byHostClass['sg-scroller'] ?? 0) === 10 &&
      (sheetsStats.stats.byHostClass['formula-bar'] ?? 0) === 10,
    JSON.stringify(sheetsStats.stats),
  )
  check('Sheets formula bar reflects selected cell', sheetsStats.formulaValue === 'Beta' && sheetsStats.cellRef === 'B2', JSON.stringify(sheetsStats))

  // ── 2. Slides: text caret moves + shape nudges + NumberField + PresentMode
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.waitForFunction(() => !!window.__slides)
  await page.waitForSelector('.view[data-active="true"] .sc-slide')

  const slidesCaretStats = await page.evaluate(async () => {
    const e = window.__slides
    e.run({ cmd: 'insertTextBox' })
    const el = e.elements[e.elements.length - 1]
    e.run({ cmd: 'beginEdit', id: Number(el.id), x: null, y: null })
    e.run({ cmd: 'insertText', text: 'Hello subscription isolation' })
    // The slide strip draws its thumbnails in stages, each a frame and a timer after the last, so
    // count only once nothing has rendered for a while.
    for (let i = 0; i < 50; i++) {
      window.__renderStats.reset()
      await new Promise((r) => setTimeout(r, 100))
      if (window.__renderStats.stop().totalCommits === 0) break
    }

    window.__renderStats.reset()
    for (let i = 0; i < 10; i++) {
      e.run({ cmd: 'moveCaret', to: i % 2 === 0 ? 'left' : 'right', extend: false })
      await new Promise((res) => setTimeout(res, 0))
    }
    return window.__renderStats.stop()
  })
  check('Slides text caret moves commit once per move', slidesCaretStats.totalCommits === 10, JSON.stringify(slidesCaretStats))
  check(
    'Slides text caret moves render only SlideCanvas',
    slidesCaretStats.totalComponentRenders === 10 &&
      (slidesCaretStats.byHostClass['sc-viewport'] ?? 0) === 10 &&
      (slidesCaretStats.byHostClass.workbench ?? 0) === 0 &&
      (slidesCaretStats.byHostClass['notes-pane'] ?? 0) === 0 &&
      (slidesCaretStats.byHostClass['canvas-bar'] ?? 0) === 0,
    JSON.stringify(slidesCaretStats),
  )

  const slidesNudgeStats = await page.evaluate(async () => {
    const e = window.__slides
    e.run({ cmd: 'endEdit' })
    const el = e.elements[e.elements.length - 1]
    e.run({ cmd: 'selectFrames', ids: [Number(el.id)] })
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))

    window.__renderStats.reset()
    for (let i = 0; i < 10; i++) {
      e.run({ cmd: 'moveFrames', ids: [Number(el.id)], dx: 5, dy: 0 })
      await new Promise((res) => setTimeout(res, 0))
    }
    const stats = window.__renderStats.stop()
    const updatedEl = e.elements.find((x) => x.id === el.id)
    const xInput = Array.from(document.querySelectorAll('.view[data-active="true"] .pane.right label.field'))
      .find((lbl) => lbl.querySelector('.field-label')?.textContent === 'X')
      ?.querySelector('input')
    return { stats, expectedX: Math.round(updatedEl.x), inputX: Number(xInput?.value ?? NaN) }
  })
  check(
    'Slides shape nudges commit once per move and skip Workbench/notes/canvas-bar',
    slidesNudgeStats.stats.totalCommits === 10 &&
      (slidesNudgeStats.stats.byHostClass.workbench ?? 0) === 0 &&
      (slidesNudgeStats.stats.byHostClass['notes-pane'] ?? 0) === 0 &&
      (slidesNudgeStats.stats.byHostClass['canvas-bar'] ?? 0) === 0,
    JSON.stringify(slidesNudgeStats.stats),
  )
  check('Slides inspector X field updates after shape nudges', slidesNudgeStats.expectedX === slidesNudgeStats.inputX, JSON.stringify(slidesNudgeStats))

  // Instrument engine.run to verify exact setBox commits from NumberField.
  await page.evaluate(() => {
    const e = window.__slides
    const orig = e.run.bind(e)
    window.__setBoxCalls = []
    e.run = (cmd) => {
      if (cmd?.cmd === 'setBox') window.__setBoxCalls.push(cmd.x)
      return orig(cmd)
    }
  })

  const xField = page.locator('.view[data-active="true"] .pane.right label.field', { has: page.locator('.field-label', { hasText: /^X$/ }) }).locator('input')
  const beforeX = Number(await xField.inputValue())

  // Invalid text must not commit 0.
  await xField.click()
  await xField.fill('abc')
  await xField.press('Enter')
  const invalidCheck = await page.evaluate(() => ({ calls: [...window.__setBoxCalls], x: Math.round(window.__slides.elements.find((x) => x.id === window.__slides.state.frames[0]).x) }))
  check('NumberField ignores wholly non-numeric input without committing 0', invalidCheck.calls.length === 0 && invalidCheck.x === beforeX, JSON.stringify(invalidCheck))

  // Escape must cancel without committing.
  await xField.click()
  await xField.fill('999')
  await xField.press('Escape')
  const escapeCheck = await page.evaluate(() => ({ calls: [...window.__setBoxCalls], x: Math.round(window.__slides.elements.find((x) => x.id === window.__slides.state.frames[0]).x) }))
  check('NumberField Escape cancels without committing', escapeCheck.calls.length === 0 && escapeCheck.x === beforeX && Number(await xField.inputValue()) === beforeX, JSON.stringify(escapeCheck))

  // ArrowUp on fractional value (100.4) followed by blur must commit once with 101.4 (not a second time with 101).
  await page.evaluate(() => {
    const e = window.__slides
    const el = e.elements.find((x) => x.id === e.state.frames[0])
    e.run({ cmd: 'setBox', id: Number(el.id), x: 100.4, y: el.y, w: el.width, h: el.height, rot: el.rotation })
    window.__setBoxCalls = []
  })
  await xField.click()
  await xField.press('ArrowUp')
  await xField.evaluate((el) => el.blur())
  const nudgeCheck = await page.evaluate(() => ({ calls: [...window.__setBoxCalls], x: window.__slides.elements.find((x) => x.id === window.__slides.state.frames[0]).x }))
  check('NumberField ArrowUp + blur commits once and preserves fractional precision', nudgeCheck.calls.length === 1 && Math.abs(nudgeCheck.calls[0] - 101.4) < 1e-6 && Math.abs(nudgeCheck.x - 101.4) < 1e-6, JSON.stringify(nudgeCheck))

  // Enter must commit once (no duplicate commit on subsequent blur).
  await page.evaluate(() => {
    window.__setBoxCalls = []
  })
  await xField.click()
  await xField.fill('250')
  await xField.press('Enter')
  const enterCheck = await page.evaluate(() => ({ calls: [...window.__setBoxCalls], x: Math.round(window.__slides.elements.find((x) => x.id === window.__slides.state.frames[0]).x) }))
  check('NumberField Enter commits exactly once', enterCheck.calls.length === 1 && enterCheck.calls[0] === 250 && enterCheck.x === 250, JSON.stringify(enterCheck))

  // PresentMode stays subscribed to slide visibility/order changes while presenting:
  // tracks the shown slide by ID across reorders, falls back when the current last slide is hidden,
  // and handles hiding all slides + pressing navigation keys without throwing.
  const visibleBefore = await page.evaluate(() => {
    const e = window.__slides
    while (e.slides.length < 3) e.run({ cmd: 'addSlide', after: e.slides.length - 1, layout: null })
    e.run({ cmd: 'setActive', index: e.slides.length - 1 })
    return e.slides.filter((s) => !s.hidden).length
  })
  await page.locator('.view[data-active="true"] .pane.right button', { hasText: 'Play from this slide' }).click()
  await page.waitForSelector('.present-hud')
  const hudBefore = await page.locator('.present-hud').textContent()
  // Move the currently shown last slide to position 0: it stays visible at 1 / 3.
  await page.evaluate(() => {
    const e = window.__slides
    e.run({ cmd: 'moveSlide', from: e.slides.length - 1, to: 0 })
  })
  await page.waitForFunction((expected) => document.querySelector('.present-hud')?.textContent?.includes(`1 / ${expected}`), visibleBefore)
  const hudAfterReorder = await page.locator('.present-hud').textContent()
  // Hide that moved slide at index 0: fallback stays at position 1 (1 / 2) with a visible slide.
  await page.evaluate(() => {
    window.__slides.run({ cmd: 'toggleHidden', indexes: [0] })
  })
  await page.waitForFunction((expected) => document.querySelector('.present-hud')?.textContent?.includes(`1 / ${expected}`), visibleBefore - 1)
  const hudAfterHideCurrent = await page.locator('.present-hud').textContent()
  const hasVisibleSlideAfterHide = await page.evaluate(() => !!document.querySelector('.present .slide-surface'))
  // Advance to the last remaining slide (2 / 2) and hide it: HUD clamps cleanly to 1 / 1.
  await page.keyboard.press('End')
  await page.waitForFunction((expected) => document.querySelector('.present-hud')?.textContent?.includes(`${expected} / ${expected}`), visibleBefore - 1)
  await page.evaluate(() => {
    const e = window.__slides
    e.run({ cmd: 'toggleHidden', indexes: [e.slides.length - 1] })
  })
  await page.waitForFunction((expected) => document.querySelector('.present-hud')?.textContent?.includes(`${expected} / ${expected}`), visibleBefore - 2)
  const hudAfterHideLast = await page.locator('.present-hud').textContent()
  // Hide all remaining visible slides and press navigation keys: HUD shows 0 / 0 with no error.
  await page.evaluate(() => {
    const e = window.__slides
    const remaining = e.slides.flatMap((s, i) => (s.hidden ? [] : [i]))
    e.run({ cmd: 'toggleHidden', indexes: remaining })
  })
  await page.waitForFunction(() => document.querySelector('.present-hud')?.textContent?.includes('0 / 0'))
  await page.keyboard.press('ArrowRight')
  await page.keyboard.press('ArrowLeft')
  await page.keyboard.press('Home')
  await page.keyboard.press('End')
  const hudEmpty = await page.locator('.present-hud').textContent()
  await page.keyboard.press('Escape')
  await page.waitForSelector('.present-hud', { state: 'detached' })
  check(
    'PresentMode tracks moved slide, keeps fallback position, clamps last slide, and handles all-hidden navigation',
    !!hudBefore?.includes(`${visibleBefore} / ${visibleBefore}`) &&
      !!hudAfterReorder?.includes(`1 / ${visibleBefore}`) &&
      !!hudAfterHideCurrent?.includes(`1 / ${visibleBefore - 1}`) &&
      hasVisibleSlideAfterHide &&
      !!hudAfterHideLast?.includes(`${visibleBefore - 2} / ${visibleBefore - 2}`) &&
      !!hudEmpty?.includes('0 / 0'),
    `before=${hudBefore} reordered=${hudAfterReorder} afterHide=${hudAfterHideCurrent} afterHideLast=${hudAfterHideLast} empty=${hudEmpty}`,
  )

  // ── 3. Word: outline highlights newly created heading immediately without a caret move
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
  await page.waitForSelector('.view[data-active="true"] .docx-viewport .docx-page')
  await page.waitForFunction(() => !!window.__docxEditor)

  await page.evaluate(() => {
    const ed = window.__docxEditor
    ed.run({ cmd: 'insertText', text: 'Intro Heading' })
    ed.run({ cmd: 'style', id: 'Heading1' })
  })
  await page.waitForFunction(
    () => {
      const items = document.querySelectorAll('.view[data-active="true"] .pane.left .outline-item')
      return items.length === 1 && items[0].textContent?.includes('Intro Heading')
    },
    null,
    { timeout: 5000 },
  )
  const headingActive = await page.evaluate(() =>
    document.querySelector('.view[data-active="true"] .pane.left .outline-item')?.classList.contains('active') ?? false,
  )
  check('Word outline highlights newly created heading immediately at the same engine tick', headingActive)

  const pageErrors = logs.filter((l) => l.startsWith('[pageerror]'))
  check('no unhandled page errors', pageErrors.length === 0, pageErrors.join('\n'))
} finally {
  await done(browser)
}
