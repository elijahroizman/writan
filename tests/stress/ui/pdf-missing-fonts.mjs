// Text in a PDF whose font isn't in the file: Cyrillic, Greek and Czech letters show once a bundled
// font has loaded, a Japanese font is asked of the computer, also when only the text says it's
// Japanese, and a PDF without such text (here with plain Helvetica on the page and in a note) loads
// nothing. The file is opened again for it in the same worker: what's being typed and searched for
// goes on, and an edit is never lost to it.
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

/** Japanese in a font that doesn't say so (Identity-H), a line of Times, and a form field without an id. */
const cmap = '/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /X def /CMapType 2 def 1 begincodespacerange <0000> <FFFF> endcodespacerange 3 beginbfchar <0001> <65E5> <0002> <672C> <0003> <8A9E> endbfchar endcmap end end'
const identity = pdf([
  '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [10 0 R] /DA (/Helv 12 Tf 0 g) >> >>',
  HEAD[1],
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /J 5 0 R /T 8 0 R >> >> /Annots [10 0 R] >>',
  stream('BT /J 30 Tf 72 700 Td <000100020003> Tj /T 30 Tf 0 -100 Td (Times stays) Tj ET'),
  '<< /Type /Font /Subtype /Type0 /BaseFont /ABCDEF+MS-Gothic /Encoding /Identity-H /ToUnicode 7 0 R /DescendantFonts [<< /Type /Font /Subtype /CIDFontType2 /BaseFont /ABCDEF+MS-Gothic /CIDToGIDMap /Identity /DW 1000 /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor 6 0 R >>] >>',
  '<< /Type /FontDescriptor /FontName /ABCDEF+MS-Gothic /Flags 4 /FontBBox [0 -200 1000 900] /ItalicAngle 0 /Ascent 859 /Descent -140 /CapHeight 700 /StemV 80 >>',
  stream(cmap),
  '<< /Type /Font /Subtype /TrueType /BaseFont /TimesNewRoman /Encoding /WinAnsiEncoding >>',
  'null',
  '<< /Type /Annot /Subtype /Widget /FT /Tx /T (Name) /Rect [72 400 272 420] /P 3 0 R /F 4 >>',
])

/** A TrueType font whose every letter of `text` is a black square. */
function squareFont(text) {
  const u16 = (...n) => Buffer.from(n.flatMap((v) => [(v >> 8) & 255, v & 255]))
  const u32 = (...n) => Buffer.concat(n.map((v) => (v = v >>> 0, u16(v >>> 16, v & 0xffff))))
  const square = Buffer.concat([u16(1, 100, 0, 900, 800, 3, 0), Buffer.from([1, 1, 1, 1]), u16(100, 0, 800, 0, 0, 800, 0, -800)])
  const groups = [...text].map((c) => c.codePointAt(0)).sort((a, b) => a - b)
  const tables = {
    cmap: Buffer.concat([u16(0, 1, 3, 10), u32(12), u16(12, 0), u32(16 + 12 * groups.length, 0, groups.length), ...groups.map((c) => u32(c, c, 1))]),
    glyf: square,
    head: Buffer.concat([u32(0x10000, 0x10000, 0, 0x5f0f3cf5), u16(0, 1000), u32(0, 0, 0, 0), u16(100, 0, 900, 800, 0, 8, 2, 1, 0)]),
    hhea: Buffer.concat([u32(0x10000), u16(800, -200, 0, 1000, 100, 100, 900, 1, 0, 0, 0, 0, 0, 0, 0, 2)]),
    hmtx: u16(1000, 0, 1000, 100),
    loca: u32(0, 0, square.length),
    maxp: Buffer.concat([u32(0x10000), u16(2, 4, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0)]),
  }
  const names = Object.keys(tables)
  let at = 12 + 16 * names.length
  const body = []
  const directory = names.map((name) => {
    const data = tables[name]
    const entry = Buffer.concat([Buffer.from(name), u32(0, at, data.length)])
    const padded = Buffer.concat([data, Buffer.alloc(-data.length & 3)])
    at += padded.length
    body.push(padded)
    return entry
  })
  return Buffer.concat([u32(0x10000), u16(names.length, 64, 2, 48), ...directory, ...body])
}

