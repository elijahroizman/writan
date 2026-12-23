// What a saved PDF keeps of the pages deleted since it opened (src/editors/pdf/engine/pages.ts),
// with the PDFium Writan ships: no bookmark leads to one, its form fields and their answers go,
// and every other page keeps its label. PDFium reads the bookmarks and labels back.
//
//   node --test tests/properties/pdf-pages.test.mjs

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { init } from '@embedpdf/pdfium'
import { compact } from '../../src/editors/pdf/engine/compact.ts'
import { pagesRemoved } from '../../src/editors/pdf/engine/pages.ts'
import { dropXfa, parse } from '../../src/editors/pdf/engine/relink.ts'
import { encryptedPdf } from './pdf-encrypt.mjs'

const pdfium = await init()
pdfium.PDFiumExt_Init()
const { malloc, free } = pdfium.pdfium.wasmExports
const latin1 = (bytes) => Buffer.from(bytes).toString('latin1')

function load(bytes) {
  const ptr = malloc(bytes.length)
  pdfium.pdfium.HEAPU8.set(bytes, ptr)
  const doc = pdfium.FPDF_LoadMemDocument(ptr, bytes.length, '')
  assert.ok(doc, 'PDFium couldn’t open the file')
  return { doc, close: () => (pdfium.FPDF_CloseDocument(doc), free(ptr)) }
}

function save(doc) {
  const writer = pdfium.PDFiumExt_OpenFileWriter()
  assert.ok(pdfium.PDFiumExt_SaveAsCopy(doc, writer))
  const size = pdfium.PDFiumExt_GetFileWriterSize(writer)
  const ptr = malloc(size)
  pdfium.PDFiumExt_GetFileWriterData(writer, ptr, size)
  const out = pdfium.pdfium.HEAPU8.slice(ptr, ptr + size)
  free(ptr)
  pdfium.PDFiumExt_CloseFileWriter(writer)
  return out
}

/**
 * Five pages labelled i, ii, A-1, A-2, A-3. Bookmarks: "One" to page 1, "Two" to page 2 (with
 * "Two nested" to page 3 under it), "Named" to page 2 by a name in /Dests, "Action" to page 2 by
 * an action, "Five" to page 5, "By string" to page 2 by a string in the /Names tree, and "Own
 * action" to page 2 by an action that's an object of its own, as Acrobat writes them. "Gone" is
 * on page 2 only, "Both" on pages 2 and 3, "Stays" on page 1. With `security`, the file is
 * encrypted (see pdf-encrypt.mjs), and the labels are in a kid of the label tree: in another
 * object than the tree, so a moved prefix has to be encrypted again.
 */
