// Text in a PDF whose font isn't in the file: Cyrillic, Greek and Czech letters show once a bundled
// font has loaded, a Japanese font is asked of the computer, and a PDF without such text (here
// with plain Helvetica on the page and in a note) loads nothing and isn't reopened.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, TMP } from './harness.mjs'

function pdf(objects) {
  let out = '%PDF-1.7\n'
  const offsets = objects.map((o, i) => {
    const at = out.length
    out += `${i + 1} 0 obj\n${o}\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('')}`
  return Buffer.from(`${out}trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`, 'latin1')
}
const stream = (s, dict = '') => `<< ${dict} /Length ${s.length} >>\nstream\n${s}\nendstream`
const HEAD = ['<< /Type /Catalog /Pages 2 0 R >>', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>']
const font = (base, names) =>
  `<< /Type /Font /Subtype /TrueType /BaseFont /${base} /FirstChar 65 /LastChar 69 /Widths [700 700 700 700 700] /FontDescriptor 9 0 R /Encoding << /Type /Encoding /BaseEncoding /WinAnsiEncoding /Differences [65 ${names}] >> >>`
const other = pdf([
  ...HEAD,
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /C 5 0 R /G 6 0 R /L 7 0 R /J 8 0 R >> >> >>',
  stream('BT /C 30 Tf 72 700 Td (ABCDE) Tj /G 30 Tf 0 -100 Td (ABCDE) Tj /L 30 Tf 0 -100 Td (ABCDE) Tj /J 30 Tf 0 -100 Td <93FA967B8CEA> Tj ET'),
  font('Arial', '/afii10017 /afii10018 /afii10019 /afii10020 /afii10021'),
  font('Arial', '/Alpha /Beta /Gamma /Delta /Omega'),
  font('Arial', '/ccaron /ccaron /ccaron /ccaron /ccaron'),
  '<< /Type /Font /Subtype /Type0 /BaseFont /HeiseiMin-W3 /Encoding /90ms-RKSJ-H /DescendantFonts [<< /Type /Font /Subtype /CIDFontType0 /BaseFont /HeiseiMin-W3 /CIDSystemInfo << /Registry (Adobe) /Ordering (Japan1) /Supplement 2 >> /FontDescriptor 10 0 R >>] >>',
  '<< /Type /FontDescriptor /FontName /Arial /Flags 32 /FontBBox [-600 -300 2000 1000] /ItalicAngle 0 /Ascent 905 /Descent -212 /CapHeight 716 /StemV 80 >>',
  '<< /Type /FontDescriptor /FontName /HeiseiMin-W3 /Flags 6 /FontBBox [-123 -257 1001 910] /ItalicAngle 0 /Ascent 723 /Descent -241 /CapHeight 709 /StemV 69 >>',
])
const plain = pdf([
  ...HEAD,
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F 5 0 R >> >> /Annots [6 0 R] >>',
  stream('BT /F 30 Tf 72 700 Td (Plain caf\\351) Tj ET'),
  '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>',
  '<< /Type /Annot /Subtype /FreeText /Rect [72 500 300 540] /DA (/F 20 Tf 0 g) /Contents (A note) /F 4 /AP << /N 7 0 R >> >>',
  stream('BT /F 20 Tf 5 10 Td (A note) Tj ET', '/Type /XObject /Subtype /Form /BBox [0 0 228 40] /Resources << /Font << /F 5 0 R >> >>'),
])

mkdirSync(TMP, { recursive: true })
const files = { other: join(TMP, 'missing-fonts.pdf'), plain: join(TMP, 'plain-fonts.pdf') }
writeFileSync(files.other, other)
writeFileSync(files.plain, plain)

const { browser, page, logs } = await launch({ scale: 1, viewport: { width: 1400, height: 1000 } })
/** Dark pixels on page 1 (object 3) between two heights, right of the margin, as the engine draws it. */
const ink = (top, bottom) =>
  page.evaluate(async ([y, h]) => {
    const bitmap = await [...window.__pdfEngines].at(-1).call('render', [3, 1, { x: 60, y, w: 300, h }])
    const canvas = new OffscreenCanvas(bitmap.width, bitmap.height)
    const c = canvas.getContext('2d')
    for (const band of bitmap.bands) c.drawImage(band.image, 0, band.y)
    const d = c.getImageData(0, 0, bitmap.width, bitmap.height).data
    let dark = 0
    for (let i = 0; i < d.length; i += 4) if (d[i] < 128) dark++
    return dark
  }, [top, bottom - top])

try {
  await start(page)
  const loaded = []
  page.on('request', (r) => /Liberation|office_pdf|missingFonts/.test(r.url()) && loaded.push(r.url()))
  const asked = () => page.evaluate(() => window.__asked)
  await page.evaluate(() => {
    window.__asked = []
    const bridge = window.__TAURI_INTERNALS__
    const invoke = bridge.invoke
    bridge.invoke = (cmd, args, opts) => (cmd === 'system_font' && window.__asked.push(args.family), invoke(cmd, args, opts))
    window.__workers = 0
    const Real = window.Worker
    window.Worker = class extends Real {
      constructor(url, options) {
        super(url, options)
        if (options?.name === 'pdfium') window.__workers++
      }
    }
  })

  await open(page, files.plain)
  await page.waitForSelector('.pdf-pages canvas')
  await page.waitForTimeout(1500)
  assert.deepEqual([loaded, await asked(), await page.evaluate(() => window.__workers)], [[], [], 1], 'a plain PDF loads no fonts and opens once')

  await open(page, files.other)
  await page.waitForFunction(() => window.__workers === 3, null, { timeout: 15000 })
  await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas')
  for (const [name, y] of [['Cyrillic', 92], ['Greek', 192], ['Czech', 292]]) assert.ok((await ink(y - 25, y + 5)) > 100, `${name} shows`)
  assert.ok((await asked()).includes('Yu Gothic'), 'the computer is asked for a Japanese font')
  await page.waitForTimeout(1000)
  assert.equal(await page.evaluate(() => window.__workers), 3, 'the file is reopened once')
  assert.deepEqual(logs.filter((l) => /pageerror|No fonts/.test(l)), [])
  console.log('Text without its font shows, and plain PDFs load nothing more.')
} finally {
  await browser.close()
}