mkdirSync(TMP, { recursive: true })
const files = { other: join(TMP, 'missing-fonts.pdf'), plain: join(TMP, 'plain-fonts.pdf'), identity: join(TMP, 'identity-fonts.pdf') }
writeFileSync(files.other, other)
writeFileSync(files.plain, plain)
writeFileSync(files.identity, identity)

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
  await page.evaluate((square) => {
    window.__asked = []
    window.__fontReady = Promise.resolve()
    window.__reopened = 0
    const bridge = window.__TAURI_INTERNALS__
    const invoke = bridge.invoke
    bridge.invoke = (cmd, args, opts) => {
      if (cmd !== 'system_font') return invoke(cmd, args, opts)
      window.__asked.push(args.family)
      return Promise.resolve(args.family === 'Meiryo' ? new Uint8Array(square).buffer : new ArrayBuffer(0))
    }
    window.__workers = 0
    const Real = window.Worker
    window.Worker = class extends Real {
      constructor(url, options) {
        super(url, options)
        if (options?.name === 'pdfium') window.__workers++
        this.addEventListener('message', (e) => {
          if (e.data.result === true) window.__reopened++
        })
      }
      postMessage(message, ...rest) {
        if (message.method !== 'useFonts') return super.postMessage(message, ...rest)
        window.__fontCame = true
        void window.__fontReady.then(() => super.postMessage(message, ...rest))
      }
    }
  }, [...squareFont('日本語')])

  await open(page, files.plain)
  await page.waitForSelector('.pdf-pages canvas')
  await page.waitForTimeout(1500)
  assert.deepEqual([loaded, await asked(), await page.evaluate(() => window.__workers)], [[], [], 1], 'a plain PDF loads no fonts and opens once')

  await open(page, files.other)
  await page.waitForFunction(() => window.__reopened === 1, null, { timeout: 15000 })
  await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas')
  for (const [name, y] of [['Cyrillic', 92], ['Greek', 192], ['Czech', 292], ['Japanese', 392]]) assert.ok((await ink(y - 25, y + 5)) > 100, `${name} shows`)
  assert.ok((await asked()).includes('Yu Gothic'), 'the computer is asked for a Japanese font')
  await page.waitForTimeout(1000)
  assert.deepEqual(await page.evaluate(() => [window.__workers, window.__reopened]), [2, 1], 'the file is opened again once, in the same worker')

  // While someone types in a field, the font comes: the field, what's typed and its id stay.
  const hold = () => page.evaluate(() => void ((window.__fontCame = false), (window.__fontReady = new Promise((resolve) => (window.__letFont = resolve)))))
  const field = page.locator('.view[data-active="true"] .form-field')
  const close = () => page.evaluate(() => {
    const w = window.__workspace.useWorkspace.getState()
    return w.closeTab(w.activeId)
  })
  await hold()
  await open(page, files.identity)
  await field.click()
  await page.keyboard.type('Zo')
  await page.waitForFunction(() => window.__fontCame)
  const times = await ink(160, 205)
  assert.equal(await ink(65, 97), 0, 'the Japanese is blank without a font')
  const before = await field.getAttribute('data-annot')
  // A search asked for in the same moment is answered.
  const matches = page.evaluate(() => {
    window.__letFont()
    const engine = [...window.__pdfEngines].at(-1)
    return Promise.all(Array.from({ length: 40 }, () => engine.call('search', [3, 'stays', false])))
  })
  assert.ok((await matches).every((m) => m.length === 1), 'a search meanwhile finds its matches')
  await page.waitForFunction(() => window.__reopened === 2, null, { timeout: 15000 })
  await page.keyboard.type('ra')
  assert.ok((await ink(65, 97)) > 1000, 'Japanese in a font that doesn’t say so shows')
  assert.equal(await ink(160, 205), times, 'text in Times looks as it did')
  await page.waitForTimeout(500)
  assert.equal(await field.getAttribute('data-annot'), before, 'the field is the same one')
  assert.equal(await field.inputValue(), 'Zora')
  await field.blur()
  const values = () => page.evaluate(async () => (await [...window.__pdfEngines].at(-1).call('annotations', [3])).map((a) => a.field?.value))
  await page.waitForTimeout(500)
  assert.deepEqual(await values(), ['Zora'], 'the answer goes in')
  await page.evaluate(() => window.__workspace.useWorkspace.getState().save(window.__workspace.useWorkspace.getState().activeId))
  await close()

  // An edit made before the font comes stays, and so does its text.
  await hold()
  writeFileSync(files.identity.replace('.pdf', '-2.pdf'), identity)
  await open(page, files.identity.replace('.pdf', '-2.pdf'))
  await page.waitForFunction(() => window.__fontCame)
  await field.fill('Iva')
  await field.blur()
  await page.waitForTimeout(500)
  await page.evaluate(() => window.__letFont())
  await page.waitForTimeout(1000)
  assert.deepEqual(await values(), ['Iva'], 'an edit isn’t lost to a font')
  assert.equal(await page.evaluate(() => window.__reopened), 2, 'an edited file isn’t opened again')
  assert.deepEqual(logs.filter((l) => /pageerror|No fonts/.test(l)), [])
  console.log('Text without its font shows, and plain PDFs load nothing more.')
} finally {
  await browser.close()
}
