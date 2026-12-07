// Focus Mode hides the formula bar. The formula help box under it must not stay on screen, and
// the autocomplete for a formula typed in a cell must still show in Focus Mode.
// node tests/stress/ui/formula-help-focus.mjs
import { launch, start, check, done } from './harness.mjs'

const focusKey = process.platform === 'darwin' ? 'Meta+.' : 'Control+.'
const help = () => page.locator('.formula-help').count()
const focusOn = () => page.locator('.app[data-focus]').count()

const { browser, page, logs } = await launch({ tauri: false })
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
} finally { await done(browser, logs) }
