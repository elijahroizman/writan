// How a cell looks, from the inspector and from what's saved: typed number formats and the workbook's own, colors of the
// theme, gradient and pattern fills, diagonal borders and shrunk text. SHOTS=dir saves screenshots.
import JSZip from 'jszip'
import { launch, start, check, done, settled, shot, crash } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  const view = page.locator('.view[data-active="true"]')
  const block = (title) => view.locator('.section', { has: page.getByText(title, { exact: true }) }).first()
  const run = (cmd) => page.evaluate((c) => window.__sheets.run(c), cmd)
  const select = (r, c) => run({ cmd: 'select', sheet: 0, anchor: [r, c], focus: [r, c] })
  const cell = () => page.evaluate(() => window.__sheets.cell)
  const becomes = async (what, ok) => { const now = await settled(cell, ok); check(what, ok(now), JSON.stringify(now).slice(0, 700)) }
  const styles = async () => (await JSZip.loadAsync(new Uint8Array(await page.evaluate(() => [...window.__sheets.save()])))).file('xl/styles.xml').async('string')
  const saved = async (what, ...parts) => { const xml = await styles(); check(what, parts.every((p) => xml.includes(p)), xml.slice(0, 2500)) }

  // Number formats.
  await run({ cmd: 'input', sheet: 0, row: 0, col: 0, text: '1234.5' })
  await select(0, 0)
  const formats = view.locator('select').filter({ has: page.locator('option', { hasText: 'Custom…' }) })
  const type = async (code) => {
    await formats.selectOption({ label: 'Custom…' })
    await view.getByLabel('Number format').fill(code)
    await view.getByLabel('Number format').press('Enter')
  }
  await type('#,##0.0 kg')
  await becomes('a typed format shows in the cell, with its words in quotes', (c) => c.display === '1,234.5 kg' && c.numberFormat === '#,##0.0 "kg"')
  await type('0.0 "kg')
  await page.getByText('A quotation mark has no other to close it.').waitFor()
  await page.getByRole('button', { name: 'OK', exact: true }).click()
  check('one Excel couldn’t read goes no further', (await cell()).numberFormat === '#,##0.0 "kg"')
  await view.getByLabel('Number format').press('Escape')
  await run({ cmd: 'input', sheet: 0, row: 1, col: 0, text: '2' })
  await select(1, 0)
  await formats.selectOption('#,##0.0 "kg"')
  await becomes('another cell can take a format the workbook has', (c) => c.display === '2.0 kg')

  // The theme's colors.
  const theme = async (within, name) => {
    await within.getByLabel('Theme colors').last().click()
    await page.getByRole('menuitem', { name, exact: true }).click()
  }
  await block('Cells').getByRole('button', { name: 'Color', exact: true }).click()
  await theme(block('Cells').getByRole('group', { name: 'Text color' }), 'Accent 2')
  await becomes('text takes a color of the theme', (c) => c.color.endsWith('@accent2'))
  await block('Cells').getByRole('button', { name: 'Fill', exact: true }).click()
  const fill = view.locator('.field', { hasText: 'Fill' }).locator('select')
  await fill.selectOption('color')
  await theme(block('Cells'), 'Accent 1, 40% lighter')
  await becomes('and so does a fill', (c) => c.fill.endsWith('@accent1+40'))
  await saved('they’re saved as Excel does', '<color theme="5"/>', '<fgColor theme="4" tint="0.4"/>')

  // Gradients and patterns.
  await fill.selectOption('gradient')
  await becomes('a gradient starts from the color there was', (c) => c.gradient?.stops[0][1].endsWith('@accent1+40') && c.gradient.angle === 90 && !c.fill)
  if (shots) await shot(page, `${shots}/gradient.png`)
  await fill.selectOption('pattern')
  await block('Cells').locator('select').filter({ has: page.locator('option', { hasText: 'Diagonal crosshatch' }) }).selectOption('darkGrid')
  await becomes('a pattern is one of Excel’s', (c) => c.pattern?.[0] === 'darkGrid' && !c.gradient)
  await saved('and saved by its name', '<patternFill patternType="darkGrid">')
  await run({ cmd: 'undo' })
  await run({ cmd: 'undo' })
  await becomes('undo brings the gradient back', (c) => !!c.gradient)
  await fill.selectOption('none')
  await becomes('and a cell can have no fill', (c) => !c.fill && !c.pattern && !c.gradient)

  // Borders, and text that shrinks.
  const border = async (name) => {
    await view.getByRole('button', { name: 'Borders' }).click()
    await page.getByRole('menuitem', { name, exact: true }).click()
  }
  await border('Diagonal up')
  await border('Diagonal down')
  await becomes('a cell can be crossed out', (c) => c.diagonalUp && c.diagonalDown)
  await theme(block('Cells'), 'Accent 6')
  await becomes('its borders take a color', (c) => c.borderColor.endsWith('@accent6'))
  await border('Remove diagonal up')
  await becomes('one diagonal goes by itself', (c) => !c.diagonalUp && c.diagonalDown)
  await saved('a diagonal is saved as Excel has it', 'diagonalDown="1"', '<diagonal style="thin"><color theme="9"/></diagonal>')
  await view.getByRole('button', { name: 'Shrink' }).click()
  await becomes('text can shrink to fit', (c) => c.shrink && !c.wrap)
  await view.getByRole('button', { name: 'Wrap' }).click()
  await becomes('or wrap instead', (c) => c.wrap && !c.shrink)
  if (shots) await shot(page, `${shots}/borders.png`)

  // After a crash it's all still there.
  await fill.selectOption('gradient')
  const before = await cell()
  await crash(page)
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  await select(1, 0)
  await becomes('a crash loses none of it', (c) => JSON.stringify([c.gradient, c.borderColor, c.numberFormat, c.wrap]) === JSON.stringify([before.gradient, before.borderColor, before.numberFormat, before.wrap]))
} finally {
  await done(browser, logs)
}
