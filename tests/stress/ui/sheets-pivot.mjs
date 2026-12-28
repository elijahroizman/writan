// PivotTables: making one from a list, filling it in from the panel, by menus and by dragging, what
// the buttons and cells on the sheet do, and that it's all there after saving and opening again.
import { launch, start, open, check, done, settled } from './harness.mjs'

const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  const regions = ['North', 'South', 'East']
  const items = ['Pens', 'Ink']
  const list = ['Region\tItem\tDay\tSales', ...Array.from({ length: 60 }, (_, i) => `${regions[i % 3]}\t${items[i % 2]}\t${1 + (i % 12)}/5/${2025 + (i % 2)}\t${i + 1}`)].join('\n')
  const run = (cmd) => page.evaluate((c) => window.__sheets.run(c), cmd)
  await run({ cmd: 'paste', sheet: 0, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: list })
  await run({ cmd: 'select', sheet: 0, anchor: [4, 1], focus: [4, 1] })
  const view = page.locator('.view[data-active="true"]')
  const dialog = page.getByRole('dialog')
  const press = (name) => view.getByRole('button', { name, exact: true }).click()
  const pick = (name) => page.getByRole('menuitem', { name, exact: true }).click()
  const select = (row, col, to = [row, col]) => page.evaluate(([row, col, to]) => window.__sheets.run({ cmd: 'select', sheet: window.__sheets.state.sheet, anchor: [row, col], focus: to }), [row, col, to])
  const toPivot = () => page.evaluate(() => { const e = window.__sheets; const s = e.sheets.findIndex((_, i) => e.doc.pivotIn(i, 0, 0, 99, 99) > 0); e.run({ cmd: 'select', sheet: s, anchor: [4, 0], focus: [4, 0] }) })
  /** What the sheet on show has, a row at a time. */
  const shown = () => page.evaluate(() => { const e = window.__sheets; return e.copy(e.state.sheet, { r0: 0, c0: 0, r1: 39, c1: 7 }).text.split('\n').map((r) => r.replace(/\t+$/, '').replaceAll('\t', '|')).filter(Boolean) })
  const becomes = async (what, ok) => { const now = await settled(shown, ok); check(what, ok(now), now.slice(0, 12).join(' / ')) }

  await press('Make PivotTable…')
  check('it finds the list the cell is in', (await dialog.getByRole('textbox', { name: 'Data' }).inputValue()) === 'Sheet1!A1:D61')
  await dialog.getByRole('button', { name: 'Make', exact: true }).click()
  await view.locator('.pivot-field').first().waitFor()
  await view.getByRole('checkbox', { name: 'Region' }).check()
  await view.getByRole('checkbox', { name: 'Sales' }).check()
  await becomes('ticked fields go in the rows and the values', (s) => s.join() === 'Row Labels|Sum of Sales,East|630,North|590,South|610,Grand Total|1830')
  await press('Where Item goes')
  await pick('Add to columns')
  await becomes('a menu puts one in the columns', (s) => s[1] === 'Row Labels|Ink|Pens|Grand Total' && s.at(-1) === 'Grand Total|930|900|1830')

  // From the columns to the front of the rows.
  const area = view.locator('.pivot-area')
  const box = async (name) => await area.getByRole('button', { name, exact: true }).boundingBox()
  const [from, to] = [await box('Item'), await box('Region')]
  await page.mouse.move(from.x + 40, from.y + from.height / 2)
  await page.mouse.down()
  await page.mouse.move(to.x + 40, to.y + 3, { steps: 6 })
  await page.mouse.up()
  await becomes('dragging moves a field', (s) => s.slice(0, 6).join() === 'Row Labels|Sum of Sales,Ink|930,East|330,North|310,South|290,Pens|900')

  // On the sheet: a button folds an item, a double-click on a value lists what's in it.
  await view.getByRole('button', { name: 'Collapse' }).first().click()
  await becomes('a button on the sheet folds an item', (s) => s.slice(1, 4).join() === 'Ink|930,Pens|900,East|300')
  await page.getByRole('textbox', { name: 'Cells', exact: true }).press('Control+z')
  await becomes('undo opens it again', (s) => s[2] === 'East|330')
  const doubleClick = async (row, col) => {
    const at = await page.evaluate(([row, col]) => { const g = window.__sheets.geometryOf(window.__sheets.state.sheet); return [(g.x(col) + g.x(col + 1)) / 2, (g.y(row) + g.y(row + 1)) / 2] }, [row, col])
    const sheet = await view.locator('.sg-colhead').first().boundingBox()
    await page.mouse.dblclick(sheet.x + at[0], sheet.y + sheet.height + at[1])
  }
  await doubleClick(4, 1)
  await becomes('a double-click on a value lists its rows on a new sheet', (s) => s[0] === 'Region|Item|Day|Sales' && s.length === 11 && s.slice(1).every((r) => r.startsWith('East|Ink|')))
  await run({ cmd: 'undo' })
  await page.waitForFunction(() => window.__sheets.sheets.length === 2)
  await toPivot()

  // Typing over a label renames it. Over a value it says why it can't.
  const cells = view.locator('.sg-input')
  await cells.focus()
  await page.keyboard.type('Eastern')
  await page.keyboard.press('Enter')
  await becomes('typing over a label renames the item everywhere', (s) => s.filter((r) => r.startsWith('Eastern|')).length === 2)
  await select(4, 1)
  await cells.focus()
  await page.keyboard.type('5')
  await page.keyboard.press('Enter')
  const alert = page.getByRole('dialog', { name: 'Can’t change this cell' })
  check('a value can’t be typed over', /part of a PivotTable/.test(await alert.innerText()))
  await alert.getByRole('button', { name: 'OK', exact: true }).click()

  // The filter button: only some items, then the largest.
  await view.getByRole('button', { name: /^Sort and filter PivotTable1/ }).first().click()
  const menu = page.getByRole('dialog', { name: /^Filter / })
  await menu.locator('select').first().selectOption({ label: 'Region' })
  await menu.getByRole('checkbox', { name: 'North' }).uncheck()
  await menu.getByRole('button', { name: 'Apply' }).click()
  await becomes('the button’s menu leaves items out', (s) => !s.some((r) => r.startsWith('North')) && s.at(-1) === 'Grand Total|1240')
  // Sorting by the values, from one of them.
  await select(4, 1)
  await press('Sort Z to A')
  await becomes('the sort buttons sort the items by the selected value', (s) => s.slice(1, 4).join() === 'Ink|620,Eastern|330,South|290')

  // A value's settings, from the cell's menu.
  await doubleClick(4, 0)
  const right = async (row, col) => {
    const at = await page.evaluate(([row, col]) => { const g = window.__sheets.geometryOf(window.__sheets.state.sheet); return [(g.x(col) + g.x(col + 1)) / 2, (g.y(row) + g.y(row + 1)) / 2] }, [row, col])
    const sheet = await view.locator('.sg-colhead').first().boundingBox()
    await page.mouse.click(sheet.x + at[0], sheet.y + sheet.height + at[1], { button: 'right' })
  }
  await page.keyboard.press('Escape')
  await right(4, 1)
  await pick('Value settings…')
  await dialog.getByRole('combobox', { name: 'Show' }).selectOption('percentOfTotal')
  await dialog.getByRole('button', { name: 'Done' }).click()
  await becomes('values show as a share of the total', (s) => s.at(-1) === 'Grand Total|100.00%')

  // Dates by year and month.
  await press('Where Day goes')
  await pick('Add to columns')
  await area.getByRole('button', { name: 'Day', exact: true }).click()
  await pick('Group…')
  await dialog.getByRole('checkbox', { name: 'Months' }).uncheck()
  await dialog.getByRole('button', { name: 'Group', exact: true }).click()
  await becomes('dates go in groups', (s) => s.some((r) => /^Row Labels\|2025\|2026\|Grand Total$/.test(r)))

  // Another style, and it's all there after saving.
  await view.getByRole('button', { name: /^PivotTable style/ }).click()
  await view.getByRole('button', { name: 'PivotStyleDark3', exact: true }).click()
  const before = await shown()
  const state = () => page.evaluate(() => { const e = window.__sheets; const s = e.sheets.findIndex((_, i) => e.doc.pivotIn(i, 0, 0, 99, 99) > 0); const v = e.pivotNamed(s, 'PivotTable1'); return JSON.stringify([v?.rows, v?.columns, v?.values, v?.options, v?.fields.map((f) => [f.name, f.sort, f.filtered, f.groups])]) })
  const was = await state()
  await page.evaluate(() => { const b = window.__sheets.doc.save(); window.__fake.files.set('/tmp/pivot.xlsx', b) })
  await open(page, '/tmp/pivot.xlsx')
  await page.waitForFunction(() => window.__sheets?.sheets.length === 2 && window.__workspace.useWorkspace.getState().tabs.length === 2)
  await page.evaluate(() => window.__sheets.loadCommands())
  check('it’s the same after saving and opening', (await state()) === was && (await shown()).join() === before.join(), await state())
  check('opening it changes nothing', !(await page.evaluate(() => window.__sheets.state.dirty)))

  // New data comes in with a refresh.
  const source = await page.evaluate(() => { const e = window.__sheets; return e.sheets.findIndex((s) => s.name === 'Sheet1') })
  await run({ cmd: 'input', sheet: source, row: 2, col: 3, text: '100000' })
  await toPivot()
  await press('Refresh')
  await becomes('refreshing brings in what changed', (s) => s.some((r) => /^South\|0.00%\|9\d/.test(r)))
  await press('Delete')
  await becomes('deleting it empties its cells', (s) => s.length === 0)
  await run({ cmd: 'undo' })
  await becomes('undo brings it back', (s) => s.some((r) => /^South\|0.00%\|9\d/.test(r)))
} finally {
  await done(browser, logs)
}
