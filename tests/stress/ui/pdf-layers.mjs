// Layers switched on screen are what a flattened copy and a Word copy have too: text in a layer, in a
// form that's in one, in a combination of layers, and a mark in one. The PDF itself keeps its own.
// Its small objects are packed, so its layers are found after it opens, and again after its tab slept.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { deflateSync } from 'node:zlib'
import JSZip from 'jszip'
import { launch, start, open, done, TMP } from './harness.mjs'

const stream = (dict, data) => `<< ${dict} /Length ${data.length} >>\nstream\n${data}\nendstream`
const say = (y, text) => `BT /F1 18 Tf 72 ${y} Td (${text}) Tj ET`
const objects = [
  '<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [6 0 R 7 0 R] /D << /OFF [7 0 R] /Order [6 0 R 7 0 R] >> >> >>',
  '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Annots [8 0 R] /Resources << /Font << /F1 5 0 R >> /XObject << /X 9 0 R >> /Properties << /A 6 0 R /B 7 0 R /M << /Type /OCMD /OCGs [6 0 R 7 0 R] /P /AllOn >> >> >> >>',
  stream('', `${say(700, 'Always there')}\n/OC /A BDC ${say(660, 'Walls text')} EMC\n/OC /B BDC ${say(620, 'Wiring text')} EMC\n/OC /M BDC ${say(580, 'Both text')} EMC\n/X Do`),
  '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
  '<< /Type /OCG /Name (Walls) >>',
  '<< /Type /OCG /Name (Wiring) >>',
  '<< /Type /Annot /Subtype /Square /Rect [300 300 400 400] /F 4 /P 3 0 R /NM (s) /OC 7 0 R /IC [1 0 0] /C [1 0 0] /AP << /N 10 0 R >> >>',
  stream('/Type /XObject /Subtype /Form /BBox [0 0 612 792] /OC 7 0 R /Resources << /Font << /F1 5 0 R >> >>', say(540, 'Form text')),
  stream('/Type /XObject /Subtype /Form /BBox [0 0 100 100]', '1 0 0 rg 0 0 100 100 re f'),
]
let pdf = '%PDF-1.7\n'
const rows = [[0, 0, 0]]
const add = (num, text) => {
  rows[num] = [1, pdf.length, 0]
  pdf += `${num} 0 obj\n${text}\nendobj\n`
}
const small = objects.flatMap((o, i) => (o.includes('stream\n') ? [] : [[i + 1, o]]))
objects.forEach((o, i) => o.includes('stream\n') && add(i + 1, o))
let head = ''
let body = ''
small.forEach(([num, text], i) => {
  rows[num] = [2, objects.length + 1, i]
  head += `${num} ${body.length} `
  body += `${text} `
})
const packed = Buffer.from(deflateSync(Buffer.from(head + body))).toString('latin1')
add(objects.length + 1, stream(`/Type /ObjStm /N ${small.length} /First ${head.length} /Filter /FlateDecode`, packed))
const xref = pdf.length
rows.push([1, xref, 0])
pdf += `${rows.length - 1} 0 obj\n${stream(`/Type /XRef /Size ${rows.length} /W [1 4 1] /Root 1 0 R`, String.fromCharCode(...rows.flatMap(([k, n, i]) => [k, n >> 24, (n >> 16) & 255, (n >> 8) & 255, n & 255, i])))}\nendobj\nstartxref\n${xref}\n%%EOF\n`
mkdirSync(TMP, { recursive: true })
const file = join(TMP, 'layers.pdf')
writeFileSync(file, pdf, 'latin1')

