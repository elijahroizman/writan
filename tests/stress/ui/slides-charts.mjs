// New charts on slides: every kind, their data (typed, added to, pasted from a spreadsheet), titles and legend,
// and that what's saved has a workbook PowerPoint can edit. SHOTS=dir saves screenshots.
import JSZip from 'jszip'
import { launch, start, check, done, shot } from './harness.mjs'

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
} finally {
  await done(browser, logs)
}
