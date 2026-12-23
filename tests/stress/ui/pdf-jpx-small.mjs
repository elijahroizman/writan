// A JPEG 2000 picture holds itself at half its size, a quarter and so on, down to a smallest one.
// PDFium leaves it out when the drawing is too small for that: a page that's one big scan had a
// blank thumbnail, and so were small parts of it. Every drawing has room enough for it now.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, done, TMP } from './harness.mjs'

/** A picture of 640 by 640, red over blue, that only holds itself at full size. */
const JPX = [
  '/0//UQAvAAAAAAKAAAACgAAAAAAAAAAAAAACgAAAAoAAAAAAAAAAAAADBwEBBwEBBwEB/1IADAAAAAEAAAQEAAH/XAAEQED/ZAAlAAFDcmVhdGVkIGJ5IE9wZW5KUEVHIHZlcnNpb24gMi41LjT/kAAKAAAAAAtg',
  'AAH/k/258/nz9z5/Pn+58+fPnz58+fPnz+fP58/nz+fP58+fPnz58+fPnz/T0/T0/yen6en+np/E+J8T4nxPifE+J8T4n8T4n8T4n8T4n8T4n8T4nxPifE+J8T4nxPifE+J/8T4n8T4n/E+J/E+J/2J8T4nxPifE',
  '+J8T4nxPifEgFABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/',
  'vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++',
  'FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74R',
  'UFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv',
  '/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/p',
  'iWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWAR',
  'UFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWD9/E+J/E+J/wnxP4nxP/ifE+J8T4nxPifE+J8T4nxP',
  '4nxP4nxP4nxP4nxP4nxPifE+J8T4nxPifE+J8T/ifE/ifE/4nxP4nxP+J8T4nxPifE+J8T4nxPifE/ifE/ifE/ifE/ifE/ifE+J8T4nxPifE+J8T4nxP/ifE/ifE/0T4n8T4n/xPifE+J8T4nxPifE+J8T4kEVBU',
  'r/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/',
  '6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6Ylg',
  'EVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBU',
  'r/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/',
  '6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6Ylg',
  'EVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBU',
  'r/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/',
  '6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6YlgEVBUr/9/6Ylg/fxPifxPif8J8T+J8T/4nxPifE+J8T4nxPifE+J8T+J8T+J8T+J8T+J8T+J8T4nxPifE+J8T4nxPifE/4nxP',
  '4nxP+J8T+J8T/ifE09PT09PT09PT0+z59nz7Pn2fPs+fPnz58+fPnz5/efP58/58/nz+8+fPnz58+fPnz5wRUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv',
  '/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/p',
  'iWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWAR',
  'UFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv',
  '/3/piWARUFSv/3/piWARUFSv/3/piWARUFSv/3/piWAUAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv',
  '/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//',
  'f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/vhQAXK//f74UAFyv/3++FABcr/9/',
  'vhQAXK//f74UAFyv/3++FABcr/9/vv/Z',
].join('')
const picture = Buffer.from(JPX, 'base64').toString('latin1')

/** A page 600 points wide with the picture on it, `size` points wide. */
const pdf = (size) => {
  const content = `q ${size} 0 0 ${size} 0 0 cm /P Do Q 0 0.6 0 rg 0 610 600 90 re f`
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 700] /Resources << /XObject << /P 4 0 R >> >> /Contents 5 0 R >>',
    `<< /Type /XObject /Subtype /Image /Width 640 /Height 640 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /JPXDecode /Length ${picture.length} >>\nstream\n${picture}\nendstream`,
    `<< /Length ${content.length} >>\nstream\n${content}\nendstream`,
  ]
  let out = '%PDF-1.7\n'
  const at = objects.map((o, i) => {
    const from = out.length
    out += `${i + 1} 0 obj\n${o}\nendobj\n`
    return from
  })
  return `${out}xref\n0 6\n0000000000 65535 f \n${at.map((n) => `${String(n).padStart(10, '0')} 00000 n \n`).join('')}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n${out.length}\n%%EOF\n`
}
mkdirSync(TMP, { recursive: true })
const [scan, logo] = [join(TMP, 'jpx-scan.pdf'), join(TMP, 'jpx-logo.pdf')]
writeFileSync(scan, pdf(600), 'latin1')
writeFileSync(logo, pdf(20), 'latin1')

