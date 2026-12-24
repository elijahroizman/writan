// Text boxes, shapes and form controls on a sheet show, over or under its charts as the file has them,
// move with their rows, and are in an exported PDF. The code that draws them comes in a file of its
// own (src/engine/onDemand.ts), which a workbook without any doesn't fetch.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, check, done, TMP } from './harness.mjs'

const NS = 'xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"'
const corner = (tag, col, row) => `<xdr:${tag}><xdr:col>${col}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>${row}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:${tag}>`
const box = (id, text, fill, row) => `<xdr:twoCellAnchor>${corner('from', 3, row)}${corner('to', 6, row + 3)}<xdr:sp><xdr:nvSpPr><xdr:cNvPr id="${id}" name="${text}"/><xdr:cNvSpPr/></xdr:nvSpPr><xdr:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="${fill}"/></a:solidFill></xdr:spPr><xdr:txBody><a:bodyPr/><a:p><a:r><a:rPr lang="en-US" sz="1100"/><a:t>${text}</a:t></a:r></a:p></xdr:txBody></xdr:sp><xdr:clientData/></xdr:twoCellAnchor>`
const VML = `<xml xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" xmlns:x="urn:schemas-microsoft-com:office:excel"><v:shape id="c" o:spid="_x0000_s1025" type="#_x0000_t201" style="position:absolute" filled="f"><v:textbox><div style="text-align:left"><font face="Tahoma" size="160" color="auto">Agree</font></div></v:textbox><x:ClientData ObjectType="Checkbox"><x:Anchor>7, 0, 1, 0, 9, 0, 2, 0</x:Anchor><x:Checked>1</x:Checked></x:ClientData></v:shape></xml>`

const { browser, page, logs } = await launch()
const fetched = []
page.on('request', (r) => { if (/sheets_on_demand.*\.wasm(?!.*[?&]url)/.test(r.url())) fetched.push(r.url()) })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  const saved = await page.evaluate(() => {
    const e = window.__sheets
    for (let r = 0; r < 4; r++) e.run({ cmd: 'input', sheet: 0, row: r, col: 0, text: `${r + 1}` })
    e.run({ cmd: 'addChart', sheet: 0, range: { r0: 0, c0: 0, r1: 3, c1: 0 }, kind: 'column' })
    const [c] = e.chartsOf(0)
    e.run({ cmd: 'moveChart', sheet: 0, index: 0, x: 192, y: 60, w: 400, h: 240 })
    return c && [...e.save()]
  })
  check('a workbook without shapes doesn’t fetch what draws them', fetched.length === 0, fetched.join())

  const zip = await JSZip.loadAsync(new Uint8Array(saved))
  const drawing = 'xl/drawings/drawing1.xml'
  const xml = await zip.file(drawing).async('string')
  const chart = /<xdr:twoCellAnchor[^]*<\/xdr:twoCellAnchor>/.exec(xml)[0]
  zip.file(drawing, xml.replace(chart, `${box(20, 'Under it', 'FFCC00', 4)}${chart}${box(21, 'Over it', '00CCFF', 9)}`))
  zip.file('xl/drawings/vmlDrawing1.vml', VML)
  const rels = 'xl/worksheets/_rels/sheet1.xml.rels'
  zip.file(rels, (await zip.file(rels).async('string')).replace('</Relationships>', '<Relationship Id="rId99" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/vmlDrawing" Target="../drawings/vmlDrawing1.vml"/></Relationships>'))
  const types = '[Content_Types].xml'
  zip.file(types, (await zip.file(types).async('string')).replace(/(<Types[^>]*>)/, '$1<Default Extension="vml" ContentType="application/vnd.openxmlformats-officedocument.vmlDrawing"/>'))
  mkdirSync(TMP, { recursive: true })
  const path = join(TMP, 'shapes.xlsx')
  writeFileSync(path, await zip.generateAsync({ type: 'nodebuffer' }))
  await open(page, path)
  const view = page.locator('.view[data-active="true"]')
  const shape = (text) => view.locator('.sg-shape', { hasText: text })
  await shape('Over it').waitFor()
  check('the shapes and the check box show', (await view.locator('.sg-shape').count()) === 3, String(await view.locator('.sg-shape').count()))
  check('the check box has its tick', (await shape('Agree').locator('svg.pa').count()) >= 3)
  /** Whether the middle of a shape shows, or the chart does there. */
  const onTop = (text) => shape(text).evaluate((el) => {
    const b = el.getBoundingClientRect()
    const chart = document.querySelector('.view[data-active="true"] .sg-chart')
    el.style.pointerEvents = 'auto'
    const hit = document.elementFromPoint(b.x + b.width / 2, b.y + b.height / 2)
    el.style.pointerEvents = ''
    return el.contains(hit) || !chart.contains(hit)
  })
  check('a shape before the chart is under it, and one after it over it', !(await onTop('Under it')) && (await onTop('Over it')))
  await page.screenshot({ path: join(TMP, `sheets-shapes-${process.env.ENGINE ?? 'chromium'}.png`) })

  const top = (text) => shape(text).evaluate((el) => parseFloat(el.style.top))
  const [before, control] = [await top('Over it'), await top('Agree')]
  await page.evaluate(() => window.__sheets.run({ cmd: 'shiftRows', sheet: 0, at: 0, n: 2 }))
  await page.waitForFunction(() => window.__sheets.picturesOf(0).every((p) => p.html))
  const row = await page.evaluate(() => window.__sheets.geometryOf(0).info.defaultHeight)
  check('they move with their rows', (await top('Over it')) - before === 2 * row && (await top('Agree')) - control === 2 * row, `${before} ${await top('Over it')}`)
  const painted = await page.evaluate(async () => (await window.__sheets.paintPictures(0)).map((p) => [p.view.front, JSON.stringify(p.item)]))
  check('a PDF gets them, back to front', painted.length === 3 && painted[0][1].includes('Under') && !painted[0][0] && painted[1][1].includes('Over') && painted[1][0], JSON.stringify(painted).slice(0, 300))
} finally {
  await done(browser, logs)
}