const { browser, page, logs } = await launch({ scale: 1 })
const view = page.locator('.view[data-active="true"]')
/** Whether the red mark shows on the page, once it's `want`. */
const mark = async (want, why) => {
  const read = () =>
    page.evaluate(() => {
      const c = document.querySelector('.view[data-active="true"] .page[data-page-number="1"] canvas.page-base')
      const d = c.getContext('2d').getImageData(Math.round((350 * c.width) / 612), Math.round((442 * c.width) / 612), 1, 1).data
      return d[0] > 200 && d[1] < 99
    })
  let now
  for (let tries = 0; tries < 50 && (now = await read()) !== want; tries++) await page.waitForTimeout(100)
  assert.equal(now, want, why)
}
/** The text of the Word copy the PDF makes: the lines that are in it, each `times` times. */
const word = async (times = 1) => {
  const bytes = await page.evaluate(async () => {
    const { convert } = await window.__loadPdfOcrTestApi()
    const tab = window.__workspace.useWorkspace.getState().tabs.find((t) => t.kind === 'pdf')
    return Array.from((await convert.convertTab(tab, 'docx')).bytes)
  })
  const xml = await (await JSZip.loadAsync(Buffer.from(bytes))).file('word/document.xml').async('string')
  return ['Always there', 'Walls text', 'Wiring text', 'Both text', 'Form text'].filter((t) => {
    const found = xml.replace(/<[^>]*>/g, '').split(t).length - 1
    if (found) assert.equal(found, times, t)
    return found
  })
}
/** What a flattened copy shows: its layers, its text, and whether the mark is on the page. */
const flattened = async () => {
  await page.evaluate(() => {
    window.__fake.savePath = '/tmp/flat.pdf'
    window.__fake.files.delete('/tmp/flat.pdf')
  })
  await view.getByRole('button', { name: /Save flattened copy/ }).click()
  await page.waitForFunction(() => window.__fake.files.has('/tmp/flat.pdf'))
  return page.evaluate(async () => {
    const { PdfEngine } = await window.__loadPdfOcrTestApi()
    const engine = await PdfEngine.create()
    try {
      const { pages } = await engine.call('open', [window.__fake.files.get('/tmp/flat.pdf').slice().buffer, ''])
      const bitmap = await engine.call('render', [pages[0].key, 1, null])
      const c = new OffscreenCanvas(bitmap.width, bitmap.height).getContext('2d')
      for (const band of bitmap.bands) c.drawImage(band.image, 0, band.y)
      const dark = (y) => c.getImageData(72, y - 14, 120, 16).data.some((v, i) => i % 4 === 0 && v < 99)
      return {
        layers: (await engine.call('layers', [])).map((l) => [l.name, l.shown]),
        lines: [700, 660, 620, 580, 540].map((y) => dark(792 - y)),
        mark: c.getImageData(350, 442, 1, 1).data[1] < 99,
        annotations: (await engine.call('annotations', [pages[0].key])).length,
      }
    } finally {
      engine.destroy()
    }
  })
}

try {
  await start(page)
  await open(page, file)
  await view.locator('.page[data-page-number="1"][data-loaded="true"]').waitFor()
  await mark(false, 'a mark in a layer the file hides doesn’t show')
  assert.deepEqual(await word(), ['Always there', 'Walls text'], 'the Word copy as the file opens')
  assert.deepEqual(await flattened(), { layers: [['Walls', true], ['Wiring', false]], lines: [true, true, false, false, false], mark: false, annotations: 0 })

  await view.getByRole('button', { name: 'Layers' }).click()
  await view.getByRole('switch', { name: 'Show Wiring' }).click()
  await mark(true, 'the mark shows with its layer')
  assert.deepEqual(await word(), ['Always there', 'Walls text', 'Wiring text', 'Both text', 'Form text'], 'the Word copy with both layers')
  await view.getByRole('switch', { name: 'Show Walls' }).click()
  await page.waitForFunction(() => !document.querySelector('[role="switch"][aria-label="Show Walls"]').matches('[aria-checked="true"]'))
  assert.deepEqual(await word(), ['Always there', 'Wiring text', 'Form text'], 'the Word copy with the other layer')
  assert.deepEqual(await flattened(), { layers: [['Walls', false], ['Wiring', true]], lines: [true, false, true, false, true], mark: true, annotations: 0 })

  // The PDF has nothing to save, and its layers are its own.
  const own = await page.evaluate(async () => (await [...window.__pdfEngines].at(-1).call('layers', [])).map((l) => l.shown))
  assert.deepEqual(own, [true, false])
  assert.equal(await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs[0].dirty), false)

  // A tab in the background for a while stops its engine. Shown again, it still knows its layers.
  await view.getByRole('switch', { name: 'Show Wiring' }).click()
  await mark(false, 'the mark goes with its layer')
  await view.getByRole('switch', { name: 'Show Walls' }).click()
  await page.clock.install()
  await page.evaluate(() => window.__workspace.useWorkspace.getState().openUnsaved(new TextEncoder().encode('hi'), 'other.txt'))
  await page.waitForFunction(() => document.querySelector('.view[data-active="true"] .pdf-container') === null)
  await page.clock.runFor(31_000)
  await page.waitForFunction(() => !document.querySelector('.pdf-container canvas.page-base'))
  await page.evaluate(() => window.__workspace.useWorkspace.setState({ activeId: window.__workspace.useWorkspace.getState().tabs[0].id }))
  for (let i = 0; i < 20; i++) await page.clock.runFor(200)
  await view.locator('.page[data-page-number="1"][data-loaded="true"]').waitFor()
  await page.clock.resume()
  await mark(false, 'the hidden mark is still hidden after the tab slept')
  await view.getByRole('button', { name: 'Layers' }).waitFor()

  // A copied page has the same layers.
  await view.getByRole('button', { name: 'Duplicate', exact: true }).click()
  await view.locator('.canvas-bar').getByText('/ 2', { exact: true }).waitFor()
  assert.deepEqual(await word(2), ['Always there', 'Walls text'], 'the Word copy with the page twice')
  await view.getByRole('switch', { name: 'Show Wiring' }).click()
  await mark(true, 'a switch after the page was copied')
  assert.deepEqual(await word(2), ['Always there', 'Walls text', 'Wiring text', 'Both text', 'Form text'], 'and with both layers')
  console.log('Flattened and Word copies have the layers as they are on screen.')
} finally {
  await done(browser, logs)
}
