// Merging and splitting cells, columns' widths and the header row in a Word table, by the mouse and the inspector, with
// changes tracked, in the saved file and once it's opened again. SHOTS=dir saves screenshots.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { BASE, TMP, check as report, done, launch, open } from './harness.mjs'

const check = (name, ok, detail) => report(name, ok, ok ? '' : detail)
const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ timezoneId: 'America/New_York', locale: 'en-US' })
const run = (cmd) => page.evaluate((c) => window.__docxEditor.run(c), cmd)
const shot = (name) => shots && page.screenshot({ path: join(shots, `${name}.png`) })
const section = page.locator('section.section:visible', { has: page.locator('.section-title', { hasText: /^Table( options)?$/ }) })
const button = (name) => section.getByRole('button', { name, exact: true })
const saved = async () =>
  Buffer.from(
    await page.evaluate(async () => {
      const s = window.__workspace.useWorkspace.getState()
      return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
    }),
  )
const xml = async () => (await JSZip.loadAsync(await saved())).file('word/document.xml').async('string')
const grid = async () => [...(await xml()).matchAll(/<w:gridCol w:w="(\d+)"/g)].map((m) => Number(m[1]))
const word = (text) => page.locator('.docx-page-content:visible span', { hasText: new RegExp(`^${text}$`) }).first()
const middle = async (text) => {
  const b = await word(text).boundingBox()
  return [b.x + b.width / 2, b.y + b.height / 2]
}
const drag = async (from, to, during) => {
  await page.mouse.move(...from)
  await page.mouse.down()
  await page.mouse.move((from[0] + to[0]) / 2, (from[1] + to[1]) / 2, { steps: 3 })
  await page.mouse.move(...to, { steps: 3 })
  await page.waitForTimeout(60)
  await during?.()
  await page.mouse.up()
}
const widths = () => page.evaluate(() => JSON.parse(window.__docxEditor.doc.tableColumns(Uint32Array.from(JSON.parse(window.__docxEditor.doc.selection()).focus[0]))))
/** Waits for the table's columns to have other widths, and says which. */
const wider = async (was) => {
  await page.waitForFunction((was) => window.__docxEditor.doc.tableColumns(Uint32Array.from(JSON.parse(window.__docxEditor.doc.selection()).focus[0])) !== was, JSON.stringify(was))
  return widths()
}
/** Where the line after a column is, at a word's height, and how many screen pixels a page's pixel is. */
const line = async (text, nth) => {
  const [x, y] = await middle(text)
  return page.evaluate(
    ([x, y, nth]) => {
      const e = window.__docxEditor
      const at = e.pagePoint(x, y)
      const zoom = document.querySelector('.docx-page').getBoundingClientRect().width / e.sizes[0][0]
      for (let px = 0; px < e.sizes[0][0]; px++) {
        const hit = e.doc.tableEdgeAt(at.page, px, at.y, 1)
        if (hit && JSON.parse(hit).edge === nth) return [e.toClient(at.page, JSON.parse(hit).x, at.y).x, y, zoom]
      }
    },
    [x, y, nth],
  )
}
const marks = () => section.page().locator('.revision-list li').allInnerTexts()

