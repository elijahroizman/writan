// A table's style, bands, end columns, and header and total rows, a style of the workbook's own, and rules that put icons in
// cells, from the inspector and as they're saved. SHOTS=dir saves screenshots.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, check, done, settled, shot, crash, TMP } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ viewport: { width: 1400, height: 1300 } })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  const run = (cmd) => page.evaluate((c) => window.__sheets.run(c), cmd)
  const saved = async () => JSZip.loadAsync(new Uint8Array(await page.evaluate(() => [...window.__sheets.save()])))
  await page.evaluate(() => window.__sheets.loadCommands())
  await run({ cmd: 'paste', sheet: 0, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: 'Who\tAmount\nAda\t2\nBo\t3\nCy\t9' })
  await run({ cmd: 'createTable', sheet: 0, range: { r0: 0, c0: 0, r1: 3, c1: 1 } })

  // The same workbook with a table style of its own.
  const zip = await saved()
  const styles = (await zip.file('xl/styles.xml').async('string')).replace(/<dxfs[^]*?<\/dxfs>|<dxfs[^>]*\/>/, '').replace(/<tableStyles[^]*?(\/>|<\/tableStyles>)/, '')
  const own = '<dxfs count="1"><dxf><font><b/><color rgb="FFFFFFFF"/></font><fill><patternFill patternType="solid"><fgColor rgb="FF7030A0"/><bgColor rgb="FF7030A0"/></patternFill></fill></dxf></dxfs><tableStyles count="1"><tableStyle name="House style" pivot="0" count="1"><tableStyleElement type="headerRow" dxfId="0"/></tableStyle></tableStyles>'
  zip.file('xl/styles.xml', styles.replace('</cellStyles>', `</cellStyles>${own}`))
  mkdirSync(TMP, { recursive: true })
  const path = join(TMP, 'own-table-style.xlsx')
  writeFileSync(path, await zip.generateAsync({ type: 'nodebuffer' }))
  await open(page, path)
  await page.waitForFunction(() => window.__sheets?.cell?.table)

  const view = page.locator('.view[data-active="true"]')
  const table = () => page.evaluate(() => window.__sheets.cell.table)
  const becomes = async (what, ok) => { const now = await settled(table, (t) => !!t && ok(t)); check(what, !!now && ok(now), JSON.stringify(now)) }
  const shows = (r, c) => page.evaluate(([r, c]) => JSON.parse(window.__sheets.doc.cell(0, r, c)).display, [r, c])

  await view.getByRole('button', { name: 'Table style: Medium 2' }).click()
  await view.getByRole('button', { name: 'House style', exact: true }).click()
  await becomes('a style of the workbook’s own can be picked', (t) => t.style === 'House style')
  if (shots) await shot(page, `${shots}/table.png`)
  await view.getByRole('button', { name: 'TableStyleLight9', exact: true }).click()
  await becomes('and one of Excel’s', (t) => t.style === 'TableStyleLight9')
  await view.getByRole('button', { name: 'Table style: Light 9' }).click()
  await view.getByText('Row bands').click()
  await becomes('its bands go', (t) => !t.rowBands)
  await view.getByText('Last column').click()
  await becomes('and its last column stands out', (t) => t.lastColumn)
  await view.getByText('Total row').click()
  await becomes('it gets a total row', (t) => t.total && t.range === 'A1:B5')
  check('which adds up', (await shows(4, 0)) === 'Total' && (await shows(4, 1)) === '14')
  await run({ cmd: 'input', sheet: 0, row: 5, col: 0, text: 'under it' })
  await view.getByText('Total row').click()
  await becomes('and loses it', (t) => !t.total && t.range === 'A1:B4')
  await run({ cmd: 'input', sheet: 0, row: 4, col: 1, text: 'in the way' })
  await view.getByText('Total row').click()
  await view.getByText('The row under the table has to be empty for its totals').waitFor()
  // The table took that in, what was typed, and the total row.
  for (let i = 0; i < 3; i++) await run({ cmd: 'undo' })
  await becomes('undo brings the total back', (t) => t.total)
  const part = await (await saved()).file('xl/tables/table1.xml').async('string')
  check('it’s saved as Excel has it', part.includes('totalsRowCount="1"') && part.includes('totalsRowFunction="sum"') && part.includes('<tableStyleInfo name="TableStyleLight9" showFirstColumn="0" showLastColumn="1" showRowStripes="0" showColumnStripes="0"/>'), part)

  // Icons.
  await run({ cmd: 'select', sheet: 0, anchor: [1, 1], focus: [3, 1] })
  await view.getByRole('button', { name: 'Conditional formatting' }).click()
  await view.getByRole('button', { name: 'Add rule' }).click()
  const form = view.locator('.cf-form')
  await form.locator('select').first().selectOption({ label: 'Icons' })
  await form.locator('select').nth(1).selectOption({ label: '4 arrows' })
  await form.getByLabel('Icon 4 from').fill('5')
  await form.locator('select').nth(4).selectOption({ label: 'Number' })
  await form.getByText('Hide the values').click()
  if (shots) await shot(page, `${shots}/icons.png`)
  await form.getByRole('button', { name: 'Add' }).click()
  const rules = () => page.evaluate(() => window.__sheets.rulesOf(0))
  const [rule] = await settled(rules, (r) => r.length)
  check('a rule puts icons in cells', rule?.editable && rule.icons.set === '4Arrows' && rule.icons.only && rule.icons.from[2].kind === 'num' && rule.icons.from[2].value === '5', JSON.stringify(rule))
  await view.getByRole('button', { name: 'Edit rule' }).click()
  await form.getByText('Reverse the icons').click()
  await form.getByRole('button', { name: 'Save' }).click()
  const [changed] = await settled(rules, (r) => r[0]?.icons.reverse)
  check('and can be changed', changed.icons.reverse && changed.icons.set === '4Arrows', JSON.stringify(changed))
  const sheet = await (await saved()).file('xl/worksheets/sheet1.xml').async('string')
  check('it’s saved as Excel has it too', sheet.includes('<cfRule type="iconSet" priority="1"><iconSet iconSet="4Arrows" showValue="0" reverse="1"><cfvo type="percent" val="0"/><cfvo type="percent" val="25"/><cfvo type="percent" val="50"/><cfvo type="num" val="5"/></iconSet></cfRule>'), sheet.slice(0, 2500))

  await crash(page)
  await page.waitForFunction(() => window.__sheets?.cell)
  await page.evaluate(() => window.__sheets.loadCommands())
  await run({ cmd: 'select', sheet: 0, anchor: [0, 0], focus: [0, 0] })
  await becomes('a crash loses none of it', (t) => t.style === 'TableStyleLight9' && t.total)
  check('nor the icons', (await rules())[0]?.icons.reverse === true)
} finally {
  await done(browser, logs)
}
