// Sorting and filtering a list from the inspector, the header buttons and the keyboard, with the
// header row frozen, and what the rows a filter hides do to scrolling, moving and deleting.
import { join } from 'node:path'
import { launch, start, check, done, TMP } from './harness.mjs'

const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.getByRole('textbox', { name: 'Cells', exact: true }).waitFor()
  const run = (cmd) => page.evaluate((c) => window.__sheets.run({ sheet: 0, ...c }), cmd)
  const regions = ['North', 'South', 'East', 'West']
  const text = ['Region\tSales\tDay', ...Array.from({ length: 2000 }, (_, i) => `${regions[i % 4]}\t${(i * 37) % 1000}\t${1 + (i % 12)}/5/2026`)].join('\n')
  await run({ cmd: 'paste', range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text })
  await run({ cmd: 'freeze', rows: 1, cols: 0 })
  const view = page.locator('.view[data-active="true"]')
  const inspector = (name) => view.getByRole('button', { name, exact: true })
  const column = (c, n) => page.evaluate(([c, n]) => Array.from({ length: n }, (_, r) => JSON.parse(window.__sheets.doc.cell(0, r, c)).display), [c, n])
  const shown = () => page.evaluate(() => { const g = window.__sheets.geometryOf(0); return g.rowsShown(0, g.info.content[0]).length })
  const select = (r, c) => run({ cmd: 'select', anchor: [r, c], focus: [r, c] })
  const input = view.locator('.sg-input')

  // Sorting from one cell sorts the list around it and keeps its header.
  await select(5, 1)
  await inspector('Sort Z to A').click()
  check('sorts the list by the selected column, under its header', (await column(1, 4)).join() === 'Sales,999,999,998', (await column(1, 4)).join())
  await run({ cmd: 'undo' })
  check('one undo puts every row back', (await column(1, 4)).join() === 'Sales,0,37,74')
  await inspector('Sort by…').click()
  const dialog = page.getByRole('dialog', { name: 'Sort' })
  check('the sort dialog knows the headers', (await dialog.locator('select').first().innerText()).includes('Region') && await dialog.getByRole('checkbox').isChecked())
  await dialog.locator('select').first().selectOption({ label: 'Region' })
  await dialog.getByRole('button', { name: 'Add a column' }).click()
  await dialog.locator('select').nth(2).selectOption({ label: 'Sales' })
  await dialog.locator('select').nth(3).selectOption('desc')
  await page.screenshot({ path: join(TMP, 'sheets-sort.png') })
  await dialog.getByRole('button', { name: 'Sort', exact: true }).click()
  check('sorts by one column and then another', (await column(0, 2))[1] === 'East' && (await column(1, 3)).slice(1).join() === '998,998', (await column(1, 3)).join())
  await run({ cmd: 'undo' })

  // The filter's buttons sit on the frozen header.
  await select(5, 1)
  await inspector('Filter').click()
  const button = (name) => view.locator('.sg-pane.top').getByRole('button', { name })
  check('a button on each header cell', (await view.locator('.sg-pane.top .sg-filter').count()) === 3)
  await button('Filter column A').click()
  const menu = page.getByRole('dialog', { name: 'Filter Region' })
  const values = await menu.locator('.filter-values .check').allInnerTexts()
  check('the menu lists the values in order', values.map((v) => v.trim()).join() === 'Select all,East,North,South,West', values.join())
  await menu.getByRole('checkbox', { name: 'Select all' }).uncheck()
  check('nothing picked can’t be applied', await menu.getByRole('button', { name: 'Apply' }).isDisabled())
  await menu.getByRole('checkbox', { name: 'West' }).check()
  await page.screenshot({ path: join(TMP, 'sheets-filter.png') })
  await menu.getByRole('button', { name: 'Apply' }).click()
  check('shows the rows picked', (await shown()) === 501, String(await shown()))
  await button('Filter column A, filtered').waitFor()

  // The arrow keys and Enter go from one row that shows to the next.
  await select(0, 1)
  await input.focus()
  await page.keyboard.press('ArrowDown')
  await page.keyboard.press('ArrowDown')
  check('the arrow keys skip hidden rows', (await page.evaluate(() => window.__sheets.state.focus.join())) === '8,1')
  await page.keyboard.type('5')
  await page.keyboard.press('Enter')
  check('and so does Enter', (await page.evaluate(() => window.__sheets.state.focus.join())) === '12,1')

  // Alt+Down on a header opens its menu. Then a condition on top of the values.
  await select(0, 1)
  await input.focus()
  await page.keyboard.press('Alt+ArrowDown')
  const sales = page.getByRole('dialog', { name: 'Filter Sales' })
  await sales.locator('select').selectOption('greaterThanOrEqual')
  await sales.getByRole('textbox', { name: 'Value' }).fill('900')
  await page.keyboard.press('Enter')
  await sales.waitFor({ state: 'detached' })
  const both = await shown()
  check('a condition adds to the other column’s filter', both > 20 && both < 80, String(both))
  check('the keys go back to the cells', await input.evaluate((el) => el === document.activeElement))
  await button('Filter column B').click()
  await page.getByRole('dialog', { name: 'Filter Sales' }).getByRole('button', { name: 'Sort smallest to largest' }).click()
  const sorted = await page.evaluate(() => { const e = window.__sheets; const g = e.geometryOf(0); return g.rowsShown(1, 2001).map((r) => Number(JSON.parse(e.doc.cell(0, r, 1)).display)) })
  check('sorting a filtered list sorts the rows that show', sorted.length === both - 1 && sorted.every((n, i) => n >= 900 && (!i || n >= sorted[i - 1])), sorted.slice(0, 5).join())

  // Deleting the rows selected leaves the hidden ones.
  await run({ cmd: 'select', anchor: [1, 0], focus: [2000, 2] })
  await inspector('Delete rows').click()
  await inspector('Show all').click()
  const left = await page.evaluate(() => window.__sheets.geometryOf(0).info.content[0])
  check('deleting filtered rows leaves the hidden ones', left === 2001 - (both - 1), `${left}`)
  await run({ cmd: 'undo' })
  await run({ cmd: 'undo' })

  // A search picks what it finds.
  await button('Filter column A').click()
  await menu.getByRole('button', { name: 'Clear this column’s filter' }).click()
  await button('Filter column A').click()
  await menu.getByRole('textbox', { name: 'Search values' }).fill('th')
  await page.keyboard.press('Enter')
  const found = await page.evaluate(() => { const e = window.__sheets; return [...new Set(e.geometryOf(0).rowsShown(1, 2001).map((r) => JSON.parse(e.doc.cell(0, r, 0)).display))].sort().join() })
  check('searching picks what it finds', found === 'North,South', found)

  // A screen of rows from a list with most of it hidden draws only what shows.
  const heads = await view.locator('.sg-rowhead').count()
  check('only rows that show get a number', heads < 80, String(heads))
  await inspector('Filter').click()
  check('turning the filter off shows every row', (await shown()) === 2001 && (await view.locator('.sg-filter').count()) === 0)
} finally { await done(browser, logs) }
