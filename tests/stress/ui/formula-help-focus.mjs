// Focus Mode hides the formula bar. The formula help box under it must not stay on screen, and
// the autocomplete for a formula typed in a cell must still show in Focus Mode. Turning Focus Mode
// on or off while typing in a cell moves the cell, and the help box must move with it.
// node tests/stress/ui/formula-help-focus.mjs
import { launch, start, check, done } from './harness.mjs'

const focusKey = process.platform === 'darwin' ? 'Meta+.' : 'Control+.'
const help = () => page.locator('.formula-help').count()
const focusOn = () => page.locator('.app[data-focus]').count()
// Where the help box is against the cell editor it's placed from: just under it or just over it,
// lined up with its left edge, as FormulaHelp places it.
const placement = () =>
  page.evaluate(async () => {
    await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
    const editor = document.activeElement
    const help = document.querySelector('.formula-help')
    if (!help || !editor || editor.classList.contains('formula-input')) return { placed: false, editor: editor?.className ?? null, help: !!help }
    const e = editor.getBoundingClientRect()
    const h = help.getBoundingClientRect()
    const left = Math.max(4, Math.min(e.left, window.innerWidth - 340))
    const placed = Math.abs(h.left - left) <= 2 && (Math.abs(h.top - (e.bottom + 4)) <= 2 || Math.abs(h.bottom - (e.top - 4)) <= 2)
    const round = (r) => ({ left: Math.round(r.left), top: Math.round(r.top), bottom: Math.round(r.bottom) })
    return { placed, editor: round(e), help: round(h) }
  })

const { browser, page, logs } = await launch({ hosted: false })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.locator('.formula-input').waitFor()

  await page.locator('.formula-input').click()
  await page.keyboard.type('=SU')
  await page.waitForFunction(() => document.querySelector('.formula-help'))
  check('help shows under the formula bar while typing in it', (await help()) === 1, String(await help()))
  // Clicking the bar makes it the anchor, so Focus Mode hides the element the help is placed under.
  await page.locator('.formula-input').click()
  await page.waitForFunction(() => document.querySelector('.formula-help'))

  await page.keyboard.press(focusKey)
  await page.waitForFunction(() => document.querySelector('.app[data-focus]'))
  check('focus mode hides the formula bar', await page.locator('.formula-bar').isHidden())
  await page.waitForFunction(() => !document.querySelector('.formula-help'))
  check('help goes when its anchor, the formula bar, is hidden', (await help()) === 0, String(await help()))

  await page.keyboard.press(focusKey)
  await page.waitForFunction(() => !document.querySelector('.app[data-focus]'))
  await page.locator('.formula-input').click()
  await page.waitForFunction(() => document.querySelector('.formula-help'))
  check('help comes back when the formula bar shows again', (await help()) === 1, String(await help()))
  await page.keyboard.press('Escape')
  await page.keyboard.press('Escape')
  await page.waitForFunction(() => !document.querySelector('.formula-help'))

  await page.keyboard.press(focusKey)
  await page.waitForFunction(() => document.querySelector('.app[data-focus]'))
  await page.locator('.sheet-grid').click({ position: { x: 240, y: 160 } })
  await page.keyboard.type('=SU')
  await page.waitForFunction(() => document.querySelector('.formula-help'))
  check('autocomplete works for a cell typed in focus mode', (await help()) === 1 && (await focusOn()) === 1, String(await help()))
  const box = await page.locator('.formula-help').boundingBox()
  check('the help box sits by the cell being typed in', !!box && box.y > 100, JSON.stringify(box))
  let at = await placement()
  check('the help box is placed from the cell editor', at.placed, JSON.stringify(at))

  // Focus Mode shows the formula bar again and moves the grid down while the cell is being typed in.
  await page.keyboard.press(focusKey)
  await page.waitForFunction(() => !document.querySelector('.app[data-focus]'))
  at = await placement()
  check('the help box follows the cell editor when focus mode turns off', at.placed, JSON.stringify(at))

  await page.keyboard.press(focusKey)
  await page.waitForFunction(() => document.querySelector('.app[data-focus]'))
  at = await placement()
  check('the help box follows the cell editor when focus mode turns on', at.placed, JSON.stringify(at))
} finally { await done(browser, logs) }
