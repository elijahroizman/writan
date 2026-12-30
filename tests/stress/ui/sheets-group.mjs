// Grouping rows and columns: the strip beside the headings folds and opens them, and stays with its rows
// as the sheet scrolls.
import { launch, start, check, done } from './harness.mjs'

const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  await page.evaluate(() => {
    const e = window.__sheets
    e.run({ cmd: 'paste', sheet: 0, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: Array.from({ length: 80 }, (_, r) => Array.from({ length: 8 }, (_, c) => `r${r}c${c}`).join('\t')).join('\n') })
  })
  const view = page.locator('.view[data-active="true"]')
  const row = (n) => view.locator('.sg-rowhead', { hasText: new RegExp(`^${n}$`) })
  const button = (name) => view.getByRole('button', { name, exact: true })
  const heads = async () => (await view.locator('.sg-rowhead').allTextContents()).slice(0, 6).join(' ')
  const pick = (r0, r1) => page.evaluate(([r0, r1]) => window.__sheets.run({ cmd: 'select', sheet: 0, anchor: [r0, 0], focus: [r1, 0] }), [r0, r1])
  const group = async (item) => {
    await button('Group').click()
    await page.getByRole('menuitem', { name: item, exact: true }).click()
  }

  check('a sheet with no groups has no strip', (await view.locator('.sg-strip').count()) === 0)
  await pick(1, 7)
  await button('Rows and columns').click()
  await group('Group rows 2 to 8')
  await button('Fold rows 2 to 8').waitFor()
  await pick(2, 3)
  await group('Group rows 3 to 4')
  // Each button is beside the row under its group.
  const beside = async (name, n) => {
    const [a, b] = [await button(name).boundingBox(), await row(n).boundingBox()]
    return Math.abs(a.y + a.height / 2 - (b.y + b.height / 2))
  }
  check('each group’s button is beside the row after it', (await beside('Fold rows 2 to 8', 9)) < 2 && (await beside('Fold rows 3 to 4', 5)) < 2)
  await button('Fold rows 3 to 4').click()
  check('it folds the group', (await heads()) === '1 2 5 6 7 8', await heads())
  await button('Fold rows 2 to 8').click()
  check('and the one around it', (await heads()) === '1 9 10 11 12 13', await heads())
  await button('Open rows 2 to 8').click()
  check('the inner one is still folded when that opens', (await heads()) === '1 2 5 6 7 8', await heads())
  await button('Show 3 levels of rows').click()
  check('the level buttons open and fold them all', (await heads()) === '1 2 3 4 5 6', await heads())
  await button('Show 1 level of rows').click()
  check('from the outermost', (await heads()) === '1 9 10 11 12 13', await heads())
  await button('Show 3 levels of rows').click()

  await view.locator('.sg-scroller').evaluate((el) => (el.scrollTop = 60))
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
  check('the strip scrolls with the rows', (await beside('Fold rows 2 to 8', 9)) < 2, String(await beside('Fold rows 2 to 8', 9)))

  await view.locator('.sg-colhead', { hasText: /^B$/ }).click()
  await view.locator('.sg-colhead', { hasText: /^C$/ }).click({ modifiers: ['Shift'] })
  await view.locator('.sg-colhead', { hasText: /^C$/ }).click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Group columns B to C', exact: true }).click()
  await button('Fold columns B to C').click()
  check('columns fold too', (await view.locator('.sg-colhead').allTextContents()).slice(0, 3).join('') === 'ADE')
  await button('Open columns B to C').click()

  const outline = async (item) => {
    await button('Group').click()
    await page.getByRole('menuitem', { name: item, exact: true }).click()
  }
  const above = () => page.evaluate(() => !!window.__sheets.geometryOf(0).info.summaryAbove)
  await outline('Put total rows above')
  check('where totals go can change', await above())
  await outline('Put total rows below')
  await outline('Clear outline')
  check('clearing the outline takes every group away', (await view.locator('.sg-strip').count()) === 0 && !(await above()))
  await page.evaluate(() => window.__sheets.run({ cmd: 'undo' }))

  await pick(1, 7)
  await group('Ungroup rows 2 to 8')
  await group('Ungroup rows 2 to 8')
  check('ungrouping takes the strip away', (await view.getByRole('button', { name: /rows 2 to 8/ }).count()) === 0)
} finally {
  await done(browser, logs)
}
