// A right-to-left sheet has column A at the right, and the pointer, the keyboard, resizing, scrolling
// and frozen panes all go the way its columns do.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, check, done, TMP } from './harness.mjs'

const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  const saved = await page.evaluate(() => {
    const e = window.__sheets
    const rows = Array.from({ length: 60 }, (_, r) => Array.from({ length: 40 }, (_, c) => `r${r}c${c}`).join('\t'))
    e.run({ cmd: 'paste', sheet: 0, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: rows.join('\n') })
    return [...e.save()]
  })
  const zip = await JSZip.loadAsync(new Uint8Array(saved))
  const part = 'xl/worksheets/sheet1.xml'
  const xml = await zip.file(part).async('string')
  const view1 = '<sheetViews><sheetView rightToLeft="1" workbookViewId="0"/></sheetViews>'
  zip.file(part, /<sheetViews>/.test(xml) ? xml.replace(/<sheetViews>[^]*?<\/sheetViews>/, view1) : xml.replace(/(<sheetFormatPr|<cols|<sheetData)/, `${view1}$1`))
  mkdirSync(TMP, { recursive: true })
  const path = join(TMP, 'right-to-left.xlsx')
  writeFileSync(path, await zip.generateAsync({ type: 'nodebuffer' }))
  await open(page, path)
  await page.waitForFunction(() => window.__sheets?.geometryOf(0).info.rtl)

  const view = page.locator('.view[data-active="true"]')
  const scroller = view.locator('.sg-scroller')
  const box = await scroller.evaluate((el) => { const b = el.getBoundingClientRect(); return { right: b.left + el.clientLeft + el.clientWidth, top: b.top, width: el.clientWidth } })
  const frames = () => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
  /** A point `dx` from the row numbers towards the left, and `dy` under the column letters. */
  const at = (dx, dy) => [box.right - 46 - dx, box.top + 22 + dy]
  const focus = () => page.evaluate(() => window.__sheets.state.focus.join())
  const textAt = (dx, dy) => page.evaluate(([x, y]) => {
    const pane = document.elementFromPoint(x, y)?.closest('.sg-pane, .sg-body')
    const cells = [...(pane?.querySelectorAll('.sg-cells .gr.clip') ?? [])]
    return cells.find((s) => { const b = s.getBoundingClientRect(); return x >= b.left && x < b.right && y >= b.top && y < b.bottom })?.textContent ?? null
  }, at(dx, dy))

  const head = await view.locator('.sg-colhead', { hasText: /^A$/ }).boundingBox()
  check('column A is at the right, beside the row numbers', Math.abs(head.x + head.width - (box.right - 46)) < 1.5, `${head.x + head.width} ${box.right}`)
  check('its cells are under it', (await textAt(20, 30)) === 'r1c0' && (await textAt(84, 30)) === 'r1c1', await textAt(84, 30))
  await page.mouse.click(...at(84, 30))
  check('a click picks the cell under it', (await focus()) === '1,1', await focus())
  await page.keyboard.press('ArrowLeft')
  check('the left arrow goes to the next column', (await focus()) === '1,2', await focus())
  await page.keyboard.press('ArrowRight')
  await page.keyboard.press('Tab')
  check('the right arrow goes back, and Tab on', (await focus()) === '1,2', await focus())
  const cursor = await view.locator('.sg-body > .sg-cur').boundingBox()
  check('the outline is round the picked cell', Math.abs(cursor.x + cursor.width - at(128, 0)[0]) < 3, `${cursor.x + cursor.width}`)
  await page.keyboard.type('123')
  const editor = await view.locator('.sg-editor').boundingBox()
  check('typing opens the editor on it', Math.abs(editor.x + editor.width - at(128, 0)[0]) < 3, `${editor.x + editor.width}`)
  await page.keyboard.press('Escape')

  // The edge of a column is at its left, and pulling it left makes the column wider.
  await page.mouse.move(...at(64, -10))
  await page.mouse.down()
  await page.mouse.move(...at(104, -10), { steps: 3 })
  await frames()
  await page.mouse.up()
  check('dragging a column’s left edge widens it', await page.evaluate(() => Math.abs(window.__sheets.geometryOf(0).x(1) - 104) <= 1), await page.evaluate(() => String(window.__sheets.geometryOf(0).x(1))))

  // Scrolling is to the left, and going to a far cell gets there.
  await page.mouse.click(...at(20, 30))
  for (let i = 0; i < 30; i++) await page.keyboard.press('ArrowLeft')
  await frames()
  const far = await view.locator('.sg-body > .sg-cur').boundingBox()
  check('the arrow keys bring a far column into view', far.x >= box.right - box.width - 2 && far.x + far.width <= box.right - 46 + 2 && (await scroller.evaluate((el) => el.scrollLeft)) < 0, JSON.stringify(far))

  await page.evaluate(() => { const e = window.__sheets; e.run({ cmd: 'freeze', sheet: 0, rows: 1, cols: 1 }) })
  await scroller.evaluate((el) => { el.scrollLeft = -640; el.scrollTop = 200 })
  await frames()
  check('the frozen column stays at the right', /^r\d+c0$/.test(await textAt(20, 60)), await textAt(20, 60))
  check('the frozen row stays, over the columns in view', /^r0c1\d$/.test(await textAt(200, 10)), await textAt(200, 10))
  await page.mouse.click(...at(20, 60))
  check('a click on the frozen column picks its cell', (await focus()).endsWith(',0'), await focus())
  const shown = await textAt(200, 60)
  await page.mouse.click(...at(200, 60))
  const [r, c] = (await focus()).split(',')
  check('and one beside it the cell there', shown === `r${r}c${c}`, `${shown} ${r},${c}`)
  await page.screenshot({ path: join(TMP, `sheets-rtl-${process.env.ENGINE ?? 'chromium'}.png`) })
} finally {
  await done(browser, logs)
}
