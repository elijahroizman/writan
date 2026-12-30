// New charts on slides: every kind, their data (typed, added to, pasted from a spreadsheet), titles and legend,
// and that what's saved has a workbook PowerPoint can edit. SHOTS=dir saves screenshots.
import JSZip from 'jszip'
import { launch, start, open, check, done, shot } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch()
try {
  await start(page)
  const view = page.locator('.view[data-active="true"]')
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.waitForFunction(() => window.__slides?.slides.length === 2)
  await page.evaluate(() => window.__slides.run({ cmd: 'addSlide', after: 1, layout: window.__slides.layouts.find((l) => l.type === 'blank')?.path ?? null }))
  const add = async (label) => {
    await page.evaluate(() => window.__slides.run({ cmd: 'selectFrames', ids: [] }))
    await view.getByRole('button', { name: 'Chart', exact: true }).click()
    await page.getByRole('menuitem', { name: label, exact: true }).click()
  }
  const chart = () => page.evaluate(() => { const e = window.__slides; return e.chartInfo(e.state.active, Number(e.state.frames[0])) })
  const until = async (what, get, ok) => {
    let got
    for (let i = 0; i < 60; i++) {
      got = await get()
      if (ok(got)) break
      await page.waitForTimeout(50)
    }
    check(what, ok(got), JSON.stringify(got)?.slice(0, 400))
  }
  await add('Column')
  await until('a new chart is on the slide and picked', chart, (c) => c?.kind === 'column' && c.series.length === 3)
  check('it’s drawn', (await view.locator('.sc-slide [data-id="chart"]').count()) === 1)
  const section = view.locator('.section, section').filter({ has: page.getByLabel('Chart title') }).last()
  const type = async (label, text) => {
    await section.getByLabel(label, { exact: true }).fill(text)
    await page.keyboard.press('Enter')
  }
  await type('Chart title', 'Visitors')
  await type('Value axis title', 'Thousands')
  await type('Value 2', '6.25')
  await type('Category 1', 'Spring')
  await until('its title, axes and data can be typed', chart, (c) => c.title === 'Visitors' && c.axes[1] === 'Thousands' && c.series[0].values[1] === 6.25 && c.series[2].categories[0] === 'Spring')
  await section.getByRole('button', { name: 'Add row' }).click()
  await type('Category 5', 'Next spring')
  await type('Value 5', '7')
  await section.getByRole('button', { name: 'Add series' }).click()
  await until('rows and series can be added', chart, (c) => c.series.length === 4 && c.series[3].name === 'Series 4' && c.series[0].values[4] === 7 && c.series[3].values.length === 5)
  if (shots) await shot(page, `${shots}/chart.png`)
  await section.getByRole('button', { name: 'Delete series' }).click()
  await section.getByRole('button', { name: 'Delete row 1', exact: true }).click()
  await until('and taken out', chart, (c) => c.series.length === 3 && c.series[0].categories.join() === 'Category 2,Category 3,Category 4,Next spring')

  // From a spreadsheet, over what's there and past it.
  const paste = (label, text) =>
    section.getByLabel(label, { exact: true }).evaluate((el, text) => {
      const data = new DataTransfer()
      data.setData('text/plain', text)
      el.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
    }, text)
  await paste('Category 1', 'Lisbon\t1,200\t10%\nPorto\t900\t\n')
  await until('cells pasted from a spreadsheet go in', chart, (c) => c.series[0].categories.slice(0, 3).join() === 'Lisbon,Porto,Category 4' && c.series[0].values[0] === 1200 && c.series[1].values[0] === 0.1 && c.series[1].values[1] === null)

  // Another kind, with the same data.
  await page.evaluate(() => { const e = window.__slides; const id = Number(e.state.frames[0]); e.run({ cmd: 'editChart', id, edit: { field: 'legend', value: 'right' } }) })
  const before = await chart()
  await section.getByLabel('Type').selectOption({ label: 'Line' })
  await until('its type can change, and its data stays', chart, (c) => c.kind === 'line' && JSON.stringify(c.series.map((s) => s.values)) === JSON.stringify(before.series.map((s) => s.values)) && c.legend === 'right' && c.title === 'Visitors')
  await page.evaluate(() => window.__slides.run({ cmd: 'undo' }))
  await until('undo takes that back', chart, (c) => c.kind === 'column')

  const zip = await JSZip.loadAsync(new Uint8Array(await page.evaluate(() => [...window.__slides.save()])))
  const parts = Object.keys(zip.files).filter((n) => /charts\/chart|embeddings\//.test(n) && !n.endsWith('/'))
  const xml = await zip.file('ppt/charts/chart1.xml').async('string')
  const book = await JSZip.loadAsync(await zip.file(parts.find((n) => n.endsWith('.xlsx'))).async('uint8array'))
  const strings = (await book.file('xl/sharedStrings.xml')?.async('string')) ?? (await book.file('xl/worksheets/sheet1.xml').async('string'))
  check('it’s saved with a workbook of its data', /<c:externalData r:id=/.test(xml) && /Sheet1!\$B\$2:\$B\$5/.test(xml) && strings.includes('Lisbon') && strings.includes('Series 1'), `${parts}`)

  // Every kind draws.
  const kinds = ['Stacked column', '100% stacked bar', 'Line', 'Stacked area', 'Pie', 'Doughnut', 'Scatter']
  for (const label of kinds) await add(label)
  const drawn = await view.locator('.sc-slide [data-id="chart"]').evaluateAll((all) => all.map((c) => c.querySelectorAll('path, [style*="background"], svg').length))
  check('every kind draws', drawn.length === kinds.length + 1 && drawn.every((n) => n > 0), drawn.join())
  if (shots) {
    await page.evaluate(() => {
      const e = window.__slides
      e.elements.filter((x) => x.type === 'chart').forEach((x, i) => e.run({ cmd: 'setBox', id: Number(x.id), x: 10 + (i % 4) * 316, y: 20 + Math.floor(i / 4) * 350, w: 306, h: 330, rot: 0 }))
      e.run({ cmd: 'selectFrames', ids: [] })
    })
    await page.waitForTimeout(200)
    await shot(page, `${shots}/charts.png`)
  }

  // A bubble chart with two series, and a chart with grouped categories, as other apps save them.
  // `newer`: the plot is one of the kinds Office 2016 brought, whose part is another.
  const other = async (name, plot, cells, newer = false) => {
    await page.evaluate(() => {
      window.__was = window.__slides
      window.__workspace.useWorkspace.getState().newDocument('pptx')
    })
    await page.waitForFunction(() => window.__slides !== window.__was && window.__slides?.slides.length === 2)
    const saved = await page.evaluate(() => {
      const e = window.__slides
      e.run({ cmd: 'insertChart', kind: 'column', grouping: 'standard' })
      return [...e.save()]
    })
    const zip = await JSZip.loadAsync(new Uint8Array(saved))
    const part = Object.keys(zip.files).find((n) => /^ppt\/charts\/chart[^/]*\.xml$/.test(n))
    const xml = await zip.file(part).async('string')
    if (newer) {
      const cx = 'xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex"'
      const swap = async (file, from, to) => zip.file(file, (await zip.file(file).async('string')).replace(from, () => to))
      zip.file(part, `<cx:chartSpace ${cx} xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">${plot.replace('<cx:chartData>', `<cx:chartData><cx:externalData r:id="${/<c:externalData r:id="(\w+)"/.exec(xml)[1]}" cx:autoUpdate="0"/>`)}</cx:chartSpace>`)
      await swap('[Content_Types].xml', 'application/vnd.openxmlformats-officedocument.drawingml.chart+xml', 'application/vnd.ms-office.chartex+xml')
      await swap('ppt/slides/_rels/slide1.xml.rels', 'http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart"', 'http://schemas.microsoft.com/office/2014/relationships/chartEx"')
      await swap('ppt/slides/slide1.xml', '<c:chart ', `<cx:chart ${cx} `)
    } else zip.file(part, xml.replace(/<c:plotArea>.*<\/c:plotArea>/s, () => `<c:plotArea>${plot}</c:plotArea>`))
    const book = Object.keys(zip.files).find((n) => /^ppt\/embeddings\/.*\.xlsx$/.test(n))
    const inner = await JSZip.loadAsync(await zip.file(book).async('uint8array'))
    const cell = (v, at) => (v === '' ? '' : typeof v === 'number' ? `<c r="${at}"><v>${v}</v></c>` : `<c r="${at}" t="inlineStr"><is><t>${v}</t></is></c>`)
    const rows = cells.map((row, r) => `<row r="${r + 1}">${row.map((v, c) => cell(v, `${'ABCDE'[c]}${r + 1}`)).join('')}</row>`).join('')
    const sheet = 'xl/worksheets/sheet1.xml'
    inner.file(sheet, (await inner.file(sheet).async('string')).replace(/<sheetData>.*<\/sheetData>/s, () => `<sheetData>${rows}</sheetData>`))
    zip.file(book, await inner.generateAsync({ type: 'uint8array' }))
    const made = [...(await zip.generateAsync({ type: 'uint8array' }))]
    await page.evaluate(([name, bytes]) => {
      window.__was = window.__slides
      window.__fake.files.set(`/out/${name}`, Object.assign(new Uint8Array(bytes), { mtime: 1 }))
    }, [name, made])
    await open(page, [`/out/${name}`])
    await page.waitForFunction(() => window.__slides !== window.__was && window.__slides?.elements.some((el) => el.type === 'chart'))
    await page.evaluate(() => {
      const e = window.__slides
      e.run({ cmd: 'selectFrames', ids: [Number(e.elements.find((el) => el.type === 'chart').id)] })
    })
  }
  const num = (tag, f, v) => `<c:${tag}><c:numRef><c:f>Sheet1!${f}</c:f><c:numCache><c:ptCount val="${v.length}"/>${v.map((x, i) => `<c:pt idx="${i}"><c:v>${x}</c:v></c:pt>`).join('')}</c:numCache></c:numRef></c:${tag}>`
  const tx = (f, v) => `<c:tx><c:strRef><c:f>Sheet1!${f}</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>${v}</c:v></c:pt></c:strCache></c:strRef></c:tx>`
  const ids = '<c:axId val="1"/><c:axId val="2"/>'
  const axis = (kind, id, side) => `<c:${kind}><c:axId val="${id}"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="${side}"/><c:crossAx val="${3 - id}"/></c:${kind}>`
  const bubble = (i, name, y, size) => `<c:ser><c:idx val="${i}"/><c:order val="${i}"/>${tx(`$${y}$1`, name)}${num('xVal', '$A$2:$A$3', [1, 2])}${num('yVal', `$${y}$2:$${y}$3`, [5 + i, 6 + i])}${num('bubbleSize', `$${size}$2:$${size}$3`, [10, 20])}</c:ser>`
  await other('Bubbles.pptx', `<c:layout/><c:bubbleChart><c:varyColors val="0"/>${bubble(0, 'North', 'B', 'C')}${bubble(1, 'South', 'D', 'E')}${ids}</c:bubbleChart>${axis('valAx', 1, 'b')}${axis('valAx', 2, 'l')}`, [['X', 'North', 'Size', 'South', 'Size'], [1, 5, 10, 6, 10], [2, 6, 20, 7, 20]])
  await section.getByRole('button', { name: 'Add row' }).click()
  await type('Category 3', '3')
  await type('Value 3', '7')
  await type('Size 3', '30')
  await section.getByRole('button', { name: 'Add series' }).click()
  await until('bubbles take rows and series, with sizes', chart, (c) => c.series.length === 3 && c.series[0].values.join() === '5,6,7' && c.series[0].sizes.join() === '10,20,30' && c.series[1].categories.join() === '1,2,3' && c.series[2].sizes.join() === '1,1,1')
  if (shots) await shot(page, `${shots}/bubbles.png`)

  const level = (all) => `<c:lvl>${all.map((t, i) => (t ? `<c:pt idx="${i}"><c:v>${t}</c:v></c:pt>` : '')).join('')}</c:lvl>`
  const grouped = `<c:cat><c:multiLvlStrRef><c:f>Sheet1!$A$2:$B$4</c:f><c:multiLvlStrCache><c:ptCount val="3"/>${level(['Jan', 'Feb', 'Apr'])}${level(['Q1', '', 'Q2'])}</c:multiLvlStrCache></c:multiLvlStrRef></c:cat>`
  await other('Groups.pptx', `<c:layout/><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:ser><c:idx val="0"/><c:order val="0"/>${tx('$C$1', 'Sales')}${grouped}${num('val', '$C$2:$C$4', [1, 2, 3])}</c:ser>${ids}</c:barChart>${axis('catAx', 1, 'b')}${axis('valAx', 2, 'l')}`, [['', '', 'Sales'], ['Q1', 'Jan', 1], ['', 'Feb', 2], ['Q2', 'Apr', 3]])
  await section.getByRole('button', { name: 'Add row' }).click()
  await type('Group 4', 'Q3')
  await type('Category 4', 'Jul')
  await section.getByRole('button', { name: 'Delete row 1', exact: true }).click()
  await until('grouped categories take rows, with their groups', chart, (c) => JSON.stringify(c.groups) === '[["Q1","Q2","Q3"]]' && c.series[0].categories.join() === 'Feb,Apr,Jul')
  if (shots) await shot(page, `${shots}/groups.png`)

  // The kinds Office 2016 brought.
  const points = (all) => `<cx:lvl ptCount="${all.length}">${all.map((t, i) => `<cx:pt idx="${i}">${t}</cx:pt>`).join('')}</cx:lvl>`
  const months = ['Start', 'Sales', 'Costs', 'End']
  const amounts = [100, 60, -50, 110]
  const fall = `<cx:chartData><cx:data id="0"><cx:strDim type="cat"><cx:f>Sheet1!$A$2:$A$5</cx:f>${points(months)}</cx:strDim><cx:numDim type="val"><cx:f>Sheet1!$B$2:$B$5</cx:f>${points(amounts)}</cx:numDim></cx:data></cx:chartData><cx:chart><cx:plotArea><cx:plotAreaRegion><cx:series layoutId="waterfall"><cx:tx><cx:txData><cx:f>Sheet1!$B$1</cx:f><cx:v>Cash</cx:v></cx:txData></cx:tx><cx:dataId val="0"/><cx:layoutPr><cx:subtotals><cx:idx val="0"/><cx:idx val="3"/></cx:subtotals></cx:layoutPr></cx:series></cx:plotAreaRegion></cx:plotArea></cx:chart>`
  await other('Waterfall.pptx', fall, [['', 'Cash'], ...months.map((m, i) => [m, amounts[i]])], true)
  check('a waterfall stays one, with its one series', (await section.getByRole('button', { name: 'Add series' }).count()) === 0 && (await section.locator('label.field', { hasText: 'Type' }).count()) === 0)
  await section.getByRole('button', { name: 'Delete row 2', exact: true }).click()
  await section.getByRole('button', { name: 'Add row' }).click()
  await type('Category 4', 'Later')
  await type('Value 4', '25')
  await until('and takes rows', chart, (c) => c.series[0].categories.join() === 'Start,Costs,End,Later' && c.series[0].values.join() === '100,-50,110,25')
  if (shots) await shot(page, `${shots}/waterfall.png`)
  const fallen = await JSZip.loadAsync(new Uint8Array(await page.evaluate(() => [...window.__slides.save()])))
  const fallenPart = await fallen.file(Object.keys(fallen.files).find((n) => /^ppt\/charts\/chart[^/]*\.xml$/.test(n))).async('string')
  check('its totals stay on their rows in the file', fallenPart.includes('<cx:subtotals><cx:idx val="0"/><cx:idx val="2"/></cx:subtotals>'), fallenPart.slice(0, 1500))
} finally {
  await done(browser, logs)
}
