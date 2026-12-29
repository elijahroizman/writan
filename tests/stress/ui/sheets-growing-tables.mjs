// A table takes in what's typed or pasted right under or beside it, and undo takes that back before what was typed.
import { launch, start, check, done, shot, settled } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  const grid = page.getByRole('textbox', { name: 'Cells', exact: true })
  await grid.waitFor()
  const run = (cmd) => page.evaluate((cmd) => window.__sheets.run({ sheet: 0, ...cmd }), cmd)
  const select = (r, c) => run({ cmd: 'select', anchor: [r, c], focus: [r, c] })
  const table = () => page.evaluate(() => JSON.parse(window.__sheets.doc.tables(0))[0].range)
  const shows = (r, c) => page.evaluate(([r, c]) => JSON.parse(window.__sheets.doc.cell(0, r, c)).display, [r, c])
  await run({ cmd: 'paste', range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: 'Item\tPrice\tWith tax\nPen\t2\t\nInk\t4\t' })
  await page.evaluate(() => window.__sheets.loadCommands())
  await run({ cmd: 'createTable', range: { r0: 0, c0: 0, r1: 2, c1: 2 } })
  await run({ cmd: 'format', range: { r0: 1, c0: 1, r1: 2, c1: 2 }, patch: { numberFormat: '0.00' } })

  await select(1, 2)
  await grid.focus()
  await page.keyboard.type('=[@Price]*2')
  await page.keyboard.press('Enter')
  check('a formula typed in an empty column fills it', (await settled(() => shows(2, 2), (v) => v === '8.00')) === '8.00' && (await shows(1, 2)) === '4.00')
  await select(3, 0)
  await page.keyboard.type('Cap')
  await page.keyboard.press('Tab')
  await page.keyboard.type('5')
  await page.keyboard.press('Enter')
  const grown = await settled(table, (r) => r === 'A1:C4')
  check('typing under a table adds a row, with its formula and format', grown === 'A1:C4' && (await shows(3, 1)) === '5.00' && (await shows(3, 2)) === '10.00', `${grown} ${await shows(3, 1)} ${await shows(3, 2)}`)
  if (shots) for (const scheme of ['light', 'dark']) {
    await page.emulateMedia({ colorScheme: scheme })
    await shot(page, `${shots}/grown-${scheme}.png`)
  }
  await page.keyboard.press('ControlOrMeta+z')
  await page.keyboard.press('ControlOrMeta+z')
  const smaller = await settled(table, (r) => r === 'A1:C3')
  check('undo takes the row out of the table and leaves what was typed', smaller === 'A1:C3' && (await shows(3, 0)) === 'Cap' && (await shows(3, 1)) === '', `${smaller} ${await shows(3, 0)} ${await shows(3, 1)}`)
  await page.keyboard.press('ControlOrMeta+z')
  check('and once more takes that too', (await settled(() => shows(3, 0), (v) => v === '')) === '')

  await page.evaluate(() => window.__sheets.paste({ text: 'Cap\t5\nBag\t6', spreadsheet: null }, false, { r0: 3, c0: 0, r1: 3, c1: 0 }))
  check('pasting under it adds every row', (await table()) === 'A1:C5' && (await shows(4, 2)) === '12.00', await table())
  await select(0, 3)
  await page.keyboard.type('Note')
  await page.keyboard.press('Enter')
  check('typing beside it adds a column', (await settled(table, (r) => r === 'A1:D5')) === 'A1:D5')
  const saved = await page.evaluate(async () => {
    const again = await window.__sheets.constructor.open(window.__sheets.doc.save(), 'grown.xlsx')
    const t = JSON.parse(again.doc.tables(0))[0]
    const input = JSON.parse(again.doc.cell(0, 4, 2)).input
    again.dispose()
    return `${t.range} ${input}`
  })
  check('the saved file has the table like that', saved === 'A1:D5 =[@Price]*2', saved)
} finally {
  await done(browser, logs)
}
