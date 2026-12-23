// Text in a PDF whose font isn't in the file: Cyrillic, Greek and Czech letters, and Japanese, also
// when only the text says it's Japanese, show the first time a page is drawn. The fonts are found
// before the file opens, so it's opened once and never again while someone works in it. A PDF
// without such text (here with plain Helvetica on the page and in a note) loads nothing, and one
// whose fonts can't be had still opens.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, dialogText, TMP } from './harness.mjs'
import { classic, encryption, packed } from '../../repo/pdf-build.mjs'
import * as crypt from '../../../src/editors/pdf/engine/crypt.ts'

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
const identityPdf = (japanese) => pdf([
  '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [10 0 R] /DA (/Helv 12 Tf 0 g) >> >>',
  HEAD[1],
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /J 5 0 R /T 8 0 R >> >> /Annots [10 0 R] >>',
  stream(`BT ${japanese ? '/J 30 Tf 72 700 Td <000100020003> Tj /T 30 Tf 0 -100 Td' : '/T 30 Tf 72 600 Td'} (Times stays) Tj ET`),
  '<< /Type /Font /Subtype /Type0 /BaseFont /ABCDEF+MS-Gothic /Encoding /Identity-H /ToUnicode 7 0 R /DescendantFonts [<< /Type /Font /Subtype /CIDFontType2 /BaseFont /ABCDEF+MS-Gothic /CIDToGIDMap /Identity /DW 1000 /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor 6 0 R >>] >>',
  '<< /Type /FontDescriptor /FontName /ABCDEF+MS-Gothic /Flags 4 /FontBBox [0 -200 1000 900] /ItalicAngle 0 /Ascent 859 /Descent -140 /CapHeight 700 /StemV 80 >>',
  stream(cmap),
  '<< /Type /Font /Subtype /TrueType /BaseFont /TimesNewRoman /Encoding /WinAnsiEncoding >>',
  'null',
  '<< /Type /Annot /Subtype /Widget /FT /Tx /T (Name) /Rect [72 400 272 420] /P 3 0 R /F 4 >>',
])
const identity = identityPdf(true)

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

/** "سلام محمد" as a browser or Word writes it when it leaves the font out: a code for each letter's shape, from left to right, that all stand for the plain letter. */
const shapes = [[1, 'د'], [2, 'م'], [3, 'ح'], [8, 'م'], [9, ' '], [4, 'م'], [5, 'ا'], [6, 'ل'], [7, 'س']]
const code = (n) => n.toString(16).padStart(4, '0')
const arabic = [
  '<< /Type /Catalog /Pages 2 0 R >>',
  '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /A 5 0 R /N 7 0 R >> >> >>',
  stream(`/Span << /ActualText <FEFF0633> >> BDC BT /A 30 Tf 72 700 Td <${shapes.map(([n]) => code(n)).join('')}> Tj /N 30 Tf 0 -100 Td (ABCD) Tj 0 -100 Td (EFG) Tj 0 -100 Td (1) Tj 40 0 Td (2) Tj 40 0 Td (\\225) Tj ET EMC`),
  '<< /Type /Font /Subtype /Type0 /BaseFont /ArialMT /Encoding /Identity-H /ToUnicode 6 0 R /DescendantFonts [<< /Type /Font /Subtype /CIDFontType2 /BaseFont /ArialMT /CIDToGIDMap /Identity /DW 600 /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor 8 0 R >>] >>',
  stream(`1 begincodespacerange <0000> <FFFF> endcodespacerange 9 beginbfchar ${shapes.map(([n, c]) => `<${code(n)}> <${code(c.charCodeAt(0))}>`).join(' ')} endbfchar`),
  // "سلام" again, in a simple font that names its glyphs. It names digits too, and leaves the rest to its encoding.
  '<< /Type /Font /Subtype /TrueType /BaseFont /Arial /FirstChar 65 /LastChar 71 /Widths [600 600 600 600 600 600 600] /FontDescriptor 8 0 R /Encoding << /BaseEncoding /WinAnsiEncoding /Differences [65 /afii57445 /afii57415 /afii57444 /afii57427 /zero /one /two] >> >>',
  '<< /Type /FontDescriptor /FontName /Arial /Flags 32 /FontBBox [-600 -300 2000 1000] /ItalicAngle 0 /Ascent 905 /Descent -212 /CapHeight 716 /StemV 80 >>',
]
const [whole, inStreams] = [classic(arabic).toString('latin1'), packed(arabic).toString('latin1')]
const arabicFiles = {
  plain: whole,
  encrypted: packed(arabic, { encrypt: encryption(crypt) }).toString('latin1'),
  // PDFium looks past it for the end of the file.
  'encrypted, with more after its end': `${packed(arabic, { encrypt: encryption(crypt) }).toString('latin1')}\n<!-- added by a web server -->\n`,
  'cut off': whole.slice(0, whole.lastIndexOf('xref\n0 ')),
  damaged: inStreams.replace(/startxref\n\d+/, 'startxref\n7'),
}

