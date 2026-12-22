// What a saved PDF form says about fields nobody filled in: PDFium draws a field that has no
// drawing of its own to show its page, and those drawings must not reach the saved file. A field
// that was filled in keeps its new drawing, on every page it's on.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, done, TMP } from './harness.mjs'

/** Two pages. "Note" is on page 1, "Name" on both, "Size" is a combo box on page 2 and "Kept" has an answer. None has a drawing. */
function buildPdf() {
  const da = '/DA (/F1 10 Tf 0 g)'
  const widget = (page, y, body) => `<< /Type /Annot /Subtype /Widget /F 4 ${da} /Rect [72 ${y} 272 ${y + 20}] /P ${page} 0 R ${body} >>`
  const pageOf = (annots) => `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << >> /Annots [${annots}] >>`
  const objects = [
    `<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R 9 0 R 10 0 R] /NeedAppearances true ${da} /DR << /Font << /F1 11 0 R >> >> >> >>`,
    '<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>',
    pageOf('5 0 R 7 0 R'),
    pageOf('8 0 R 9 0 R 10 0 R'),
    widget(3, 700, '/FT /Tx /T (Note)'),
    '<< /FT /Tx /T (Name) /Kids [7 0 R 8 0 R] >>',
    widget(3, 600, '/Parent 6 0 R'),
    widget(4, 600, '/Parent 6 0 R'),
    widget(4, 500, '/FT /Ch /Ff 131072 /T (Size) /Opt [(Small) (Large)]'),
    widget(4, 400, '/FT /Tx /T (Kept) /V (Answer)'),
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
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
const { browser, page, logs } = await launch({ tauri: true, viewport: { width: 1200, height: 900 } })

/** Show both pages, change what's asked, and give the file the engine saves. */
const save = (method, fill) =>
  page.evaluate(
    async ([method, fill]) => {
      const engine = [...window.__pdfEngines].at(-1)
      const keys = (await engine.call('rotate', [[], 0])).map((p) => p.key)
      const annots = []
      for (const key of keys) {
        await engine.call('render', [key, 1, null])
        annots.push(await engine.call('annotations', [key]))
      }
      if (fill) await engine.call('setField', [keys[0], annots[0].find((a) => a.field?.name === fill).raw, { text: 'Zq7' }])
      for (const key of keys) await engine.call('render', [key, 1, null])
      return new TextDecoder('latin1').decode(await engine.call(method, []))
    },
    [method, fill],
  )
/** The objects that have a drawing. */
const drawn = (pdf) => [...pdf.matchAll(/(?:^|\n)(\d+) 0 obj\r?\n([^]*?)endobj/g)].filter((m) => /\/Subtype\/Widget/.test(m[2]) && /\/AP/.test(m[2])).map((m) => Number(m[1]))

try {
  await start(page)
  await open(page, FILE)
  await page.waitForSelector('.view[data-active="true"] .page[data-page-number="1"] .form-field', { timeout: 20_000 })
  assert.deepEqual(drawn(await save('save')), [], 'fields that were only looked at must stay without a drawing')
  assert.deepEqual(drawn(await save('save')), [], 'also in a second save')
  console.log('PASS: looking at a form doesn’t change it')
  assert.deepEqual(drawn(await save('save', 'Name')).sort(), [7, 8], 'a filled-in field keeps its drawing on both its pages, and only that field does')
  console.log('PASS: a filled-in field keeps its drawing')
  // The flattened copy draws the answers: Name on both pages, and Kept, which the file has no drawing for.
  assert.equal((await save('flatten')).match(/\/Subtype\/Form/g)?.length >= 3, true, 'answers must be part of the flattened page')
  console.log('PASS: a flattened copy has every answer')
} finally {
  await done(browser, logs)
}
