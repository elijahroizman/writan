// Find in a spreadsheet: every letter's count and selection, Enter right after typing, replacing one
// and all, changes to the workbook between letters, and closing and opening it again.
import { launch, start, check, done } from './harness.mjs'

const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.getByRole('textbox', { name: 'Cells', exact: true }).waitFor()
  const run = (cmd) => page.evaluate((c) => window.__sheets.run(c), cmd)
  const openFind = (how) =>
    page.evaluate((how) => {
      const ws = window.__workspace
      ws.getEditor(ws.useWorkspace.getState().activeId)[how]()
    }, how)
  const bar = page.locator('.view[data-active="true"] .find-bar')
  const input = bar.getByRole('textbox', { name: 'Find', exact: true })
  const at = () =>
    page.evaluate(() => {
      const { sheet, focus } = window.__sheets.state
      return `${document.querySelector('.find-bar .count')?.textContent} at ${sheet}:${focus}`
    })
  const is = async (name, expected) => {
    const got = await at()
    check(name, got === expected, `${got}, expected ${expected}`)
  }

  // Sheet 1: a date, an amount and names. Sheet 2: more of the same.
  await run({ cmd: 'paste', sheet: 0, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: '2026-01-12\t1212.5\tTotal 12\n2026-02-03\t7\ttotal\n2026-03-12\t0.12\tİ' })
  await run({ cmd: 'format', sheet: 0, range: { r0: 0, c0: 1, r1: 2, c1: 1 }, patch: { numberFormat: '"$"#,##0.00' } })
  await run({ cmd: 'addSheet' })
  await run({ cmd: 'input', sheet: 1, row: 4, col: 2, text: '12 more' })
  await run({ cmd: 'select', sheet: 0, anchor: [9, 9], focus: [9, 9] })
  await openFind('replace')
  await input.waitFor()

  await input.pressSequentially('1')
  await is('one letter finds dates, amounts and text on every sheet', '1 of 6 at 0:0,0')
  await input.pressSequentially('2')
  await is('another narrows it down', '1 of 6 at 0:0,0')
  await input.pressSequentially('1')
  await is('a thousands separator is part of what shows', 'No results at 0:0,0')
  await page.keyboard.press('Backspace')
  await is('deleting it finds them again', '1 of 6 at 0:0,0')
  await page.keyboard.press('Enter')
  await is('Enter goes to the next', '2 of 6 at 0:0,1')
  await page.keyboard.press('Shift+Enter')
  await page.keyboard.press('Shift+Enter')
  await is('Shift+Enter goes back around to the last, on its sheet', '6 of 6 at 1:4,2')

  await input.fill('')
  await page.keyboard.type('$1,2')
  await page.keyboard.press('Enter')
  await is('Enter right after typing uses the whole query', '1 of 1 at 0:0,1')
  await input.fill('TOTAL')
  await is('pasting over it ignores case', '1 of 2 at 0:0,2')
  await input.fill('i')
  await is('a dotted capital I has no plain i', 'No results at 0:0,2')
  await input.fill('i\u0307')
  await is('and is found by its own lowercase', '1 of 1 at 0:2,2')

  // Changes between letters.
  await input.fill('1')
  await run({ cmd: 'input', sheet: 0, row: 5, col: 0, text: '312' })
  await input.pressSequentially('2')
  await is('a cell typed between letters is found', '1 of 7 at 0:0,0')
  await run({ cmd: 'undo' })
  await input.fill('1')
  await run({ cmd: 'input', sheet: 1, row: 4, col: 2, text: '' })
  await input.pressSequentially('2')
  await is('a cell emptied between letters isn’t', '1 of 5 at 0:0,0')
  await run({ cmd: 'undo' })
  await input.pressSequentially(' ')
  await is('and is found again once that’s undone', '1 of 1 at 1:4,2')

  // Closed, it keeps the query but not the matches.
  await input.fill('12')
  await page.keyboard.press('Enter')
  await page.keyboard.press('Escape')
  await bar.waitFor({ state: 'detached' })
  const left = await run({ cmd: 'replaceAll', text: 'x' })
  check('closing Find lets its matches go', left === 0, `${left} replaced`)
  await run({ cmd: 'input', sheet: 0, row: 5, col: 0, text: '312' })
  await run({ cmd: 'select', sheet: 0, anchor: [9, 9], focus: [9, 9] })
  await openFind('replace')
  await input.waitFor()
  await is('opened again, it counts what’s there now and stays where you are', '2 of 7 at 0:9,9')
  check('with the same query', (await input.inputValue()) === '12')
  await page.keyboard.press('Enter')
  await is('and Enter goes on to the next', '3 of 7 at 0:0,2')
  await run({ cmd: 'input', sheet: 0, row: 5, col: 0, text: '' })
  await input.fill('')
  check('clearing the box lets them go too', (await run({ cmd: 'replaceAll', text: 'x' })) === 0)

  const by = bar.getByRole('textbox', { name: 'Replace with', exact: true })
  await input.fill('12')
  await page.keyboard.press('Enter')
  await page.keyboard.press('Enter')
  await by.fill('99')
  await by.press('Enter')
  await is('replacing one goes on to the next', '3 of 5 at 0:2,0')
  const text = (sheet, row, col) => page.evaluate(([s, r, c]) => JSON.parse(window.__sheets.doc.cell(s, r, c)).display, [sheet, row, col])
  check('it replaced the third', (await text(0, 0, 2)) === 'Total 99', await text(0, 0, 2))
  await bar.getByRole('button', { name: 'All', exact: true }).click()
  check('Replace all reaches the other sheet', (await text(1, 4, 2)) === '99 more', await text(1, 4, 2))
  await input.fill('99')
  await is('and Find shows them', '1 of 6 at 0:0,0')

  // What's still being typed in a cell goes in before Find looks, when it opens as when a letter's typed.
  const typeInCell = async (row, value) => {
    await run({ cmd: 'select', sheet: 0, anchor: [row, 0], focus: [row, 0] })
    await page.locator('.view[data-active="true"] .sg-input').focus()
    await page.keyboard.type(value)
  }
  const reopenOver = async (row, value) => {
    await page.keyboard.press('Escape')
    await bar.waitFor({ state: 'detached' })
    await typeInCell(row, value)
    check(`${value} isn’t in the sheet yet`, (await text(0, row, 0)) === '')
    await openFind('find')
    await input.waitFor()
  }
  await run({ cmd: 'input', sheet: 0, row: 6, col: 0, text: 'cat' })
  await input.fill('cat')
  await is('one cell to start with', '1 of 1 at 0:6,0')
  await reopenOver(7, 'catDraft')
  await is('opening Find again counts the cell being typed in', '1 of 2 at 0:7,0')
  check('which is in the sheet', (await text(0, 7, 0)) === 'catDraft', await text(0, 7, 0))
  const typing = () => input.evaluate((el) => el === document.activeElement)
  check('and the Find box has the keyboard', await typing())
  await page.keyboard.press('Shift+Enter')
  await is('and goes to it', '2 of 2 at 0:7,0')

  const rule = { kind: 'textLength', operator: 'lessThan', value1: '5', value2: '', allowBlank: true, dropdown: true, promptTitle: '', prompt: '', showError: true, errorStyle: 'stop', errorTitle: '', error: '' }
  await page.evaluate(() => window.__sheets.loadCommands())
  await run({ cmd: 'setValidation', sheet: 0, range: { r0: 8, c0: 0, r1: 8, c1: 0 }, rule })
  await typeInCell(8, 'catRefused')
  await input.click()
  await page.keyboard.press('End')
  await page.keyboard.press('Backspace')
  await is('typing in Find drops a value the cell refuses', '1 of 2 at 0:6,0')
  check('and keeps the keyboard', await typing())
  check('leaving the cell empty', (await text(0, 8, 0)) === '')
  await reopenOver(8, 'catRefused')
  await is('and so does opening it', '1 of 2 at 0:8,0')
  check('leaving it empty too', (await text(0, 8, 0)) === '')
} finally { await done(browser, logs) }
