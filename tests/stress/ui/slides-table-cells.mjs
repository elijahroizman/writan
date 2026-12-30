// A slide table's cells: selecting them by dragging, merging, splitting, single borders, and deleting what's in them.
// SHOTS=folder saves pictures. node tests/stress/ui/slides-table-cells.mjs   (ENGINE=webkit for WebKit)
import JSZip from 'jszip'
import { check, done, launch, shot, start } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ viewport: { width: 1280, height: 1000 } })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.getByRole('textbox', { name: 'Slide', exact: true }).waitFor()
  await page.waitForFunction(() => window.__slides?.slides?.length === 2)
  const run = (command) => page.evaluate((cmd) => window.__slides.run(cmd), command)
  await run({ cmd: 'setActive', index: 1 })
  await run({ cmd: 'selectFrames', ids: [1, 2, 3] })
  await run({ cmd: 'delete' })
  const id = await run({ cmd: 'insertTable', rows: 3, cols: 3 })
  await run({ cmd: 'setBox', id: Number(id), x: 200, y: 150, w: 750, h: 300, rot: 0 })
  const slide = await page.locator('.view[data-active=true] .sc-slide').boundingBox()
  const px = slide.width / (await page.evaluate(() => window.__slides.width))
  const box = () => page.evaluate(() => window.__slides.elements.at(-1))
  /** The middle of a cell of three by three, on the screen. */
  const cell = async (r, c) => {
    const t = await box()
    return [slide.x + (t.x + (t.width * (c + 0.5)) / 3) * px, slide.y + (t.y + (t.height * (r + 0.5)) / 3) * px]
  }
  const write = async (r, c, text) => {
    await page.mouse.click(...(await cell(r, c)))
    await page.keyboard.type(text)
  }
  await page.mouse.dblclick(...(await cell(0, 0)))
  for (const [r, c, text] of [[0, 0, 'North'], [0, 1, 'South'], [1, 0, 'East'], [1, 1, 'West'], [2, 2, 'End']]) await write(r, c, text)
  const drag = async (from, to) => {
    await page.mouse.move(...(await cell(...from)))
    await page.mouse.down()
    await page.mouse.move(...(await cell(...to)), { steps: 5 })
    await page.waitForTimeout(100)
    await page.mouse.up()
  }
  const button = (name) => page.getByRole('button', { name, exact: true })
  const xml = async () => {
    const zip = await JSZip.loadAsync(await page.evaluate(() => Array.from(window.__slides.save())))
    const slides = await Promise.all(zip.file(/^ppt\/slides\/slide\d+\.xml$/).map((f) => f.async('string')))
    return slides.find((s) => s.includes('<a:tbl'))
  }

  check('one cell can be split and not merged', (await button('Merge cells').isDisabled()) && !(await button('Split cell').isDisabled()))
  await drag([0, 0], [1, 1])
  check('dragging selects whole cells', (await page.locator('.sc-text-sel').count()) === 4)
  if (shots) await shot(page, `${shots}/cells.png`)
  await button('Merge cells').click()
  const saved = await xml()
  check('they become one with all the text', /gridSpan="2"/.test(saved) && /rowSpan="2"/.test(saved) && (await box()).text.startsWith('North\nSouth\nEast\nWest'), (await box()).text)
  check('one cell has no borders inside', await button('Borders between rows').isDisabled())
  const borders = () => page.evaluate(() => JSON.parse(window.__slides.doc.tableCells()).borders)
  await button('Bottom border').click()
  if (shots) await shot(page, `${shots}/merged.png`)
  check('a border goes on its own', (await borders()).bottom.fill.kind === 'none' && (await borders()).top.fill.kind === 'color' && /<a:lnB [^>]*><a:noFill\/>/.test(await xml()), JSON.stringify(await borders()))
  await button('Bottom border').click()
  await page.getByLabel('Border width in points').fill('3')
  await page.keyboard.press('Enter')
  check('and comes back, with another width', (await borders()).bottom.width === 3 && (await borders()).bottom.fill.kind === 'color', JSON.stringify(await borders()))

  await button('Split cell').click()
  await page.getByRole('button', { name: /2 ?(×|x|by) ?2/i }).first().click()
  check('a cell can be split again', !/gridSpan|rowSpan/.test(await xml()), (await xml()).match(/<a:tc[^>]*>/g)?.join(''))
  await drag([0, 0], [1, 1])
  // Their fill and their text, from the controls shapes have.
  const cells = () => page.evaluate(() => ({ ...JSON.parse(window.__slides.doc.tableCells()), text: JSON.parse(window.__slides.doc.selectedText()) }))
  const section = (name) => page.locator('.section').filter({ has: page.locator('.section-title', { hasText: new RegExp(`^${name}$`) }) }).first()
  await section('Cells and borders').locator('.field').filter({ hasText: 'Cell fill' }).locator('select').selectOption({ label: 'Color' })
  await section('Cells and borders').getByRole('button', { name: 'Theme colors' }).first().click()
  await page.getByRole('menuitem', { name: 'Accent 2, 80% lighter' }).click()
  await section('Text').getByRole('button', { name: 'Color', exact: true }).click()
  await section('Text').getByRole('button', { name: 'Theme colors' }).click()
  await page.getByRole('menuitem', { name: 'Accent 6', exact: true }).click()
  // The first row is bold by its style, and the second isn't.
  const mixed = (await cells()).text.bold === null
  await page.keyboard.press('Control+b')
  const one = await cells()
  check('selected cells take a fill, a text color and Ctrl+B', one.fill.hex.endsWith('@accent2+80') && one.text.color.endsWith('@accent6') && mixed && one.text.bold === true, JSON.stringify(one))
  await page.keyboard.press('Control+b')
  check('Ctrl+B takes it off again', (await cells()).text.bold === false)
  if (shots) await page.screenshot({ path: `${shots}/cell-look.png` })
  await drag([2, 2], [2, 2])
  check('and other cells keep theirs', !(await cells()).fill.hex?.includes('accent2') && !(await cells()).text.color.includes('accent6'), JSON.stringify(await cells()))
  await drag([0, 0], [1, 1])
  await page.keyboard.press('Delete')
  const left = await box()
  check('Delete empties the cells and keeps the table', left.table.rows === 3 && left.table.columns === 3 && left.text.replace(/\s/g, '') === 'End', JSON.stringify(left.text))
} finally {
  await done(browser, logs)
}
