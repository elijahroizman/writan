// Comments in a PDF: which marks belong together, what goes when one is deleted, how dates are
// written and read (src/editors/pdf/notes.ts), and taking removed marks out of a file PDFium saved
// (src/editors/pdf/engine/marks.ts).
//
//   node --test tests/properties/pdf-notes.test.mjs

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { init } from '@embedpdf/pdfium'
import { compact } from '../../src/editors/pdf/engine/compact.ts'
import { dropRemoved, REMOVED } from '../../src/editors/pdf/engine/marks.ts'
import { canRemove, isEditable, markRemoval, noteRemoval, noteText, pdfDate, readPdfDate, rootOf, threadOf } from '../../src/editors/pdf/notes.ts'
import { array, check, int, map, tuple } from './prop.mjs'

const [TEXT, HIGHLIGHT, POPUP] = [1, 9, 16]
const mark = (id, to, more = {}) => ({ id, type: TEXT, raw: { id, contents: id, inReplyToId: to, flags: [], ...more }, ...(more.type && { type: more.type }) })
const ids = (marks) => marks.map((m) => m.id)

test('deleting a comment takes what belongs to it, whatever the thread looks like', () => {
  // Each mark replies to an earlier one or to none.
  const threads = map(array(tuple(int(-1, 30), int(0, 9)), 30, 1), (list) =>
    list.map(([to, kind], i) =>
      mark(`m${i}`, to >= 0 && to < i ? `m${to}` : undefined, kind === 0 ? { stateModel: 'Review', state: 'Accepted' } : kind === 1 ? { type: HIGHLIGHT } : kind === 2 ? { replyType: 2 } : {}),
    ),
  )
  check('removal', threads, (annots) => {
    for (const a of annots) {
      const root = rootOf(annots, a)
      const thread = threadOf(annots, root)
      assert.ok(thread.includes(a) && !root.raw.inReplyToId)
      const removal = noteRemoval(annots, a)
      assert.equal(new Set(removal.marks).size, removal.marks.length)
      assert.ok(removal.marks.every((m) => thread.includes(m)))
      // Nothing that stays is left replying to something that went, but for the ones that move up.
      const gone = new Set(ids(removal.marks))
      for (const m of annots) if (!gone.has(m.id) && gone.has(m.raw.inReplyToId)) assert.ok(removal.moved.includes(m))
      if (a !== root) assert.ok(!removal.marks.includes(root) && removal.marks[0] === a)
      else if (a.type === TEXT) assert.deepEqual(new Set(removal.marks), new Set(thread))
      else assert.ok(removal.clear === a && !removal.marks.includes(a))
      assert.deepEqual(new Set(markRemoval(annots, root).marks), new Set(thread))
    }
  })
})

test('replies that go round in a circle, popups and locks', () => {
  const circle = [mark('a', 'b'), mark('b', 'a')]
  assert.equal(threadOf(circle, rootOf(circle, circle[0])).length, 2)
  assert.equal(rootOf(circle, circle[0]), rootOf(circle, circle[1]), 'one of them is the root of both')
  assert.equal(noteText(mark('p', 'n', { type: POPUP, contents: 'again' })), '', 'a popup repeats its mark')
  const own = [mark('a', 'a')]
  assert.deepEqual(ids(noteRemoval(own, own[0]).marks), ['a'])
  const page = [mark('n'), mark('p', 'n', { type: POPUP }), mark('r', 'n', { flags: ['locked'] })]
  assert.deepEqual(ids(threadOf(page, page[0])), ['n', 'r'])
  assert.equal(canRemove(noteRemoval(page, page[0])), false, 'a locked reply stays, so what it replies to does')
  assert.equal(isEditable(page[2]), true, 'locking a mark leaves its words free')
  assert.equal(isEditable(mark('x', undefined, { flags: ['lockedContents'] })), false)
  assert.equal(noteText(mark('x', undefined, { contents: ' one\r\ntwo\rthree ' })), 'one\ntwo\nthree')
})

test('a page with thousands of marks', () => {
  // A long conversation, one that goes ever deeper, and many marks without replies.
  const annots = Array.from({ length: 30_000 }, (_, i) => mark(`m${i}`, i % 3 === 0 ? undefined : i % 3 === 1 && i > 1 ? 'm0' : i > 2 ? `m${i - 3}` : undefined))
  const start = performance.now()
  for (const a of annots) rootOf(annots, a)
  for (const a of annots) if (rootOf(annots, a) === a && a.id !== 'm0' && a.id !== 'm2') threadOf(annots, a)
  assert.ok(performance.now() - start < 2000)
})