function pdf(security) {
  const page = (annots) => `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [${annots}] >>`
  const widget = (p, body) => `<< /Type /Annot /Subtype /Widget /Rect [10 10 90 30] /P ${p} 0 R ${body} >>`
  const item = (title, rest) => `<< /Title (${title}) /Parent 9 0 R ${rest} >>`
  const labels = security ? '22 0 R' : '<< /Nums [0 << /S /r >> 2 << /S /D /P (A-) >>] >>'
  const objects = [
    `<< /Type /Catalog /Pages 2 0 R /Outlines 9 0 R /Dests << /There [4 0 R /Fit] >> /Names << /Dests << /Names [(page two) [4 0 R /FitH 100]] >> >> /PageLabels ${labels} /AcroForm << /Fields [16 0 R 17 0 R 20 0 R] /CO [16 0 R 17 0 R] >> >>`,
    '<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R 6 0 R 7 0 R] /Count 5 >>',
    page('20 0 R'),
    page('16 0 R 18 0 R'),
    page('19 0 R'),
    page(''),
    page(''),
    '<< >>',
    '<< /Type /Outlines /First 10 0 R /Last 24 0 R /Count 8 >>',
    item('One', '/Dest [3 0 R /Fit] /Next 11 0 R'),
    item('Two', '/Dest [4 0 R /Fit] /Prev 10 0 R /Next 12 0 R /First 15 0 R /Last 15 0 R /Count 1'),
    item('Named', '/Dest /There /Prev 11 0 R /Next 13 0 R'),
    item('Action', '/A << /S /GoTo /D [4 0 R /XYZ 0 200 0] >> /Prev 12 0 R /Next 14 0 R'),
    item('Five', '/Dest [7 0 R /Fit] /Prev 13 0 R /Next 21 0 R'),
    '<< /Title (Two nested) /Parent 11 0 R /Dest [5 0 R /Fit] >>',
    widget(4, '/FT /Tx /T (Gone) /V (Secret answer)'),
    '<< /FT /Tx /T (Both) /V (Shared) /Kids [18 0 R 19 0 R] >>',
    widget(4, '/Parent 17 0 R'),
    widget(5, '/Parent 17 0 R'),
    widget(3, '/FT /Tx /T (Stays) /V (Kept)'),
    item('By string', '/Dest (page two) /Prev 14 0 R /Next 24 0 R'),
    '<< /Kids [23 0 R] >>',
    // The labels' array is an object of its own, with the prefix in it.
    '<< /Limits [0 2] /Nums 26 0 R >>',
    item('Own action', '/A 25 0 R /Prev 21 0 R'),
    '<< /S /GoTo /D [4 0 R /Fit] >>',
    '[0 << /S /r >> 2 << /S /D /P (A-) >>]',
  ]
  if (security) return encryptedPdf(objects, security).bytes
  let out = '%PDF-1.7\n'
  const offsets = objects.map((o, i) => {
    const at = out.length
    out += `${i + 1} 0 obj\n${o}\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((v) => `${String(v).padStart(10, '0')} 00000 n \n`).join('')}`
  out += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return Uint8Array.from(out, (c) => c.charCodeAt(0))
}

const pageNums = (doc) => Array.from({ length: pdfium.FPDF_GetPageCount(doc) }, (_, i) => pdfium.EPDFDoc_GetPageObjectNumberByIndex(doc, i))

/** Delete `indices` as the worker does, noting each page's annotations, and save; `then` can change the document further. */
async function deleted(bytes, indices, then = () => {}) {
  const { doc, close } = load(bytes)
  const opened = pageNums(doc)
  const removed = new Map()
  for (const i of [...indices].sort((a, b) => b - a)) {
    const annots = []
    for (let k = pdfium.EPDFPage_GetAnnotCountRaw(doc, i) - 1; k >= 0; k--) {
      const a = pdfium.EPDFPage_GetAnnotRaw(doc, i, k)
      annots.push(pdfium.EPDFAnnot_GetObjectNumber(a))
      pdfium.FPDFPage_CloseAnnot(a)
    }
    removed.set(opened[i], annots)
    pdfium.FPDFPage_Delete(doc, i)
  }
  const restored = then(doc, opened, removed) ?? new Map()
  const current = pageNums(doc)
  const raw = save(doc)
  close()
  const out = await pagesRemoved(raw.slice(), { removed, restored, opened, current })
  return { raw: raw.subarray(0, compact(raw)), out: out.subarray(0, compact(out)) }
}

/** What a reader sees: each page's label, and each bookmark with the page it leads to (by its label, or "nowhere"). */
function read(bytes) {
  const { doc, close } = load(bytes)
  const buf = malloc(512)
  const text = (fn) => (fn(buf, 512) > 2 ? pdfium.pdfium.UTF16ToString(buf) : '')
  const labels = Array.from({ length: pdfium.FPDF_GetPageCount(doc) }, (_, i) => text((b, n) => pdfium.FPDF_GetPageLabel(doc, i, b, n)))
  const marks = []
  const walk = (parent, depth) => {
    for (let b = pdfium.FPDFBookmark_GetFirstChild(doc, parent); b; b = pdfium.FPDFBookmark_GetNextSibling(doc, b)) {
      const dest = pdfium.FPDFBookmark_GetDest(doc, b) || pdfium.FPDFAction_GetDest(doc, pdfium.FPDFBookmark_GetAction(b))
      const index = dest ? pdfium.FPDFDest_GetDestPageIndex(doc, dest) : -1
      marks.push(`${'  '.repeat(depth)}${text((t, n) => pdfium.FPDFBookmark_GetTitle(b, t, n))} → ${index >= 0 ? labels[index] : 'nowhere'}`)
      walk(b, depth + 1)
    }
  }
  walk(0, 0)
  free(buf)
  close()
  return { labels, marks }
}

test('a deleted page’s bookmarks, fields and label go, and the rest stays', async () => {
  const file = pdf()
  assert.deepEqual(read(file), {
    labels: ['i', 'ii', 'A-1', 'A-2', 'A-3'],
    marks: ['One → i', 'Two → ii', '  Two nested → A-1', 'Named → ii', 'Action → ii', 'Five → A-3', 'By string → ii', 'Own action → ii'],
  })
  const { raw, out } = await deleted(file, [1])
  // As PDFium saves it, the bookmarks lead nowhere and the labels are off by one.
  assert.notDeepEqual(read(raw).labels, ['i', 'A-1', 'A-2', 'A-3'])
  assert.match(latin1(raw), /Secret answer/)
  assert.deepEqual(read(out), { labels: ['i', 'A-1', 'A-2', 'A-3'], marks: ['One → i', 'Two nested → A-1', 'Five → A-3'] })
  // The field only on the deleted page goes, with its answer; the one on two pages stays.
  const text = latin1(out)
  assert.doesNotMatch(text, /Secret answer|\(Gone\)/)
  assert.match(text, /\(Both\)/)
  assert.match(text, /\(Stays\)/)
  assert.match(text, /\/Kids\s*\[\s*19 0 R\s*\]/)
  assert.match(text, /\/CO\s*\[\s*17 0 R\s*\]/)
})

test('deleting the first page and the last keeps the others’ labels', async () => {
  const { out } = await deleted(pdf(), [0, 4])
  assert.deepEqual(read(out), { labels: ['ii', 'A-1', 'A-2'], marks: ['Two → ii', '  Two nested → A-1', 'Named → ii', 'Action → ii', 'By string → ii', 'Own action → ii'] })
})

test('a page undo brought back keeps its bookmarks and label', async () => {
  const { out } = await deleted(pdf(), [1], (doc) => {
    // Undo puts a copy back, which is a new page object.
    const copy = pdfium.FPDF_CreateNewDocument()
    const index = malloc(4)
    pdfium.pdfium.setValue(index, 0, 'i32')
    // Left open: the copied fields still point into it, as into the open document in the app.
    const { doc: source } = load(pdf())
    pdfium.pdfium.setValue(index, 1, 'i32')
    assert.ok(pdfium.FPDF_ImportPagesByIndex(copy, source, index, 1, 0))
    pdfium.pdfium.setValue(index, 0, 'i32')
    assert.ok(pdfium.FPDF_ImportPagesByIndex(doc, copy, index, 1, 1))
    free(index)
    const back = pdfium.EPDFDoc_GetPageObjectNumberByIndex(doc, 1)
    return new Map([[4, back]])
  })
  // Each bookmark leads to it again, by an array, a name, an action or a string in the tree.
  assert.deepEqual(read(out), {
    labels: ['i', 'ii', 'A-1', 'A-2', 'A-3'],
    marks: ['One → i', 'Two → ii', '  Two nested → A-1', 'Named → ii', 'Action → ii', 'Five → A-3', 'By string → ii', 'Own action → ii'],
  })
})

test('a page deleted again after undo goes with its bookmarks and fields', async () => {
  const { out } = await deleted(pdf(), [1], (doc, opened, removed) => {
    const copy = pdfium.FPDF_CreateNewDocument()
    const index = malloc(4)
    // Left open: the copied fields still point into it, as into the open document in the app.
    const { doc: source } = load(pdf())
    pdfium.pdfium.setValue(index, 1, 'i32')
    assert.ok(pdfium.FPDF_ImportPagesByIndex(copy, source, index, 1, 0))
    pdfium.pdfium.setValue(index, 0, 'i32')
    assert.ok(pdfium.FPDF_ImportPagesByIndex(doc, copy, index, 1, 1))
    free(index)
    const back = pdfium.EPDFDoc_GetPageObjectNumberByIndex(doc, 1)
    // Redo deletes the copy, as the worker does, noting it too.
    const annots = []
    for (let k = pdfium.EPDFPage_GetAnnotCountRaw(doc, 1) - 1; k >= 0; k--) {
      const a = pdfium.EPDFPage_GetAnnotRaw(doc, 1, k)
      annots.push(pdfium.EPDFAnnot_GetObjectNumber(a))
      pdfium.FPDFPage_CloseAnnot(a)
    }
    removed.set(back, annots)
    pdfium.FPDFPage_Delete(doc, 1)
    return new Map([[4, back]])
  })
  assert.deepEqual(read(out), { labels: ['i', 'A-1', 'A-2', 'A-3'], marks: ['One → i', 'Two nested → A-1', 'Five → A-3'] })
  assert.doesNotMatch(latin1(out), /Secret answer|\(Gone\)/)
})

/** Undo as the worker does it: a copy of the page that was deleted, put back in its place. */
function undo(doc) {
  const copy = pdfium.FPDF_CreateNewDocument()
  const index = malloc(4)
  // Left open: the copied fields still point into it, as into the open document in the app.
  const { doc: source } = load(pdf())
  pdfium.pdfium.setValue(index, 1, 'i32')
  assert.ok(pdfium.FPDF_ImportPagesByIndex(copy, source, index, 1, 0))
  pdfium.pdfium.setValue(index, 0, 'i32')
  assert.ok(pdfium.FPDF_ImportPagesByIndex(doc, copy, index, 1, 1))
  free(index)
  return new Map([[4, pdfium.EPDFDoc_GetPageObjectNumberByIndex(doc, 1)]])
}

for (const security of [{ r: 3 }, { r: 4, aes: true }]) {
  test(`in an encrypted file too, with labels kept in another object than their tree (${security.aes ? 'AES-128' : 'RC4'})`, async () => {
    const file = pdf(security)
    const all = ['One → i', 'Two → ii', '  Two nested → A-1', 'Named → ii', 'Action → ii', 'Five → A-3', 'By string → ii', 'Own action → ii']
    assert.deepEqual(read(file), { labels: ['i', 'ii', 'A-1', 'A-2', 'A-3'], marks: all })
    // The prefix "A-" moves into the tree's own object, encrypted again for it.
    const { raw, out } = await deleted(file, [1])
    assert.notDeepEqual(read(raw).labels, ['i', 'A-1', 'A-2', 'A-3'])
    assert.deepEqual(read(out), { labels: ['i', 'A-1', 'A-2', 'A-3'], marks: ['One → i', 'Two nested → A-1', 'Five → A-3'] })
    const back = await deleted(file, [1], undo)
    assert.deepEqual(read(back.out), { labels: ['i', 'ii', 'A-1', 'A-2', 'A-3'], marks: all })
  })
}

test('a form’s outdated XFA and a deleted page’s fields both go, in one reading of the file', async () => {
  // As a save does it after a field changed and a page was deleted: dropXfa first, on the same parse.
  const file = latin1(pdf()).replace('/AcroForm << /Fields', '/NeedsRendering true /AcroForm << /XFA [(datasets) 8 0 R] /Fields')
  const { doc, close } = load(Uint8Array.from(file, (c) => c.charCodeAt(0)))
  const opened = pageNums(doc)
  const annots = []
  for (let k = pdfium.EPDFPage_GetAnnotCountRaw(doc, 1) - 1; k >= 0; k--) {
    const a = pdfium.EPDFPage_GetAnnotRaw(doc, 1, k)
    annots.push(pdfium.EPDFAnnot_GetObjectNumber(a))
    pdfium.FPDFPage_CloseAnnot(a)
  }
  pdfium.FPDFPage_Delete(doc, 1)
  const raw = save(doc)
  const current = pageNums(doc)
  close()
  assert.match(latin1(raw), /\/XFA/)
  const parsed = parse(raw)
  dropXfa(raw, parsed)
  const out = await pagesRemoved(raw, { removed: new Map([[opened[1], annots]]), restored: new Map(), opened, current }, '', parsed)
  const text = latin1(out.subarray(0, compact(out)))
  assert.doesNotMatch(text, /\/XFA|\/NeedsRendering|\(Gone\)/)
  assert.match(text, /\(Stays\)/)
  assert.deepEqual(read(out.subarray(0, compact(out))).labels, ['i', 'A-1', 'A-2', 'A-3'])
})

test('nothing changes without deleted or moved pages', async () => {
  const file = pdf()
  const { doc, close } = load(file)
  const raw = save(doc)
  const opened = pageNums(doc)
  close()
  assert.equal(await pagesRemoved(raw, { removed: new Map(), restored: new Map(), opened, current: opened }), raw)
})
