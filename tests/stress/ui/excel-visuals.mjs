import { mkdirSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, check, done, TMP } from './harness.mjs'
const { browser, page, logs } = await launch()

let files = 0
/** Saves the open workbook with some of a part's markup changed, as another app might write it, and gives its path. Each has its own, or its tab would only be shown again. */
async function rewritten(part, ...changes) {
  const zip = await JSZip.loadAsync(Buffer.from(await page.evaluate(async () => Array.from(await window.__sheets.save()))))
  let xml = await zip.file(part).async('string')
  for (const [from, to] of changes) {
    if (!xml.match(from)) throw Error(`${from} isn't in ${part}`)
    xml = xml.replace(from, to)
  }
  zip.file(part, xml)
  const path = join(TMP, 'excel-visuals', `${++files}.xlsx`)
  mkdirSync(join(TMP, 'excel-visuals'), { recursive: true })
  writeFileSync(path, await zip.generateAsync({ type: 'nodebuffer' }))
  return path
}

try {
  await start(page)
  await open(page, resolve(import.meta.dirname, '../samples/S2-xlsx-cf-validation-picture.xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length === 1)
  const view = page.locator('.view[data-active=true]')
  const html = await view.locator('.sg-cells').innerHTML()
  check('conditional fill from a formula rule shows', html.includes('#c6efce'))
  check('conditional fill from a cell rule shows', html.includes('#ffc7ce'))
  check('color scale shows', html.includes('#f8696b') && html.includes('#63be7b'))
  check('data bars show', html.includes('linear-gradient'))
  check('icon set shows', (await view.locator('.sg-cells svg.pa').count()) >= 4)
  const pic = view.locator('.sg-picture img')
  await pic.waitFor()
  check('picture shows with its image', (await pic.evaluate((img) => img.complete && img.naturalWidth)) === 96)
  await page.evaluate(() => window.__sheets.run({ cmd: 'select', sheet: 0, anchor: [5, 0], focus: [5, 0] }))
  check('validation prompt shows', (await view.locator('.sg-prompt').textContent())?.includes('Pick a status'))
  await view.locator('.sg-dropdown-button').click()
  await page.keyboard.press('Escape')
  check('Escape closes the list', (await view.locator('.sg-dropdown-list').count()) === 0)
  await view.locator('.sg-dropdown-button').click()
  const list = await view.locator('.sg-dropdown-list').boundingBox()
  const body = await view.locator('.sg-body').boundingBox()
  check('the list opens inside the sheet', list.x >= body.x - 1)
  await view.locator('.sg-dropdown-list li', { hasText: 'Late' }).click()
  check('picking from the list fills the cell', await page.evaluate(() => window.__sheets.doc.cell(0, 5, 0).includes('"display":"Late"')))
  await page.evaluate(() => window.__sheets.run({ cmd: 'select', sheet: 0, anchor: [6, 0], focus: [6, 0] }))
  await view.locator('.sg-input').focus()
  await page.keyboard.type('Lost')
  await page.keyboard.press('Enter')
  const dialog = page.getByRole('alertdialog')
  await dialog.waitFor()
  check('a refused value explains why', (await dialog.textContent())?.includes('Pick Open, Late or Done'))
  await dialog.getByRole('button', { name: 'OK' }).click()
  check('a refused value is not put in', await page.evaluate(() => !window.__sheets.doc.cell(0, 6, 0).includes('Lost')))
  await page.screenshot({ path: join(TMP, `excel-visuals-${process.env.ENGINE ?? 'chromium'}.png`) })

  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  const grid = view.locator('.sg-cells')
  const run = (cmd) => page.evaluate((c) => window.__sheets.run({ sheet: 0, ...c }), cmd)
  const input = (row, col, text) => run({ cmd: 'input', row, col, text })
  const cell = (text) => grid.getByText(text, { exact: true })
  const width = (text) => cell(text).evaluate((span) => parseFloat(span.parentElement.style.width))
  await run({ cmd: 'columnWidth', col: 0, px: 44 })
  await input(0, 0, '123456789')
  await run({ cmd: 'format', range: { r0: 0, c0: 0, r1: 0, c1: 0 }, patch: { numberFormat: '0' } })
  await input(1, 0, 'label <b> & text')
  await input(2, 0, 'merged')
  await run({ cmd: 'merge', range: { r0: 2, c0: 0, r1: 2, c1: 1 } })
  await input(30, 0, 'overlap')
  await input(70, 0, 'below')
  await input(160, 0, 'far away')
  const overlap = await cell('overlap').elementHandle()
  const label = await cell('label <b> & text').elementHandle()
  check('a narrow number shows hashes', (await grid.locator('span').filter({ hasText: /^#+$/ }).count()) === 1)
  const merged = await width('merged')
  check('a label spills across empty cells', await width('label <b> & text') > merged)
  await input(1, 1, 'stop')
  check('editing a neighbour keeps the label span', await label.evaluate((el) => el.isConnected))
  check('the neighbour clips the label and the merge still spans two columns', await width('label <b> & text') === 44 && merged > 44 && await width('merged') === merged)
  await run({ cmd: 'columnWidth', col: 0, px: 140 })
  await cell('123456789').waitFor()
  check('widening a column removes the hashes', (await grid.locator('span').filter({ hasText: /^#+$/ }).count()) === 0)
  const scrollToRow = (row) => view.locator('.sg-scroller').evaluate((el, row) => {
    el.scrollTop = window.__sheets.geometryOf(0).y(row)
  }, row)
  await scrollToRow(32)
  await cell('below').waitFor({ state: 'attached' })
  check('a scroll retains the overlapping row', await overlap.evaluate((el) => el.isConnected && el.textContent === 'overlap'))
  check('the old row leaves the grid', await cell('merged').count() === 0)
  await scrollToRow(150)
  await cell('far away').waitFor()
  check('a jump reuses an outgoing span with the new text', await overlap.evaluate((el) => el.isConnected && el.textContent === 'far away'))
  await scrollToRow(0)
  await cell('merged').waitFor()
  check('scrolling back removes the outgoing row and restores the label once', await cell('below').count() === 0 && await cell('label <b> & text').count() === 1)

  // From a file: a label with a raised footnote mark.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await input(0, 0, 'x')
  await open(page, await rewritten('xl/worksheets/sheet1.xml', ['</sheetData>', '<row r="9"><c r="A9" t="inlineStr"><is><r><t>Total assets</t></r><r><rPr><vertAlign val="superscript"/></rPr><t>2</t></r></is></c></row></sheetData>']))
  await page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 8, 0)).display === 'Total assets2')
  const parts = () => view.locator('.sg-cells > *', { hasText: /2$/ }).last().locator('span').allTextContents()
  const pick = () => run({ cmd: 'select', anchor: [8, 0], focus: [8, 0] })
  await pick()
  await view.locator('.sg-input').focus()
  for (const key of ['F2', 'End', 'ArrowLeft', 'Shift+Home']) await page.keyboard.press(key)
  await page.keyboard.type('Net income')
  await page.keyboard.press('Enter')
  check('a footnote mark stays when the label before it is replaced', (await parts()).join('|') === 'Net income|2', (await parts()).join('|'))
  await pick()
  await view.locator('.formula-input').click()
  await page.keyboard.press('ControlOrMeta+A')
  await page.keyboard.type('57.52')
  await page.keyboard.press('Enter')
  check('replacing it all leaves what was typed', (await parts()).join('|') === '57.52', (await parts()).join('|'))

  // Charts: a scatter chart's years fill its width, and a bar chart starts at the bottom, as in Excel.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  for (const [r, row] of [['Year', 'Rate'], ['1990', '96'], ['2005', '98'], ['2024', '100']].entries()) for (const [c, text] of row.entries()) await input(r, c, text)
  const table = { r0: 0, c0: 0, r1: 3, c1: 1 }
  await run({ cmd: 'addChart', range: table, kind: 'scatter' })
  const chart = view.locator('.sg-chart-svg svg')
  const dots = await chart.locator('circle').evaluateAll((els) => els.map((el) => [Number(el.getAttribute('cx')), Number(el.getAttribute('cy'))]))
  check('a scatter chart of years fills its width', dots[2][0] - dots[0][0] > 200, JSON.stringify(dots))
  check('values close together fill its height', dots[0][1] - dots[2][1] > 60, JSON.stringify(dots))
  await run({ cmd: 'setChart', index: 0, patch: { kind: 'bar', range: 'B2:B4' } })
  const labelY = (text) => chart.locator('text', { hasText: new RegExp(`^${text}$`) }).first().evaluate((el) => Number(el.getAttribute('y')))
  check('a bar chart lists its categories from the bottom up', await labelY('1') > await labelY('3'))

  await open(page, resolve(import.meta.dirname, '../samples/S2-xlsx-date-axis.xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets[0].name === 'Weights')
  await chart.locator('text', { hasText: /^1 Jan 24$/ }).waitFor()
  // Rows run from 2 December back to 1 January, with 14 days between the last two and 182 between the first.
  const days = await chart.locator('circle').evaluateAll((els) => els.map((el) => Number(el.getAttribute('cx'))))
  check('a date axis spaces points by their dates, from the earliest', days.length === 4 && Math.abs((days[3] - days[2]) / (days[1] - days[0]) - 182 / 14) < 0.1, JSON.stringify(days))

  // A scatter chart whose file counts blanks as zero.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  for (const [r, row] of [['x', 'y'], ['1', '4'], ['2', ''], ['3', '6']].entries()) for (const [c, text] of row.entries()) await input(r, c, text)
  await run({ cmd: 'addChart', range: table, kind: 'scatter' })
  check('a blank isn\'t drawn', (await chart.locator('circle').count()) === 2)
  await open(page, await rewritten('xl/charts/chart1.xml', ['<c:dispBlanksAs val="gap"/>', '<c:dispBlanksAs val="zero"/>']))
  await page.waitForFunction(() => window.__sheets.chartsOf(0)[0]?.blanks === 'zero')
  check('one counts as zero when the file says', (await chart.locator('circle').count()) === 3)

  // Monthly columns with a line of weekly readings, on a second date axis.
  const readings = [['Month', 'Sales', 'Reading', 'Week'], ['1/1/2024', '30', '1', '1/8/2024'], ['2/1/2024', '20', '2', '1/15/2024'], ['3/1/2024', '10', '3', '1/22/2024'], ['', '', '4', '1/29/2024'], ['', '', '5', '2/5/2024']]
  const weekly = async (axis) => {
    await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
    for (const [r, row] of readings.entries()) for (const [c, text] of row.entries()) await input(r, c, text)
    await run({ cmd: 'addChart', range: { r0: 0, c0: 0, r1: 3, c1: 2 }, kind: 'column' })
    const path = await rewritten(
      'xl/charts/chart1.xml',
      [/<c:catAx>(.*?)<\/c:catAx>/, '<c:dateAx>$1<c:baseTimeUnit val="days"/></c:dateAx>'],
      [/(<c:ser><c:idx val="1".*?<\/c:ser>)(.*?)<\/c:barChart>/, (_, line, rest) => `${rest}</c:barChart><c:lineChart><c:grouping val="standard"/>${line.replace('$A$2:$A$4', '$D$2:$D$6').replace('$C$2:$C$4', '$C$2:$C$6').replace(/<c:invertIfNegative.*?>/, '')}<c:marker val="1"/><c:axId val="3"/><c:axId val="4"/></c:lineChart>`],
      ['</c:plotArea>', `<c:valAx><c:axId val="4"/><c:scaling/><c:delete val="0"/><c:axPos val="r"/><c:crossAx val="3"/></c:valAx><c:dateAx><c:axId val="3"/><c:scaling/><c:delete val="${axis === 'own' ? 0 : 1}"/><c:axPos val="t"/><c:crossAx val="4"/><c:crosses val="max"/><c:baseTimeUnit val="days"/></c:dateAx></c:plotArea>`],
    )
    await open(page, path)
    await page.waitForFunction(() => window.__sheets.chartsOf(0)[0]?.ownCategories?.length)
    await chart.locator('circle').first().waitFor()
    const marks = (tag, x) => chart.locator(tag).evaluateAll((els, x) => els.map((el) => Number(el.getAttribute(x)) + Number(x === 'x' ? el.getAttribute('width') : 0) / 2), x)
    const palette = await page.evaluate(() => window.__sheets.chartsOf(0)[0].palette)
    return { columns: await marks(`rect[fill="${palette[0]}"]:not([rx])`, 'x'), dots: await marks('circle', 'cx'), labels: await chart.locator('text').allTextContents() }
  }
  const near = (a, b) => Math.abs(a - b) < 0.6
  const [own, gone] = [await weekly('own'), await weekly('gone')]
  check('a line on its own date axis goes from end to end of it', near(own.dots.at(-1) - own.dots[0], (own.columns[2] - own.columns[0]) * (28 / 29) * (61 / 60)) && near(own.dots[1] - own.dots[0], own.dots[4] - own.dots[3]), JSON.stringify(own))
  check('that axis has its dates along the top', own.labels.length > gone.labels.length, JSON.stringify([own.labels, gone.labels]))
  const day = (gone.columns[2] - gone.columns[0]) / 60
  check('without that axis, the line is at its dates between the columns', gone.dots.length === 5 && gone.dots.every((x, i) => near(x, gone.columns[0] + (7 + 7 * i) * day)), JSON.stringify(gone))

  // Another color for the line leaves it a line.
  await run({ cmd: 'setChart', index: 0, patch: { color: [1, '00AA00'] } })
  await chart.locator('path[stroke="#00aa00"]').waitFor()
  check('a series takes another color and stays a line', (await chart.locator('circle[fill="#00aa00"]').count()) === 5 && (await chart.locator('circle').count()) === 5)

  // Columns for three months with a line over two halves, and bars on two value axes.
  const second = async (kind, names) => {
    await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
    for (const [r, row] of [['Month', 'Sales', 'Costs', 'Half'], ['Jan', '30', '4', 'First'], ['Feb', '20', '6', 'Second'], ['Mar', '10', '5']].entries()) for (const [c, text] of row.entries()) await input(r, c, text)
    await run({ cmd: 'addChart', range: { r0: 0, c0: 0, r1: 3, c1: 2 }, kind })
    const bar = kind === 'bar'
    const [open_, close] = bar ? ['<c:barChart><c:barDir val="bar"/><c:grouping val="clustered"/>', '</c:barChart>'] : ['<c:lineChart><c:grouping val="standard"/>', '</c:lineChart>']
    await open(page, await rewritten(
      'xl/charts/chart1.xml',
      [/(<c:ser><c:idx val="1".*?<\/c:ser>)(.*?)<\/c:barChart>/, (_, series, rest) => `${rest}</c:barChart>${open_}${(names ? series.replace('$A$2:$A$4', '$D$2:$D$3').replace('$C$2:$C$4', '$C$2:$C$3') : series).replace(/<c:invertIfNegative.*?>/, '')}${bar ? '' : '<c:marker val="1"/>'}<c:axId val="3"/><c:axId val="4"/>${close}`],
      ['</c:plotArea>', `<c:valAx><c:axId val="4"/><c:scaling/><c:delete val="0"/><c:axPos val="${bar ? 't' : 'r'}"/>${bar ? '<c:tickLblPos val="low"/>' : ''}<c:crossAx val="3"/></c:valAx><c:catAx><c:axId val="3"/><c:scaling/><c:delete val="${names ? 0 : 1}"/><c:axPos val="${bar ? 'r' : 't'}"/><c:crossAx val="4"/></c:catAx></c:plotArea>`],
    ))
    await page.waitForFunction((n) => window.__sheets.chartsOf(0)[0]?.groups?.length === 2 && !!window.__sheets.chartsOf(0)[0].ownCategories === n, names)
    await chart.locator('text', { hasText: /^Jan$/ }).waitFor()
    return Object.fromEntries((await chart.locator('text').evaluateAll((els) => els.map((el) => [el.textContent, [Number(el.getAttribute('x')), Number(el.getAttribute('y'))]]))))
  }
  const halves = await second('column', true)
  const [firstDot, secondDot] = await chart.locator('circle').evaluateAll((els) => els.map((el) => Number(el.getAttribute('cx'))))
  check('a line over names of its own is spread over them, and they run along the top', near(firstDot, halves.First[0]) && near(secondDot, halves.Second[0]) && near(secondDot - firstDot, (halves.Mar[0] - halves.Jan[0]) * 0.75) && halves.First[1] < 40 && halves.Jan[1] > 200, JSON.stringify(halves))
  const bars = await second('bar', false)
  // Its numbers are asked for at the bottom, where the first one's are.
  check('a second value axis of bars has its numbers along the top', bars['40'][1] > 200 && bars['8'][1] < 40, JSON.stringify(bars))
} finally { await done(browser, logs) }
