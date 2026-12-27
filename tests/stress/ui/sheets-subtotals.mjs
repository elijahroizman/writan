// Subtotals and outlines: the dialog adds a row for each group and one for all, and takes them out again,
// and an outline follows a sheet's own totals.
import { launch, start, check, done } from './harness.mjs'

const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  const text = ['Region\tItem\tSold', 'East\ta\t1', 'East\tb\t2', 'West\ta\t3', 'West\ta\t4', 'West\tb\t5'].join('\n')
  await page.evaluate((text) => {
    const e = window.__sheets
    e.run({ cmd: 'paste', sheet: 0, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text })
    e.run({ cmd: 'select', sheet: 0, anchor: [1, 0], focus: [1, 0] })
  }, text)
  const view = page.locator('.view[data-active="true"]')
  const button = (name) => view.getByRole('button', { name, exact: true })
const frames = () => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
  // What the first and last columns of the list show.
  const cells = (n) => page.evaluate((n) => window.__sheets.copy(0, { r0: 0, c0: 0, r1: n - 1, c1: 2 }).text.trimEnd().split('\n').map((row) => row.split('\t')).map((row) => `${row[0]}:${row[2]}`).join(' '), n)
  const heads = async () => (await view.locator('.sg-rowhead').allTextContents()).slice(0, 4).join(' ')
  const menu = async (item) => {
    await button('Group').click()
    await page.getByRole('menuitem', { name: item, exact: true }).click()
    await frames()
  }
  const dialog = page.getByRole('dialog', { name: 'Subtotals' })
  const open = () => button('Subtotals…').click()

  const before = await cells(9)
  await open()
  check('it finds the list, and picks its last column of numbers', (await dialog.getByRole('heading').innerText()) === 'Subtotals in A1:C6' && (await dialog.getByRole('checkbox', { name: 'Sold' }).isChecked()) && !(await dialog.getByRole('checkbox', { name: 'Item' }).isChecked()))
  await dialog.getByRole('button', { name: 'Add subtotals' }).click()
  await frames()
  const after = await cells(9)
  check('each region gets a total, and there’s one for all', after === 'Region:Sold East:1 East:2 East Total:3 West:3 West:4 West:5 West Total:12 Grand Total:15', after)
  await button('Show 2 levels of rows').click()
  await frames()
  check('the groups fold to the totals', (await heads()) === '1 4 8 9', await heads())
  await menu('Put total rows above')
  check('where totals go can change', await page.evaluate(() => window.__sheets.geometryOf(0).info.summaryAbove === true))
  await menu('Put total rows below')
  await open()
  await dialog.getByRole('button', { name: 'Remove all' }).click()
  await frames()
  check('taking them out leaves the list as it was', (await cells(9)) === before && !(await view.locator('.sg-strip').count()), await cells(9))

  await page.evaluate(() => {
    const e = window.__sheets
    for (const [col, text] of [[0, 'All'], [2, '=SUM(C2:C6)']]) e.run({ cmd: 'input', sheet: 0, row: 6, col, text })
  })
  await menu('Auto outline')
  check('an outline follows the sheet’s own total', (await button('Fold rows 2 to 6').count()) === 1)
  await menu('Clear outline')
  check('and goes again', (await view.locator('.sg-strip').count()) === 0)
  await page.evaluate(() => window.__sheets.run({ cmd: 'select', sheet: 0, anchor: [30, 9], focus: [30, 9] }))
  await open()
  check('it says so where there’s no list', /Select a cell in a list first/.test(await page.getByRole('dialog').innerText()))
} finally {
  await done(browser, logs)
}
