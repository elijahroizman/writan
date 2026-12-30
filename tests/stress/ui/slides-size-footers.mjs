// The slide size, and slides' numbers, dates and footers: set in the inspector, undone, and there when
// the saved file is opened again.
import { check, done, launch, start } from './harness.mjs'

const { browser, page, logs } = await launch({ viewport: { width: 1400, height: 1000 }, locale: 'en-US' })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.waitForFunction(() => window.__slides?.slides?.length === 2)
  const run = (command) => page.evaluate((cmd) => window.__slides.run(cmd), command)
  const footers = () => page.evaluate(() => window.__slides.slides.map((s) => s.footers))
  const size = () => page.evaluate(() => [window.__slides.width, window.__slides.height])
  const section = (title) => page.locator('.section').filter({ has: page.locator('.section-title', { hasText: title }) })

  await run({ cmd: 'setActive', index: 1 })
  const panel = section('Footers')
  await panel.getByRole('button', { name: 'Footers' }).click()
  await panel.getByRole('switch', { name: 'Slide number' }).click()
  await panel.getByRole('switch', { name: 'Date' }).click()
  await panel.getByLabel('Footer text').fill('Draft')
  await panel.getByLabel('Footer text').press('Enter')
  const today = await page.evaluate(() => new Intl.DateTimeFormat('en-US').format(new Date()))
  const text = () => page.locator('.view[data-active=true] .sc-slide').innerText()
  const shown = await text()
  check('the slide shows its number, today and the footer', ['2', today, 'Draft'].every((t) => shown.split('\n').includes(t)), shown)
  check('and only that slide', !(await footers())[0].number)

  await panel.getByRole('switch', { name: 'On title slides' }).click()
  await panel.getByRole('button', { name: 'Use on every slide' }).click()
  check('title slides can go without', !(await footers())[0].number)
  await panel.getByRole('switch', { name: 'On title slides' }).click()
  check('and have them again', (await footers())[0].footer === 'Draft')

  await section('Slide size').getByRole('button', { name: 'Slide size' }).click()
  await section('Slide size').locator('select').selectOption('standard')
  await page.getByRole('button', { name: 'Cancel' }).click()
  check('cancelling leaves the size', (await size()).join() === '1280,720')
  await section('Slide size').locator('select').selectOption('standard')
  await page.getByRole('button', { name: 'Fit', exact: true }).click()
  await page.waitForFunction(() => window.__slides.width === 960)
  const box = await page.locator('.slide-item .slide-preview').first().boundingBox()
  check('the thumbnails take the new shape', Math.abs(box.width / box.height - 4 / 3) < 0.02, JSON.stringify(box))
  await run({ cmd: 'undo' })
  check('undo brings the size back', (await size()).join() === '1280,720')
  await run({ cmd: 'redo' })

  const width = section('Slide size').getByRole('textbox', { name: 'W' })
  await width.fill('8')
  await width.press('Enter')
  const height = section('Slide size').getByRole('textbox', { name: 'H' })
  await height.fill('10')
  await height.press('Enter')
  check('a size being typed waits for both sides', (await size()).join() === '960,720')
  await page.getByRole('button', { name: 'Resize slides' }).click()
  await page.getByRole('button', { name: 'Fill', exact: true }).click()
  await page.waitForFunction(() => window.__slides.width === 768 && window.__slides.height === 960)

  // The saved file, opened again.
  const again = await page.evaluate(async () => {
    const before = window.__slides
    const [bytes, was] = [Array.from(before.save()), before.slides.map((s) => s.footers)]
    return { bytes, was }
  })
  const opened = await page.evaluate(async (bytes) => {
    const e = await window.__slides.constructor.open(new Uint8Array(bytes))
    const out = { size: [e.width, e.height], footers: e.slides.map((s) => s.footers), titles: e.footersOnTitles }
    e.dispose()
    return out
  }, again.bytes)
  check('a saved file has the size', opened.size.join() === '768,960')
  check('and the footers', JSON.stringify(opened.footers) === JSON.stringify(again.was) && opened.titles, JSON.stringify(opened.footers))
} finally {
  await done(browser, logs)
}
