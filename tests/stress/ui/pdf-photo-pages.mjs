// A PDF page that is one JPEG photo is drawn with the web view's own JPEG decoder rather than
// PDFium's. It must look as PDFium draws it: filling a page whose size isn't whole points, offset
// and turned, and drawn by PDFium when the picture's dictionary or the page says something the
// web view's decoder doesn't know (a soft mask, a colour-key mask, a decode array or parameters,
// a hidden layer), so a hidden or masked photo stays hidden.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, check, done, TMP } from './harness.mjs'

const W = 600
const H = 800
const DARK = 40

/** A PDF with one page drawing the JPEG over its media box. */
function pdf(jpeg, { image = '', content, box = [0, 0, 450, 600], page = '', catalog = '' } = {}) {
  const [x0, y0, x1, y1] = box
  const draw = content ?? `q ${x1 - x0} 0 0 ${y1 - y0} ${x0} ${y0} cm /Im0 Do Q`
  const parts = [
    `<< /Type /Catalog /Pages 2 0 R ${catalog}>>`,
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    `<< /Type /Page /Parent 2 0 R /MediaBox [${box.join(' ')}] ${page}/Resources << /XObject << /Im0 4 0 R >> /Properties << /L1 6 0 R >> >> /Contents 5 0 R >>`,
    [`<< /Type /XObject /Subtype /Image /Width ${W} /Height ${H} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode ${image} /Length ${jpeg.length} >>\nstream\n`, jpeg, '\nendstream'],
    `<< /Length ${draw.length} >>\nstream\n${draw}\nendstream`,
    '<< /Type /OCG /Name (Hidden) >>',
    `<< /Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 4 >>\nstream\n\0\0\0\0\nendstream`,
  ]
  const chunks = [Buffer.from('%PDF-1.7\n')]
  let length = chunks[0].length
  const offsets = parts.map((part, i) => {
    const at = length
    for (const piece of [`${i + 1} 0 obj\n`, ...[part].flat(), '\nendobj\n']) {
      const b = Buffer.isBuffer(piece) ? piece : Buffer.from(piece, 'latin1')
      chunks.push(b)
      length += b.length
    }
    return at
  })
  chunks.push(
    Buffer.from(
      `xref\n0 ${parts.length + 1}\n0000000000 65535 f \n${offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('')}` +
        `trailer\n<< /Size ${parts.length + 1} /Root 1 0 R >>\nstartxref\n${length}\n%%EOF\n`,
      'latin1',
    ),
  )
  return Buffer.concat(chunks)
}

const hidden = '/OCProperties << /OCGs [6 0 R] /D << /OFF [6 0 R] >> >> '

const { browser, page, logs } = await launch({ viewport: { width: 1200, height: 1000 } })
try {
  await start(page)
  // A dark photo with lighter specks, so its JPEG isn't the same few bytes over and over.
  const jpeg = Buffer.from(
    await page.evaluate(
      async ([w, h, dark]) => {
        const c = document.createElement('canvas')
        c.width = w
        c.height = h
        const g = c.getContext('2d')
        g.fillStyle = `rgb(${dark},${dark},${dark})`
        g.fillRect(0, 0, w, h)
        g.fillStyle = `rgb(${dark + 20},${dark + 20},${dark + 20})`
        for (let i = 0; i < 600; i++) g.fillRect((i * 37) % w, (i * 91) % h, 2, 2)
        const blob = await new Promise((r) => c.toBlob(r, 'image/jpeg', 0.9))
        return [...new Uint8Array(await blob.arrayBuffer())]
      },
      [W, H, DARK],
    ),
  )

  /** The page's drawing: the mean grey of a 9-pixel square around (fx, fy), fractions across and down. */
  const drawn = async (name, options) => {
    const file = join(TMP, `photo-${name}.pdf`)
    writeFileSync(file, pdf(jpeg, options))
    await open(page, file)
    const canvas = '.view[data-active="true"] .page[data-page-number="1"][data-loaded="true"] canvas.page-base'
    await page.waitForSelector(canvas, { timeout: 20000 })
    return (fx, fy) =>
      page.evaluate(
        ([sel, fx, fy]) => {
          const c = document.querySelector(sel)
          const x = Math.min(c.width - 9, Math.max(0, Math.round(fx * (c.width - 1)) - 4))
          const y = Math.min(c.height - 9, Math.max(0, Math.round(fy * (c.height - 1)) - 4))
          const d = c.getContext('2d').getImageData(x, y, 9, 9).data
          let sum = 0
          for (let i = 0; i < d.length; i += 4) sum += (d[i] + d[i + 1] + d[i + 2]) / 3
          return Math.round(sum / (d.length / 4))
        },
        [canvas, fx, fy],
      )
  }
  const dark = (v) => v < DARK + 12
  const white = (v) => v > 245

  const plain = await drawn('plain')
  check('a photo page is drawn', dark(await plain(0.5, 0.5)), String(await plain(0.5, 0.5)))

  // A page whose size isn't whole points, its media box away from 0, 0: the photo reaches every edge.
  for (const [name, extra] of [
    ['fractional', ''],
    ['fractional, turned', '/Rotate 90 '],
  ]) {
    const at = await drawn(name.replace(/\W+/g, '-'), { box: [10.3, 20.7, 623.2, 812.9], page: extra })
    const edges = await Promise.all([at(0, 0.5), at(1, 0.5), at(0.5, 0), at(0.5, 1)])
    check(`${name}: the photo fills the page to every edge`, edges.every(dark), edges.join(', '))
  }

  // As PDFium draws them: hidden, masked out, inverted.
  const cases = [
    ['soft mask', { image: '/SMask 7 0 R' }, white],
    ['colour-key mask', { image: '/Mask [0 255 0 255 0 255]' }, white],
    ['picture in a hidden layer', { image: '/OC 6 0 R', catalog: hidden }, white],
    ['page content in a hidden layer', { content: '/OC /L1 BDC q 450 0 0 600 0 0 cm /Im0 Do Q EMC', catalog: hidden }, white],
    ['decode array', { image: '/Decode [1 0 1 0 1 0]' }, (v) => v > 255 - DARK - 30],
  ]
  for (const [name, options, expected] of cases) {
    const at = await drawn(name.replace(/\W+/g, '-'), options)
    const v = await at(0.5, 0.5)
    check(`${name}: drawn as PDFium draws it`, expected(v), String(v))
  }
} finally {
  await done(browser, logs)
}