mkdirSync(TMP, { recursive: true })
const files = { other: join(TMP, 'missing-fonts.pdf'), plain: join(TMP, 'plain-fonts.pdf'), identity: join(TMP, 'identity-fonts.pdf'), times: join(TMP, 'times-only.pdf') }
writeFileSync(files.other, other)
writeFileSync(files.plain, plain)
writeFileSync(files.identity, identity)
writeFileSync(files.times, identityPdf(false))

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
/** How many separate pieces the ink between two heights is in, from left to right: joined letters are one. */
const pieces = (top, bottom) =>
  page.evaluate(async ([y, h]) => {
    const bitmap = await [...window.__pdfEngines].at(-1).call('render', [3, 2, { x: 60, y, w: 300, h }])
    const canvas = new OffscreenCanvas(bitmap.width, bitmap.height)
    const c = canvas.getContext('2d')
    for (const band of bitmap.bands) c.drawImage(band.image, 0, band.y)
    const d = c.getImageData(0, 0, bitmap.width, bitmap.height).data
    const inked = Array.from({ length: bitmap.width }, (_, x) => Array.from({ length: bitmap.height }, (_, y) => d[4 * (y * bitmap.width + x)] < 160).some(Boolean))
    return inked.filter((on, x) => on && !inked[x - 1]).length
  }, [top, bottom - top])
const close = () =>
  page.evaluate(async () => {
    const w = window.__workspace.useWorkspace.getState()
    await w.closeTab(w.activeId)
  })

/** Closes the message that a file was cut off or repaired, which is all there is to say. */
const incomplete = async () => {
  await page.waitForFunction(() => document.querySelector('[role=dialog], [role=alertdialog]'))
  assert.match(await dialogText(page), /was (cut off|repaired)/)
  await page.getByRole('button', { name: 'OK' }).click()
}

