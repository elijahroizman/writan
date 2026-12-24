// What people expect of any spreadsheet: pasting with formats, from the keyboard and the menu,
// moving to the edge of the data, whole columns and rows, the selection's sum, hidden sheets and
// fitting a column to its contents.
import { join } from 'node:path'
import { launch, start, check, done, TMP } from './harness.mjs'

const { browser, page, logs } = await launch()
try {
  if (process.env.ENGINE !== 'webkit') await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.getByRole('textbox', { name: 'Cells', exact: true }).waitFor()
  const view = page.locator('.view[data-active="true"]')
  const input = view.locator('.sg-input')
  const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
  const run = (cmd) => page.evaluate((c) => window.__sheets.run({ sheet: window.__sheets.state.sheet, ...c }), cmd)
  const cell = (r, c) => page.evaluate(([r, c]) => JSON.parse(window.__sheets.doc.cell(0, r, c)), [r, c])
  const select = async (a, f = a) => {
    await run({ cmd: 'select', anchor: a, focus: f })
    await input.focus()
  }
  const range = () => page.evaluate(() => { const r = window.__sheets.range; return [r.r0, r.c0, r.r1, r.c1].join() })
  const scrolled = () => view.locator('.sg-scroller').evaluate((el) => [el.scrollLeft, el.scrollTop].join())
  const menu = (name) => page.getByRole('menuitem', { name, exact: false })
  const at = async (r, c) => {
    const box = await view.locator('.sg-scroller').boundingBox()
    const [x, y] = await page.evaluate(([r, c]) => { const g = window.__sheets.geometryOf(window.__sheets.state.sheet); return [g.x(c), g.y(r)] }, [r, c])
    return [box.x + 46 + x + 8, box.y + 22 + y + 8]
  }

  const rows = Array.from({ length: 60 }, (_, i) => `Item ${i + 1}\t${(i + 1) * 1000.5}\t=B${i + 2}*2`)
  await run({ cmd: 'paste', range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: ['Name\tPrice\tDouble', ...rows].join('\n') })
  await run({ cmd: 'format', range: { r0: 1, c0: 1, r1: 60, c1: 2 }, patch: { numberFormat: '#,##0.00', bold: true } })

  // Copy and paste from the keyboard keep the look and the exact value, and repeat over a block.
  await select([1, 1], [1, 2])
  await page.keyboard.press(`${mod}+C`)
  await select([1, 4], [4, 5])
  await page.keyboard.press(`${mod}+V`)
  let e = await cell(4, 5)
  check('a pasted block repeats with its formats and formulas', e.display === '2,001.00' && e.bold && e.input === '=E5*2', JSON.stringify(e))
  await select([1, 7])
  await page.keyboard.press(`${mod}+Shift+V`)
  e = await cell(1, 8)
  check('pasting values leaves the formula behind', e.input === '2001' && !e.bold, `${e.input} ${e.display}`)

  // The same from the menu.
  await page.mouse.click(...(await at(2, 1)), { button: 'right' })
  await menu('Copy').click()
  await page.mouse.click(...(await at(10, 7)), { button: 'right' })
  await page.screenshot({ path: join(TMP, 'sheets-cell-menu.png') })
  await menu('Paste').first().click()
  await page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 10, 7)).display === '2,001.00')
  check('Copy and Paste in the menu work', (await cell(10, 7)).bold)
  await page.mouse.click(...(await at(10, 7)), { button: 'right' })
  await menu('Cut').click()
  await page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 10, 7)).display === '')
  await page.mouse.click(...(await at(11, 8)), { button: 'right' })
  await menu('Paste values').click()
  await page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 11, 8)).input === '2001')
  check('Cut and Paste values in the menu work', !(await cell(11, 8)).bold)

  // The keyboard stays with the cells after a menu, and after a button beside them.
  const size0 = await page.evaluate(() => window.__sheets.geometryOf(0).info.rows)
  await page.mouse.click(...(await at(4, 0)), { button: 'right' })
  await menu('Delete rows').click()
  check('Delete rows in the menu works', (await cell(4, 0)).input === 'Item 5')
  await page.keyboard.press(`${mod}+Z`)
  await page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 4, 0)).input === 'Item 4', null, { timeout: 3000 }).catch(() => {})
  check('and undo works right after it', (await cell(4, 0)).input === 'Item 4', (await cell(4, 0)).input)
  await view.locator('.sg-corner').click({ button: 'right' })
  await menu('Clear').click()
  await page.keyboard.press(`${mod}+Z`)
  await page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 4, 0)).input === 'Item 4', null, { timeout: 3000 }).catch(() => {})
  check('also from the corner’s menu', (await cell(4, 0)).input === 'Item 4', (await cell(4, 0)).input)
  await page.mouse.click(...(await at(4, 0)))
  await view.getByRole('button', { name: 'Row above' }).click()
  await page.keyboard.type('typed')
  await page.keyboard.press('Enter')
  check('typing goes in the row a button just added', (await cell(4, 0)).input === 'typed' && (await page.evaluate(() => window.__sheets.geometryOf(0).info.rows)) === size0 + 1, (await cell(4, 0)).input)
  await page.keyboard.press(`${mod}+Z`)
  await page.keyboard.press(`${mod}+Z`)

  // To the edge of the data.
  await select([1, 1])
  await page.keyboard.press(`${mod}+ArrowDown`)
  check('goes to the last filled cell', (await range()) === '60,1,60,1', await range())
  await page.keyboard.press(`${mod}+Shift+ArrowUp`)
  check('and selects back to the first', (await range()) === '0,1,60,1', await range())
  const stats = view.locator('[data-stats]')
  check('the selection is added up in its own format', (await stats.innerText()).replace(/\s+/g, ' ') === 'Average 30,515.25 Count 61 Sum 1,830,915.00', await stats.innerText())
  await page.screenshot({ path: join(TMP, 'sheets-stats.png') })

  // Whole columns and rows.
  await view.locator('.sg-scroller').evaluate((el) => { el.scrollTop = 0; el.scrollLeft = 0 })
  const size = () => page.evaluate(() => { const i = window.__sheets.geometryOf(0).info; return [i.rows, i.cols].join() })
  const before = await size()
  await view.locator('.sg-colhead').filter({ hasText: /^B$/ }).click()
  check('selecting a column stays where it is', (await scrolled()) === '0,0' && (await view.locator('.formula-address').innerText()) === 'B1', await scrolled())
  await view.getByRole('button', { name: /^Italic/ }).click()
  await view.locator('.sg-rowhead').filter({ hasText: /^3$/ }).click()
  check('and so does selecting a row', (await scrolled()) === '0,0' && (await view.locator('.formula-address').innerText()) === 'A3')
  await view.getByRole('button', { name: /^Italic/ }).click()
  check('formatting them leaves the sheet its size', (await size()) === before, `${before} ${await size()}`)
  await select([90, 1])
  await page.keyboard.type('new')
  await page.keyboard.press('Enter')
  check('a new cell takes its column’s format', (await cell(90, 1)).italic && !(await cell(90, 2)).italic)

  // Double-clicking a column's edge.
  await run({ cmd: 'input', row: 3, col: 0, text: 'A name much too long for its column' })
  const width = () => page.evaluate(() => { const g = window.__sheets.geometryOf(0); return g.x(1) - g.x(0) })
  await view.locator('.sg-scroller').evaluate((el) => { el.scrollTop = 0; el.scrollLeft = 0 })
  await view.locator('.sg-colhead').filter({ hasText: /^A$/ }).locator('.sg-edge').dblclick()
  const fitted = await width()
  check('double-clicking a column’s edge fits it to its contents', fitted > 180 && fitted < 300, String(fitted))
  await run({ cmd: 'undo' })
  check('which one undo takes back', (await width()) === 64, String(await width()))

  // Hidden sheets.
  await view.getByRole('button', { name: 'Add sheet' }).click()
  const names = view.locator('.ed-list .list-item')
  await names.filter({ hasText: 'Sheet1' }).click({ button: 'right' })
  await menu('Hide sheet').click()
  check('hides a sheet and opens another', (await names.allInnerTexts()).join() === 'Sheet2' && (await page.evaluate(() => window.__sheets.state.sheet)) === 1)
  await names.click({ button: 'right' })
  check('the last sheet can’t be hidden', await menu('Hide sheet').isDisabled())
  await page.keyboard.press('Escape')
  await view.getByRole('button', { name: 'Show a hidden sheet' }).click()
  await menu('Show “Sheet1”').click()
  check('shows it again', (await names.allInnerTexts()).join() === 'Sheet1,Sheet2' && (await page.evaluate(() => window.__sheets.state.sheet)) === 0)
} finally { await done(browser, logs) }
