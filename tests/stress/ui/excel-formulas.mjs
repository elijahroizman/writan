// A count to the bottom of another sheet survives inserting and deleting rows there, and ROUND
// gives Excel's cent on a half that binary holds a hair under. Run against a VITE_TEST_HOOKS build.
import { launch, start, check, done } from './harness.mjs'

const { browser, page, logs } = await launch({ tauri: false })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.getByRole('textbox', { name: 'Cells', exact: true }).waitFor()
  const run = (command) => page.evaluate((cmd) => window.__sheets.run(cmd), command)
  const input = (sheet, row, col, text) => run({ cmd: 'input', sheet, row, col, text })
  const cell = (sheet, row, col) => page.evaluate(([s, r, c]) => JSON.parse(window.__sheets.doc.cell(s, r, c)), [sheet, row, col])

  await run({ cmd: 'addSheet' })
  await run({ cmd: 'renameSheet', sheet: 0, name: 'Summary' })
  await run({ cmd: 'renameSheet', sheet: 1, name: 'Transactions' })
  for (let r = 1; r <= 25; r++) await input(1, r, 0, `T${r}`)
  await input(0, 9, 1, '=COUNTA(Transactions!A2:A1048576)')
  check('the count starts right', (await cell(0, 9, 1)).display === '25', (await cell(0, 9, 1)).display)
  await run({ cmd: 'shiftRows', sheet: 1, at: 5, n: 1 })
  const inserted = await cell(0, 9, 1)
  check('inserting a row keeps the range on the last row', inserted.input === '=COUNTA(Transactions!A2:A1048576)', inserted.input)
  check('and the count', inserted.display === '25', inserted.display)
  await run({ cmd: 'shiftRows', sheet: 1, at: 5, n: -1 })
  check('deleting the row keeps every row counted', (await cell(0, 9, 1)).display === '25', JSON.stringify(await cell(0, 9, 1)))
  await run({ cmd: 'shiftRows', sheet: 1, at: 5, n: 1 })
  check('inserting again reaches the last row again', (await cell(0, 9, 1)).input === '=COUNTA(Transactions!A2:A1048576)', (await cell(0, 9, 1)).input)

  await input(0, 0, 0, '87910.15')
  await input(0, 0, 1, '1.52')
  await input(0, 1, 0, '=ROUND(A1/B1,2)')
  check('ROUND gives Excel\'s cent', (await cell(0, 1, 0)).display === '57835.63', (await cell(0, 1, 0)).display)
  await input(0, 2, 0, '=MROUND(0.15,0.1)')
  check('MROUND rounds a half up', (await cell(0, 2, 0)).display === '0.2', (await cell(0, 2, 0)).display)
} finally { await done(browser, logs) }