const { browser, page, logs } = await launch({ scale: 1 })
const view = page.locator('.view[data-active="true"]')
/** What a picture or canvas shows at some places (in points from the top left): r, g, b or w for white. */
const colors = (selector, places) =>
  page.evaluate(
    ([selector, places]) => {
      const el = document.querySelector(`.view[data-active="true"] ${selector}`)
      const c = document.createElement('canvas')
      c.width = el.naturalWidth ?? el.width
      c.height = el.naturalHeight ?? el.height
      const g = c.getContext('2d')
      g.drawImage(el, 0, 0)
      const k = c.width / 600
      const says = places.map(([x, y]) => {
        const [r, gr, b] = g.getImageData(Math.round(x * k), Math.round(y * k), 1, 1).data
        return r > 200 && gr > 200 && b > 200 ? 'w' : r > gr && r > b ? 'r' : b > gr ? 'b' : 'g'
      })
      return [c.width, says.join('')]
    },
    [selector, places],
  )
// The green bar, and the picture's two halves.
const PLACES = [[300, 40], [300, 200], [300, 600]]

try {
  await start(page)
  await open(page, scan)
  await view.locator('.page[data-loaded="true"]').waitFor()
  await view.locator('.thumb-page[data-ready] img').waitFor()
  assert.deepEqual(await colors('canvas.page-base', PLACES).then(([, says]) => says), 'grb', 'the page')
  assert.deepEqual(await colors('.thumb-page img', PLACES), [150, 'grb'], 'its thumbnail, as wide as others')

  // The whole page at any size, a part of it, and what text recognition reads.
  const drawn = await page.evaluate(async () => {
    const engine = [...window.__pdfEngines].at(-1)
    const { activeId } = window.__workspace.useWorkspace.getState()
    const bytes = await window.__workspace.getEditor(activeId).getBytes()
    const { pages } = await engine.call('open', [bytes.slice().buffer, ''])
    const out = []
    const [key, dark] = [pages[0].key, { page: [20, 20, 20], ink: [230, 230, 230] }]
    for (const [width, rect] of [[20, null], [100, null], [150, null], [299, null], [400, null], [1500, null], [600, { x: 200, y: 200, w: 60, h: 40 }], [1200, { x: 200, y: 200, w: 60, h: 40 }]]) {
      const scale = width / 600
      const want = Math.round((rect?.w ?? 600) * scale)
      for (const colors of [null, dark]) {
        const d = await engine.call('render', [key, scale, rect, colors])
        const c = new OffscreenCanvas(d.width, d.height).getContext('2d')
        for (const band of d.bands) c.drawImage(band.image, 0, band.y)
        const at = (x, y) => [...c.getImageData(Math.round(d.width * x), Math.round(d.height * y), 1, 1).data]
        // Red across the whole width, so no row is out of place either.
        out.push([d.width === want, [0.05, 0.5, 0.95].every((x) => { const [r, g, b] = at(x, rect ? 0.5 : 0.3); return r > 150 && g < 100 && b < 100 })])
      }
      const gray = await engine.call('renderGrayscale', [key, scale, rect])
      const px = new Uint8Array(gray.data)
      const row = Math.round(gray.height * (rect ? 0.5 : 0.3)) * gray.width
      out.push([gray.width === want, [0.05, 0.5, 0.95].every((x) => px[row + Math.round(gray.width * x)] < 130)])
    }
    return out
  })
  assert.deepEqual(drawn, drawn.map(() => [true, true]))

  // And a small one on the page.
  await open(page, logo)
  await view.locator('.thumb-page[data-ready] img').waitFor()
  assert.deepEqual(await colors('.thumb-page img', [[300, 40], [10, 685], [10, 695], [300, 600]]), [150, 'grbw'])
  console.log('Pages with JPEG 2000 pictures show at any size.')
} finally {
  await done(browser, logs)
}
