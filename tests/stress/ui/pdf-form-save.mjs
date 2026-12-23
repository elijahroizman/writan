// What a saved PDF form says about fields nobody filled in: PDFium draws a field that has no
// drawing of its own to show its page, and those drawings must not reach the saved file. A field
// that was filled in keeps its new drawing, on every page it's on.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { inflateSync } from 'node:zlib'
import { launch, start, open, done, TMP } from './harness.mjs'

/**
 * Two pages. "Note" is on page 1, "Name" on both, "Size" is a combo box on page 2 and "Kept" has
 * an answer. None has a drawing. "Shape" is a combo box with an answer and an empty /AP, "Code" is
 * on both pages with drawings of its old answer, and "Tick" is a check box with only its ticked drawing.
 */
function buildPdf() {
  const da = '/DA (/F1 10 Tf 0 g)'
  const widget = (page, y, body) => `<< /Type /Annot /Subtype /Widget /F 4 ${da} /Rect [72 ${y} 272 ${y + 20}] /P ${page} 0 R ${body} >>`
  const pageOf = (annots) => `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << >> /Annots [${annots}] >>`
  const objects = [
    `<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R 9 0 R 10 0 R 12 0 R 13 0 R 16 0 R] ${da} /DR << /Font << /F1 11 0 R >> >> >> >>`,
    '<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>',
    pageOf('5 0 R 7 0 R 14 0 R'),
    pageOf('8 0 R 9 0 R 10 0 R 12 0 R 15 0 R 16 0 R'),
    widget(3, 700, '/FT /Tx /T (Note)'),
    '<< /FT /Tx /T (Name) /Kids [7 0 R 8 0 R] >>',
    widget(3, 600, '/Parent 6 0 R'),
    widget(4, 600, '/Parent 6 0 R'),
    widget(4, 500, '/FT /Ch /Ff 131072 /T (Size) /Opt [(Small) (Large)]'),
    widget(4, 400, '/FT /Tx /T (Kept) /V (Answer)'),
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
    widget(4, 300, '/FT /Ch /Ff 131072 /T (Shape) /Opt [(Round) (Square)] /V (Square) /AP << >>'),
    '<< /FT /Tx /T (Code) /V (Old1) /Kids [14 0 R 15 0 R] >>',
    widget(3, 500, '/Parent 13 0 R /AP << /N 17 0 R >>'),
    widget(4, 200, '/Parent 13 0 R /AP << /N 18 0 R >>'),
    widget(4, 100, '/FT /Btn /T (Tick) /V /Off /AS /Off /AP << /N << /Yes 19 0 R >> >>'),
    ...['(Old1) Tj', '(Old1) Tj', '(Mark) Tj'].map((t) => {
      const s = `/Tx BMC BT /F1 10 Tf 2 6 Td ${t} ET EMC`
      return `<< /Type /XObject /Subtype /Form /BBox [0 0 200 20] /Resources << /Font << /F1 11 0 R >> >> /Length ${s.length} >>\nstream\n${s}\nendstream`
    }),
  ]
  let out = '%PDF-1.7\n'
  const offsets = objects.map((body, i) => {
    const at = out.length
    out += `${i + 1} 0 obj\n${body}\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('')}`
  out += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return Buffer.from(out, 'latin1')
}

mkdirSync(TMP, { recursive: true })
const FILE = join(TMP, 'form-save.pdf')
writeFileSync(FILE, buildPdf())
const HOST = join(TMP, 'form-host.pdf')
{
  const objects = ['<< /Type /Catalog /Pages 2 0 R >>', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>']
  let out = '%PDF-1.7\n'
  const offsets = objects.map((body, i) => {
    const at = out.length
    out += `${i + 1} 0 obj\n${body}\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 4\n0000000000 65535 f \n${offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('')}trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  writeFileSync(HOST, out, 'latin1')
}
const { browser, page, logs } = await launch({ tauri: true, viewport: { width: 1200, height: 900 } })

/** Show both pages, fill in the first page's `fill` field if asked, and at once have the engine save or flatten. */
const save = async (method, fill) =>
  Buffer.from(
    await page.evaluate(
      async ([method, fill]) => {
        const engine = [...window.__pdfEngines].at(-1)
        const keys = (await engine.call('rotate', [[], 0])).map((p) => p.key)
        const annots = []
        for (const key of keys) {
          await engine.call('render', [key, 1, null])
          annots.push(await engine.call('annotations', [key]))
        }
        if (fill) await engine.call('setField', [keys[0], annots[0].find((a) => a.field?.name === fill).raw, { text: 'Zq7' }])
        return [...new Uint8Array(await engine.call(method, []))]
      },
      [method, fill],
    ),
  ).toString('latin1')
/** The file's objects by number: each one's dictionary, and what's in its stream. */
const objects = (pdf) =>
  new Map(
    [...pdf.matchAll(/(?:^|\n)(\d+) 0 obj\r?\n([^]*?)endobj/g)].map(([, num, body]) => {
      const [, dict, data] = /^([^]*?)(?:stream\r?\n([^]*?)\r?\nendstream\s*)?$/.exec(body)
      return [Number(num), { dict, data: data && (/FlateDecode/.test(dict) ? inflateSync(Buffer.from(data, 'latin1')).toString('latin1') : data) }]
    }),
  )
/** The widgets that have a normal drawing, and what's in it. */
const drawn = (pdf) => {
  const all = objects(pdf)
  return Object.fromEntries([...all].filter(([, o]) => /\/Subtype\/Widget/.test(o.dict)).flatMap(([num, o]) => {
    const n = /\/AP<<[^>]*?\/N(?: (\d+) 0 R|<<\/Yes (\d+) 0 R)/.exec(o.dict)
    return n ? [[num, /\(([^)]*)\) ?Tj/.exec(all.get(Number(n[1] ?? n[2])).data)?.[1] ?? '']] : []
  }))
}

try {
  await start(page)
  await open(page, FILE)
  await page.waitForSelector('.view[data-active="true"] .page[data-page-number="1"] .form-field', { timeout: 20_000 })
  const untouched = { 14: 'Old1', 15: 'Old1', 16: 'Mark' }
  assert.deepEqual(drawn(await save('save')), untouched, 'fields that were only looked at must stay without a drawing, or keep their own')
  assert.deepEqual(drawn(await save('save')), untouched, 'also in a second save')
  console.log('PASS: looking at a form doesn’t change it')
  assert.deepEqual(drawn(await save('save', 'Name')), { ...untouched, 7: 'Zq7', 8: 'Zq7' }, 'a filled-in field shows its answer on both its pages, and only that field changes')
  assert.deepEqual(drawn(await save('save', 'Code')), { 7: 'Zq7', 8: 'Zq7', 14: 'Zq7', 15: 'Zq7', 16: 'Mark' }, 'also when it had drawings of its old answer')
  console.log('PASS: a filled-in field shows its answer on every page')
  // Each answer is part of the flattened page, also those the file has no drawing for.
  const flat = [...objects(await save('flatten')).values()].map((o) => o.data ?? '').join('\n')
  for (const [answer, times] of [['Zq7', 4], ['Answer', 1], ['Square', 1]]) assert.equal(flat.split(`(${answer})`).length - 1, times, `“${answer}” in the flattened copy`)
  console.log('PASS: a flattened copy has every answer')

  // The same form inserted into another PDF: its fields join the document's form only when it's
  // saved, and "Name" must still show its new answer on both pages, also when saved right away.
  await open(page, HOST)
  await page.waitForSelector('.view[data-active="true"] .page[data-page-number="1"] canvas', { timeout: 20_000 })
  const inserted = Buffer.from(
    await page.evaluate(async (bytes) => {
      const engine = [...window.__pdfEngines].at(-1)
      await engine.call('insertPdf', [1, new Uint8Array(bytes).buffer, ''])
      const keys = (await engine.call('rotate', [[], 0])).map((p) => p.key)
      const annots = []
      for (const key of keys) {
        await engine.call('render', [key, 1, null])
        annots.push(await engine.call('annotations', [key]))
      }
      await engine.call('setField', [keys[1], annots[1].find((a) => a.field?.name === 'Name').raw, { text: 'Zq7' }])
      return [...new Uint8Array(await engine.call('save', []))]
    }, [...buildPdf()]),
  ).toString('latin1')
  const all = objects(inserted)
  const name = [...all].find(([, o]) => /\/T\(Name\)/.test(o.dict))?.[0]
  const kids = [...all].filter(([, o]) => /\/Subtype\/Widget/.test(o.dict) && new RegExp(`/Parent ${name} 0 R`).test(o.dict)).map(([num]) => num)
  const drawings = drawn(inserted)
  assert.deepEqual(kids.map((k) => drawings[k] ?? 'no drawing'), ['Zq7', 'Zq7'], 'an inserted field shows its answer on both its pages')
  console.log('PASS: an inserted form’s field shows its answer on every page')

  // The form inserted into itself. Letters PDFium has no font for,
  // typed in one while the other's font is still loading, show on all four pages in the saved file.
  const TWICE = join(TMP, 'form-twice.pdf')
  writeFileSync(TWICE, buildPdf())
  await open(page, TWICE)
  await page.waitForSelector('.view[data-active="true"] .page[data-page-number="1"] .form-field', { timeout: 20_000 })
  const dark = await page.evaluate(async (bytes) => {
    const engine = [...window.__pdfEngines].at(-1)
    const ink = async (e, key) => {
      const bitmap = await e.call('render', [key, 1, { x: 72, y: 172, w: 200, h: 20 }])
      const canvas = new OffscreenCanvas(bitmap.width, bitmap.height)
      const c = canvas.getContext('2d')
      for (const band of bitmap.bands) c.drawImage(band.image, 0, band.y)
      const d = c.getImageData(0, 0, bitmap.width, bitmap.height).data
      let n = 0
      for (let i = 0; i < d.length; i += 4) if (d[i] < 128) n++
      return n
    }
    await engine.call('insertPdf', [2, new Uint8Array(bytes).buffer, ''])
    const keys = (await engine.call('rotate', [[], 0])).map((p) => p.key)
    let release
    const held = new Promise((resolve) => (release = resolve))
    const call = engine.call
    engine.call = async function (method, ...rest) {
      if (method === 'drawText') await held
      return call.call(this, method, ...rest)
    }
    const shown = []
    for (const key of [keys[0], keys[2]]) {
      const { raw } = (await engine.call('annotations', [key])).find((a) => a.field?.name.startsWith('Name'))
      await engine.call('setField', [key, raw, { text: 'Иванов' }])
      shown.push((await engine.call('drawField', [key, raw])).map((k) => keys.indexOf(k)))
    }
    release()
    const saved = await engine.call('save', [])
    const again = await engine.constructor.create()
    const { pages } = await again.call('open', [saved, ''])
    const out = { shown, ink: [] }
    for (const { key } of pages) out.ink.push(await ink(again, key))
    again.destroy()
    return out
  }, [...buildPdf()])
  assert.deepEqual(dark.shown, [[0, 1], [2, 3]], 'each field shows on its own two pages')
  assert.ok(dark.ink.every((n) => n > 40), `“Иванов” shows on all four pages (${dark.ink} dark pixels)`)
  console.log('PASS: letters PDFium has no font for show on every page of an inserted field')
} finally {
  await done(browser, logs)
}