try {
  await start(page)
  const loaded = []
  page.on('request', (r) => /Liberation|office_pdf|missingFonts/.test(r.url()) && loaded.push(r.url()))
  const asked = () => page.evaluate(() => window.__asked)
  await page.evaluate((square) => {
    window.__asked = []
    const bridge = window.__TAURI_INTERNALS__
    const invoke = bridge.invoke
    bridge.invoke = (cmd, args, opts) => {
      if (cmd !== 'system_font') return invoke(cmd, args, opts)
      window.__asked.push(args.family)
      // For Korean, as on a Linux system whose only such font is Noto Sans CJK: it has CFF outlines, so it comes only when those are allowed.
      const has = args.family === 'Meiryo' || (args.family === 'Noto Sans CJK KR' && args.cff)
      return Promise.resolve(has ? new Uint8Array(square).buffer : new ArrayBuffer(0))
    }
    // What each PDF worker is asked to do, and the fonts it asks for. Their answer can be held back,
    // or have no fonts.
    window.__methods = []
    window.__asks = 0
    window.__fontReady = Promise.resolve()
    window.__noFonts = false
    const Real = window.Worker
    window.Worker = class extends Real {
      constructor(url, options) {
        super(url, options)
        if (options?.name !== 'pdfium') return
        this.addEventListener('message', (e) => {
          if (e.data.ask) window.__asks++
        })
      }
      postMessage(message, ...rest) {
        if (message?.method) window.__methods.push(message.method)
        if (!message || !('answer' in message)) return super.postMessage(message, ...rest)
        window.__answering = true
        void window.__fontReady.then(() => super.postMessage(window.__noFonts ? { ...message, fonts: [] } : message, ...rest))
      }
    }
  }, [...squareFont('日本語한글')])
  const opens = () => page.evaluate(() => window.__methods.filter((m) => m === 'open').length)

  await open(page, files.plain)
  await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas')
  await page.waitForTimeout(1000)
  assert.deepEqual([loaded, await asked(), await page.evaluate(() => window.__asks), await opens()], [[], [], 0, 1], 'a plain PDF loads no fonts and opens once')
  await close()

  // The first drawing has every letter: the fonts came before the page was read.
  await open(page, files.other)
  await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas')
  for (const [name, y] of [['Cyrillic', 92], ['Greek', 192], ['Czech', 292], ['Japanese', 392]]) assert.ok((await ink(y - 25, y + 5)) > 100, `${name} shows`)
  assert.ok((await asked()).includes('Yu Gothic'), 'the computer is asked for a Japanese font')
  assert.ok(loaded.some((u) => /Liberation/.test(u)), 'the bundled font is loaded for Cyrillic, Greek and Czech')
  assert.ok(!loaded.some((u) => /office_pdf/.test(u)), 'without starting the PDF exporter, which would slow opening')
  await page.waitForTimeout(500)
  assert.deepEqual(await page.evaluate(() => [window.__asks, window.__methods.filter((m) => m === 'open').length]), [1, 2], 'the fonts are asked for once, and the file opened once')
  await close()

  // Cut off before its end, which a repair puts back, it still gets its fonts.
  const cut = files.other.replace('.pdf', '-cut.pdf')
  writeFileSync(cut, other.subarray(0, other.lastIndexOf('xref\n0 ')))
  await open(page, cut)
  await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas')
  assert.ok((await ink(67, 97)) > 100, 'Cyrillic shows in a file cut off before its end')
  await incomplete()
  await close()

  // Japanese in a font that doesn't say so. Times keeps the look it has without any of this.
  await open(page, files.times)
  await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas')
  const times = await ink(160, 205)
  await close()
  await open(page, files.identity)
  await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas')
  assert.ok((await ink(65, 97)) > 1000, 'Japanese in a font that doesn’t say so shows')
  assert.ok(times > 100, `the Times line is drawn (${times})`)
  assert.equal(await ink(160, 205), times, 'text in Times looks as it does without the other font')
  // Typed Korean shows too, though the only font for it is one with CFF outlines.
  const field = page.locator('.view[data-active="true"] .form-field')
  await field.fill('한글')
  await field.blur()
  for (let i = 0; (await ink(372, 392)) < 80; i++) {
    assert.ok(i < 40, 'typed Korean shows in the only font there is for it')
    await page.waitForTimeout(100)
  }
  assert.equal(await dialogText(page), null, 'so there’s nothing to say about a font')
  await page.evaluate(async () => {
    const w = window.__workspace.useWorkspace.getState()
    await w.save(w.activeId)
  })
  // The fonts stay in the worker, which goes with the file.
  await close()
  await page.waitForFunction(() => window.__pdfEngines.size === 0)

  // Arabic, with each letter joined to the ones it touches: "محمد" is one piece, "سلا" another and "م" a
  // third. The same when the file is encrypted with its fonts packed, or has
  // lost its trailer, or the way to it.
  for (const [name, bytes] of Object.entries(arabicFiles)) {
    const file = join(TMP, `arabic-${name.replace(/\W+/g, '-')}.pdf`)
    writeFileSync(file, bytes, 'latin1')
    await open(page, file)
    await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas')
    assert.equal(await pieces(65, 110), 3, `${name}: Arabic is joined`)
    assert.equal(await pieces(165, 210), 2, `${name}: and so is Arabic in a simple font`)
    assert.equal(await pieces(265, 310), 3, `${name}: digits the font names show`)
    assert.equal(await pieces(365, 410), 3, `${name}: and so do those its encoding has`)
    // The font is for showing it: a save doesn't put it in the file.
    const saved = Buffer.from(await page.evaluate(async () => [...new Uint8Array(await [...window.__pdfEngines].at(-1).call('save', []))])).toString('latin1')
    assert.ok(!saved.includes('FontFile'), `${name}: a save leaves the fonts as they were`)
    if (name === 'cut off' || name === 'damaged') await incomplete()
    assert.equal(await dialogText(page), null, `${name}: nothing to tell`)
    await close()
  }

  // A file waits to open while its fonts load. Closing it meanwhile just closes it.
  await page.evaluate(() => void ((window.__answering = false), (window.__fontReady = new Promise((resolve) => (window.__letFont = resolve)))))
  writeFileSync(files.identity.replace('.pdf', '-2.pdf'), identity)
  await open(page, files.identity.replace('.pdf', '-2.pdf'))
  await page.waitForFunction(() => window.__answering)
  await page.waitForTimeout(300)
  assert.equal(await page.locator('.view[data-active="true"] .page[data-loaded="true"] canvas').count(), 0, 'nothing is drawn before the fonts are there')
  await close()
  await page.waitForFunction(() => window.__pdfEngines.size === 0)
  await page.evaluate(() => window.__letFont())

  // Fonts that can't be had: the file opens without them.
  await page.evaluate(() => void ((window.__fontReady = Promise.resolve()), (window.__noFonts = true)))
  writeFileSync(files.identity.replace('.pdf', '-3.pdf'), identity)
  await open(page, files.identity.replace('.pdf', '-3.pdf'))
  await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas')
  assert.equal(await ink(65, 97), 0, 'without its font the Japanese is blank')
  await page.getByRole('alertdialog').or(page.getByRole('dialog')).waitFor()
  assert.match(await dialogText(page), /can’t be shown.*Chinese or Japanese/s, 'and the reader is told')
  await page.getByRole('button', { name: 'OK' }).click()
  await ink(65, 97)
  await page.waitForTimeout(300)
  assert.equal(await dialogText(page), null, 'once')
  assert.equal(await ink(160, 205), times, 'and the file opens as it would')
  await close()
  // Text nobody is meant to see isn't missing: the letters a scan has over its picture, or a tab.
  const hidden = files.identity.replace('.pdf', '-hidden.pdf')
  writeFileSync(hidden, Buffer.from(identity.toString('latin1').replace('BT /J 30 Tf 72 700 Td <000100020003> Tj /T 30 Tf 0 -100 Td', 'BT 3 Tr /J 30 Tf 9 9 Td <000100020003> Tj 0 Tr /T 9 Tf (\t) Tj'), 'latin1'))
  await open(page, hidden)
  await page.waitForSelector('.view[data-active="true"] .page[data-loaded="true"] canvas')
  await ink(65, 97)
  await page.waitForTimeout(500)
  assert.equal(await dialogText(page), null, 'invisible text isn’t reported')
  assert.deepEqual(logs.filter((l) => /pageerror/.test(l)), [])
  console.log('Text without its font shows the first time, and plain PDFs load nothing more.')
} finally {
  await browser.close()
}