test('PDF dates', () => {
  check('there and back', int(0, 4e9), (s) => {
    const written = pdfDate(new Date(s * 1000))
    assert.match(written, /^D:\d{14}[+-]\d\d'\d\d'$/)
    assert.equal(readPdfDate(written).getTime(), s * 1000)
  })
  const at = (s) => readPdfDate(s)?.toISOString()
  assert.equal(at("D:20260301100000+02'00'"), '2026-03-01T08:00:00.000Z')
  assert.equal(at("D:20260301100000-0530"), '2026-03-01T15:30:00.000Z')
  assert.equal(at("D:20240521163026Z00'00'"), '2024-05-21T16:30:26.000Z')
  assert.equal(at('D:20260301100000'), '2026-03-01T10:00:00.000Z')
  assert.equal(at('20260301'), '2026-03-01T00:00:00.000Z')
  assert.equal(at('yesterday'), undefined)
})

const pdfium = await init()
pdfium.PDFiumExt_Init()

test('removed marks leave a saved file, and the others stay', () => {
  const malloc = (n) => pdfium.pdfium.wasmExports.malloc(n)
  const free = (p) => pdfium.pdfium.wasmExports.free(p)
  const load = (bytes) => {
    const ptr = malloc(bytes.length)
    pdfium.pdfium.HEAPU8.set(bytes, ptr)
    const doc = pdfium.FPDF_LoadMemDocument(ptr, bytes.length, '')
    assert.ok(doc)
    return { doc, close: () => (pdfium.FPDF_CloseDocument(doc), free(ptr)) }
  }
  const save = (doc) => {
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
  const string = (annot, key) => {
    const n = pdfium.FPDFAnnot_GetStringValue(annot, key, 0, 0)
    const buf = malloc((n + 1) * 2)
    pdfium.FPDFAnnot_GetStringValue(annot, key, buf, (n + 1) * 2)
    const s = pdfium.pdfium.UTF16ToString(buf)
    free(buf)
    return s
  }
  // Which marks go, and whether the page has its list of them in place or as an object of its own.
  check('dropRemoved', tuple(array(int(0, 1), 12, 1), int(0, 1)), ([gone, apart]) => {
    const list = `[${gone.map((_, i) => `${5 + i} 0 R`).join(' ')} << /Type /Annot /Subtype /Text /Rect [0 0 9 9] /Contents (in the list ] 5 0 R) >>]`
    const objects = [
      '<< /Type /Catalog /Pages 2 0 R >>',
      '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
      `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 99 99] /Annots ${apart ? '4 0 R' : list} >>`,
      apart ? list : '<< >>',
      ...gone.map((g, i) => `<< /Type /Annot /Subtype /Text /Rect [0 0 9 9] /Contents (mark ${i} \\) >> 1 0 obj << /Annots [${5 + i} 0 R] /${REMOVED}) ${g ? `/${REMOVED} (28) ` : ''}>>`),
    ]
    let out = '%PDF-1.7\n'
    const at = objects.map((o, i) => {
      const from = out.length
      out += `${i + 1} 0 obj\n${o}\nendobj\n`
      return from
    })
    out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${at.map((n) => `${String(n).padStart(10, '0')} 00000 n \n`).join('')}trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${out.length}\n%%EOF\n`
    const source = load(Buffer.from(out, 'latin1'))
    const bytes = save(source.doc)
    source.close()
    const { length } = bytes
    dropRemoved(bytes)
    assert.equal(bytes.length, length)
    const small = bytes.subarray(0, compact(bytes))
    const left = load(small)
    const page = pdfium.FPDF_LoadPage(left.doc, 0)
    const says = []
    for (let i = 0; i < pdfium.FPDFPage_GetAnnotCount(page); i++) {
      const annot = pdfium.FPDFPage_GetAnnot(page, i)
      says.push(string(annot, 'Contents'))
      pdfium.FPDFPage_CloseAnnot(annot)
    }
    pdfium.FPDF_ClosePage(page)
    left.close()
    assert.deepEqual(says, [...gone.flatMap((g, i) => (g ? [] : [`mark ${i} ) >> 1 0 obj << /Annots [${5 + i} 0 R] /${REMOVED}`])), 'in the list ] 5 0 R'])
    gone.forEach((g, i) => g && assert.ok(!Buffer.from(small).includes(`mark ${i} `)))
  })
})
