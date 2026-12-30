// Radar, stock, bubble, surface and combo charts, trendlines and error bars: made and changed in the
// inspector, drawn, undone, there after a crash and after saving, and in a PDF. SHOTS=dir saves screenshots.
import { check, crash, done, inspectorTab, launch, open, settled, start } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  const run = (cmd) => page.evaluate((c) => window.__sheets.run(c), cmd)
  const rows = ['Day\tVolume\tOpen\tHigh\tLow\tClose', 'Mon\t900\t20\t25\t18\t24', 'Tue\t1500\t24\t26\t21\t22', 'Wed\t700\t22\t29\t22\t28', 'Thu\t800\t28\t30\t25\t26']
  await run({ cmd: 'paste', sheet: 0, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: rows.join('\n') })
  const view = page.locator('.view[data-active="true"]')
  const chart = () => page.evaluate(() => window.__sheets.chartsOf(0)[0])
  const becomes = async (what, read, ok) => { const now = await settled(read, ok); check(what, ok(now), JSON.stringify(now)?.slice(0, 500)) }
  const kinds = (c) => c?.series.map((s) => `${s.kind}${s.second ? ' 2' : ''}`).join()
  const press = (name) => view.getByRole('button', { name, exact: true }).click()
  const pick = (label, value) => view.locator('label.field').filter({ has: page.getByText(label, { exact: true }) }).locator('select').selectOption(value)
  const marks = (selector) => view.locator(`.sg-chart svg ${selector}`).count()
  const shot = (name) => shots && view.locator('.sg-chart').first().screenshot({ path: `${shots}/${name}.png` })

  // Made from the cells picked, and refused with what it takes.
  await run({ cmd: 'select', sheet: 0, anchor: [0, 0], focus: [4, 2] })
  await inspectorTab(page, 'Insert')
  await press('Insert chart')
  await page.getByRole('menuitem', { name: 'Stock chart' }).click()
  await view.getByText('A stock chart needs columns for high, low and close').waitFor()
  check('a stock chart of two columns isn’t made', !(await chart()))
  await run({ cmd: 'select', sheet: 0, anchor: [0, 0], focus: [4, 5] })
  await inspectorTab(page, 'Insert')
  await press('Insert chart')
  await page.getByRole('menuitem', { name: 'Stock chart' }).click()
  await becomes('five columns make one with volume and prices', chart, (c) => kinds(c) === 'column,stock 2,stock 2,stock 2,stock 2')
  check('it’s drawn with columns, and bars from open to close', (await marks('rect[width]')) >= 1 + 4 + 4)
  await shot('stock')

  // Its kind changes in the inspector.
  for (const [name, kind] of [['Radar', 'radar'], ['Surface', 'surface'], ['Column', 'column']]) {
    await pick('Chart type', kind)
    await becomes(`${name} makes it a ${kind} chart`, chart, (c) => c.series.every((s) => s.kind === kind && !s.second))
    await shot(kind)
  }
  await view.getByRole('textbox', { name: 'Cells the chart plots' }).fill('A1:D5')
  await page.keyboard.press('Enter')
  await becomes('with other cells', chart, (c) => c.series.length === 3)
  // A pie's last slices go in a second one, or a bar.
  await pick('Chart type', 'pie')
  for (const [name, variant] of [['Pie of pie', 'pieOfPie'], ['Bar of pie', 'barOfPie']]) {
    await view.getByRole('radio', { name, exact: true }).click()
    await becomes(`${name} splits it`, chart, (c) => c.variant === variant && c.groups[0].split.second.join() === '2,3')
    await shot(variant)
  }
  check('with lines to the bar', (await view.locator('.sg-chart svg rect[stroke-width="2"]').count()) === 2 && (await view.locator('.sg-chart svg line').count()) === 2)
  await pick('Chart type', 'column')
  await pick('Chart type', 'combo')
  await becomes('Combo draws the last series as a line', chart, (c) => kinds(c) === 'column,column,line')
  await pick('Series', '0')
  await view.getByRole('switch', { name: 'Second axis' }).click()
  await becomes('a series goes on the second axis', chart, (c) => kinds(c) === 'column 2,column,line')
  await view.getByRole('textbox', { name: 'Second axis title' }).fill('Shares')
  await page.keyboard.press('Enter')
  await becomes('which has a title', () => view.locator('.sg-chart').textContent(), (t) => t.includes('Shares'))
  await pick('Type', 'area')
  await becomes('and is of another kind', chart, (c) => kinds(c) === 'area 2,column,line')
  await pick('Series', '2')

  // A trendline and error bars.
  await press('Add trendline')
  await becomes('a trendline starts straight, and the legend has it', () => view.locator('.sg-chart').textContent(), (t) => t.includes('Linear (High)'))
  await view.getByRole('checkbox', { name: 'Equation' }).check()
  await view.getByRole('checkbox', { name: 'R²' }).check()
  await becomes('it says its equation and fit', () => view.locator('.sg-chart').textContent(), (t) => t.includes('y = 1.8x + 23') && t.includes('R² = 0.9529'))
  await view.getByRole('textbox', { name: 'Forward' }).fill('2')
  await page.keyboard.press('Enter')
  await becomes('and goes on past the last point', chart, (c) => c.series[2].trends[0].points.at(-1)[0] === 5)
  await press('Add error bars')
  await pick('Standard error', 'percent')
  await view.getByRole('textbox', { name: 'Amount' }).fill('10')
  await page.keyboard.press('Enter')
  await becomes('error bars reach a share of each value', chart, (c) => c.series[2].errors[0].ends[0][1] === 2.5)
  await shot('combo')
  const combo = await chart()
  await page.locator('.sg-chart').first().focus()
  await page.keyboard.press('ControlOrMeta+z')
  await becomes('undo takes back one change', chart, (c) => c.series[2].errors[0].value === 5)
  await page.keyboard.press('ControlOrMeta+Shift+z')
  await becomes('and redo makes it again', chart, (c) => JSON.stringify(c) === JSON.stringify(combo))
  await run({ cmd: 'input', sheet: 0, row: 4, col: 3, text: '36' })
  await becomes('the line follows the cells', chart, (c) => c.series[2].trends[0].label[0] === 'y = 3.6x + 20')
  // A file says each color, which a new chart leaves to the theme.
  const drawn = () => page.evaluate(() => JSON.stringify(window.__sheets.chartsOf(0)).replace(/"color":("#?\w+"|null),?/g, ''))
  const was = await drawn()

  // In a PDF, with its text and lines.
  const pdf = await page.evaluate(async () => {
    const { convert, PdfEngine, pdfText } = await window.__loadPdfOcrTestApi()
    window.__fake.savePath = '/charts.pdf'
    await convert.convertAndDeliver(window.__workspace.useWorkspace.getState().activeId, 'pdf', 'save')
    const reader = await PdfEngine.create()
    try {
      const { pages } = await reader.call('open', [new Uint8Array(window.__fake.files.get('/charts.pdf')).buffer, ''])
      const out = []
      for (const p of pages) out.push(pdfText.textOf(pdfText.buildPageText(await reader.call('glyphs', [p.key]), [], p.width, p.height)))
      return out.join('\n')
    } finally {
      reader.destroy()
    }
  })
  check('a PDF has the chart as text', pdf.includes('y = 3.6x + 20') && pdf.includes('Linear (High)'), pdf.slice(0, 400))

  await crash(page)
  await page.waitForFunction(() => window.__sheets?.chartsOf(0).length === 1)
  await becomes('it’s the same after a crash', async () => (await drawn()) === was, (same) => same)
  await page.evaluate(() => window.__fake.files.set('/tmp/charts.xlsx', window.__sheets.doc.save()))
  await open(page, '/tmp/charts.xlsx')
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.length === 2 && window.__sheets?.chartsOf(0).length === 1)
  const now = await drawn()
  check('and after saving and opening', now === was, `${was}\n${now}`)

  // Taken out again, from the file.
  await view.locator('.sg-chart').first().click({ position: { x: 20, y: 20 } })
  await pick('Series', '2')
  await press('Delete trendline')
  await press('Delete error bars')
  await becomes('both can be deleted', chart, (c) => !c.series[2].trends && !c.series[2].errors)
} finally {
  await done(browser, logs)
}