try {
  await page.goto(BASE)
  await page.waitForSelector('.home', { timeout: 30000 })
  await page.getByRole('button', { name: 'New document', exact: true }).first().click()
  await page.waitForFunction(() => window.__docxEditor?.sizes.length)
  await page.locator('.docx-page').first().click({ position: { x: 300, y: 200 } })
  await run({ cmd: 'insertTable', rows: 4, cols: 3 })
  for (const [i, t] of ['Dish', 'Size', 'Price', 'Soup', 'Large', '12.50', 'Noodles', 'Small', '9.00', 'Tea', 'Pot', '3.00'].entries()) {
    if (i) await page.keyboard.press('Tab')
    await page.keyboard.type(t)
  }

  // Merged by dragging over the cells.
  check('one cell can’t be merged', await button('Merge cells').isDisabled())
  await drag(await middle('Soup'), await middle('Small'))
  check('dragging over cells selects them whole', (await page.locator('.wp-sel').count()) === 4, await page.locator('.wp-sel').count())
  await shot('cells-selected')
  await button('Merge cells').click()
  await page.waitForFunction(() => window.__docxEditor.state.table?.cells === false)
  let doc = await xml()
  check('the merged cell is over both rows and columns', /<w:gridSpan w:val="2"\/><w:vMerge w:val="restart"\/>.*?Soup.*?Large.*?Noodles.*?Small.*?<w:gridSpan w:val="2"\/><w:vMerge\/>/s.test(doc), doc)
  await shot('cells-merged')
  await button('Split cell').click()
  await section.getByRole('button', { name: '2 by 2' }).click()
  await page.waitForFunction(() => window.__docxEditor.state.table?.columns === 3)
  doc = await xml()
  check('and splits along the lines that were there', !doc.includes('vMerge') && !doc.includes('gridSpan'), doc)
  await page.keyboard.press('ControlOrMeta+z')
  await page.keyboard.press('ControlOrMeta+z')
  check('undo takes both back', JSON.stringify((await xml()).match(/<w:t>[^<]*/g)?.length) === '12')

  // Widths, by the line between two columns and by the inspector.
  const before = await grid()
  const [x, y, zoom] = await line('Dish', 1)
  await page.mouse.move(x, y)
  await page.waitForTimeout(60)
  check('the pointer says a line can be dragged', (await page.locator('.over-edge').count()) === 1)
  await drag([x, y], [x + 60 * zoom, y], async () => {
    check('a line shows where it goes', await page.locator('.wp-table-edge').isVisible())
    await shot('edge-dragged')
  })
  const after = await wider(before)
  check('dragging it gives one column what the other loses', Math.abs(after[0] - before[0] - 900) < 30 && Math.abs(before[1] - after[1] - 900) < 30 && after[2] === before[2], [before, after])
  await word('Price').click()
  await section.getByRole('textbox', { name: 'Column width in inches' }).fill('1')
  await page.keyboard.press('Enter')
  await page.waitForFunction(() => window.__docxEditor.state.table?.columnWidth === 1440)
  check('a width can be typed', (await grid())[2] === 1440, await grid())
  const last = await line('Dish', 1)
  let now = await widths()
  await page.mouse.dblclick(last[0], last[1])
  now = await wider(now)
  check('a double click fits a column to its text', now[0] < 1400, now)
  await word('Dish').click()
  await button('Make columns the same width').click()
  now = await wider(now)
  check('columns can be made alike', new Set(now).size === 1, now)
  await button('Fit table to the page').click()
  now = await wider(now)
  check('and the table as wide as the text', Math.abs(now.reduce((a, b) => a + b) - 9360) < 5, now)
  await section.getByLabel('Repeat header row on each page').check()
  await page.waitForFunction(() => window.__docxEditor.state.table?.headerRows)
  check('the header row repeats', (await xml()).includes('<w:tblHeader/>'))

  // Tracked, saved, opened again, and settled one by one.
  await page.evaluate(() => window.__docxEditor.setTracking(true, 'Ada'))
  await drag(await middle('Tea'), await middle('Pot'))
  await button('Merge cells').click()
  await page.waitForFunction(() => window.__docxEditor.revisions().length === 1)
  await word('Price').click()
  await button('Insert column right').click()
  await word('Price').click()
  await button('Delete column').click()
  await page.waitForFunction(() => window.__docxEditor.revisions().length === 3)
  await shot('cells-tracked')
  check('each change is one in the list', (await marks()).length === 3, await marks())
  const path = join(TMP, 'table-cells.docx')
  writeFileSync(path, await saved())
  if (shots) writeFileSync(join(shots, 'table-cells.docx'), await saved())
  await page.evaluate(() => void (window.__before = window.__docxEditor))
  await open(page, [path])
  await page.waitForFunction(() => window.__docxEditor && window.__docxEditor !== window.__before && window.__docxEditor.state.page.total)
  await page.locator('.docx-page:visible').first().waitFor()
  const kinds = () => page.evaluate(() => window.__docxEditor.revisions().map((r) => `${r.kind} ${r.text}`).sort().join())
  check('and still is once it’s opened again', (await kinds()) === 'cells Merged,column Deleted,column Inserted', await kinds())
  await page.evaluate(() => window.__docxEditor.resolveRevisions(false))
  doc = await xml()
  check('rejected, the table is as it was', (await grid()).length === 3 && doc.match(/<w:tc>/g).length === 12 && !/cellIns|cellDel|cellMerge|tcPrChange|w:ins /.test(doc), doc)
  await page.keyboard.press('ControlOrMeta+z')
  await page.evaluate(() => window.__docxEditor.resolveRevisions(true))
  doc = await xml()
  check('accepted, it’s as it was made', (await grid()).length === 3 && doc.match(/<w:tc>/g).length === 11 && !/cellIns|cellDel|cellMerge|tcPrChange|w:ins /.test(doc) && !doc.includes('12.50'), doc)
} finally {
  await done(browser, logs)
}
