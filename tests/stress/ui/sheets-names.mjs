// Names for ranges, for the workbook and for one sheet, a sheet turned right to left, and the lines borders are drawn with,
// from the inspector and as they're saved. SHOTS=dir saves screenshots.
import JSZip from 'jszip'
import { check, crash, done, inspectorTab, launch, settled, shot, start } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ viewport: { width: 1400, height: 1200 } })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  const view = page.locator('.view[data-active="true"]')
  const run = (cmd) => page.evaluate((c) => window.__sheets.run(c), cmd)
  const names = () => page.evaluate(() => window.__sheets.definedNames().map((n) => `${n.name}/${n.sheet ?? ''}/${n.refers}`).join('; '))
  const shows = (r, c) => page.evaluate(([r, c]) => JSON.parse(window.__sheets.doc.cell(0, r, c)).display, [r, c])
  const becomes = async (what, want) => { const now = await settled(names, (n) => n === want); check(what, now === want, now) }
  for (const [row, col, text] of [[0, 0, '2'], [1, 0, '3']]) await run({ cmd: 'input', sheet: 0, row, col, text })
  await run({ cmd: 'select', sheet: 0, anchor: [0, 0], focus: [1, 0] })

  await inspectorTab(page, 'Document')
  await view.getByRole('button', { name: 'Names…' }).click()
  const dialog = page.getByRole('dialog', { name: 'Names' })
  await dialog.getByRole('button', { name: 'Add name' }).click()
  await page.keyboard.type('two words')
  await dialog.getByRole('button', { name: 'Add', exact: true }).click()
  await dialog.getByText('A name starts with a letter').waitFor()
  await dialog.getByLabel('Name', { exact: true }).fill('Sales')
  await page.keyboard.press('Enter')
  await becomes('the selected cells get a name', 'Sales//Sheet1!$A$1:$A$2')
  await dialog.getByRole('button', { name: 'Add name' }).click()
  await page.keyboard.type('Rate_1')
  const fresh = dialog.getByRole('group', { name: 'Rate_1' })
  await fresh.getByLabel('Refers to').fill('=0.5')
  await fresh.locator('select').selectOption({ label: 'Sheet1' })
  await dialog.getByRole('button', { name: 'Add', exact: true }).click()
  await becomes('and one sheet can have its own', 'Rate_1/0/0.5; Sales//Sheet1!$A$1:$A$2')
  if (shots) await shot(page, `${shots}/names.png`, dialog)
  await dialog.getByRole('button', { name: 'Done' }).click()
  await run({ cmd: 'input', sheet: 0, row: 0, col: 1, text: '=SUM(Sales)*Rate_1' })
  check('formulas use them', (await shows(0, 1)) === '2.5', await shows(0, 1))

  await view.getByRole('button', { name: 'Names…' }).click()
  const sales = dialog.getByRole('group', { name: 'Sales' })
  await sales.getByLabel('Name', { exact: true }).fill('Sold')
  await page.keyboard.press('Enter')
  await becomes('one can be called something else', 'Rate_1/0/0.5; Sold//Sheet1!$A$1:$A$2')
  const rate = dialog.getByRole('group', { name: 'Rate_1' })
  await rate.getByLabel('Refers to').fill('SUM(')
  await dialog.getByRole('button', { name: 'Done' }).click()
  check('one that can’t be stays to be put right', (await dialog.getByText('That isn’t a range or a formula').count()) === 1 && (await rate.getByLabel('Refers to').inputValue()) === 'SUM(')
  await rate.getByRole('button', { name: 'Delete name' }).click()
  await becomes('and deleted', 'Sold//Sheet1!$A$1:$A$2')
  await dialog.getByRole('button', { name: 'Done' }).click()
  check('with the formulas that used it', (await shows(0, 1)) === '#NAME?' && (await page.evaluate(() => JSON.parse(window.__sheets.doc.cell(0, 0, 1)).input)) === '=SUM(Sold)*Rate_1')
  await run({ cmd: 'undo' })
  await becomes('undo brings one back', 'Rate_1/0/0.5; Sold//Sheet1!$A$1:$A$2')

  // A sheet that starts at the right.
  await view.getByLabel('Right to left').click()
  await page.waitForFunction(() => window.__sheets.geometryOf(0).info.rtl)
  if (shots) await shot(page, `${shots}/rtl.png`)

  // A border's line.
  await run({ cmd: 'select', sheet: 0, anchor: [3, 1], focus: [3, 1] })
  await inspectorTab(page, 'Edit')
  await view.getByRole('button', { name: 'Borders' }).click()
  await page.getByRole('menuitem', { name: 'Bottom border' }).click()
  await view.locator('select').filter({ has: page.locator('option', { hasText: 'Double' }) }).selectOption('double')
  const line = await settled(() => page.evaluate(() => window.__sheets.cell.borderStyle), (s) => s === 'double')
  check('a border can be a double line', line === 'double', line)
  if (shots) await shot(page, `${shots}/border-line.png`)

  const zip = await JSZip.loadAsync(new Uint8Array(await page.evaluate(() => [...window.__sheets.save()])))
  const part = (name) => zip.file(name).async('string')
  const [book, sheet, styles] = [await part('xl/workbook.xml'), await part('xl/worksheets/sheet1.xml'), await part('xl/styles.xml')]
  check('they’re saved as Excel has them', book.includes('<definedName name="Rate_1" localSheetId="0">0.5</definedName>') && book.includes('<definedName name="Sold">Sheet1!$A$1:$A$2</definedName>') && /<sheetView [^>]*rightToLeft="1"/.test(sheet) && styles.includes('<bottom style="double"/>'), `${book}\n${sheet.slice(0, 600)}`)

  await crash(page)
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  await becomes('a crash loses none of it', 'Rate_1/0/0.5; Sold//Sheet1!$A$1:$A$2')
} finally {
  await done(browser, logs)
}
