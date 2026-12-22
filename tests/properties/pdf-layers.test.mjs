// Layers and files on marks, read from files PDFium saves (src/editors/pdf/engine/layers.ts and
// relink.ts), with the PDFium Writan ships: the list says what PDFium shows, and a switched layer
// is drawn that way, alone and in a combination of layers.
//
//   node --test tests/properties/pdf-layers.test.mjs

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { deflateSync, inflateSync } from 'node:zlib'
import { init } from '@embedpdf/pdfium'
import { findPacked, readLayers, switchLayers } from '../../src/editors/pdf/engine/layers.ts'
import { markFile } from '../../src/editors/pdf/engine/relink.ts'

const pdfium = await init()
pdfium.PDFiumExt_Init()
const { malloc, free } = pdfium.pdfium.wasmExports

function pdf(objects) {
  let out = '%PDF-1.7\n'
  const at = objects.map((o, i) => {
    const start = out.length
    out += `${i + 1} 0 obj\n${o}\nendobj\n`
    return start
  })
  const xref = out.length
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${at.map((n) => `${String(n).padStart(10, '0')} 00000 n \n`).join('')}`
  return Buffer.from(`${out}trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`, 'latin1')
}

function withDoc(bytes, fn) {
  const src = malloc(bytes.length)
  pdfium.pdfium.HEAPU8.set(bytes, src)
  const doc = pdfium.FPDF_LoadMemDocument(src, bytes.length, '')
  assert.ok(doc, 'PDFium couldn’t open the file')
  try {
    return fn(doc)
  } finally {
    pdfium.FPDF_CloseDocument(doc)
    free(src)
  }
}

const saved = (bytes) =>
  withDoc(bytes, (doc) => {
    const writer = pdfium.PDFiumExt_OpenFileWriter()
    assert.ok(pdfium.PDFiumExt_SaveAsCopy(doc, writer))
    const size = pdfium.PDFiumExt_GetFileWriterSize(writer)
    const ptr = malloc(size)
    pdfium.PDFiumExt_GetFileWriterData(writer, ptr, size)
    const out = pdfium.pdfium.HEAPU8.slice(ptr, ptr + size)
    free(ptr)
    pdfium.PDFiumExt_CloseFileWriter(writer)
    return out
  })

/** Which of the page's six 10-point squares PDFium draws. */
const drawn = (bytes) =>
  withDoc(bytes, (doc) => {
    const page = pdfium.FPDF_LoadPage(doc, 0)
    const bitmap = pdfium.FPDFBitmap_Create(60, 10, 0)
    pdfium.FPDFBitmap_FillRect(bitmap, 0, 0, 60, 10, 0xffffffff)
    pdfium.FPDF_RenderPageBitmap(bitmap, page, 0, 0, 60, 10, 0, 0)
    const buf = pdfium.FPDFBitmap_GetBuffer(bitmap)
    const stride = pdfium.FPDFBitmap_GetStride(bitmap)
    const out = Array.from({ length: 6 }, (_, i) => pdfium.pdfium.HEAPU8[buf + 5 * stride + (i * 10 + 5) * 4] < 128)
    pdfium.FPDFBitmap_Destroy(bitmap)
    pdfium.FPDF_ClosePage(page)
    return out
  })

// Squares 1 to 5 are each in a layer, and square 6 in both 1 and 2.
const content = ['A', 'B', 'C', 'D', 'E', 'M'].map((n, i) => `/OC /${n} BDC 0 g ${i * 10} 0 10 10 re f EMC`).join('\n')
const layered = (config) =>
  saved(
    pdf([
      `<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [5 0 R 6 0 R 7 0 R 8 0 R 9 0 R] /D ${config} >> >>`,
      '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
      '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 10] /Contents 4 0 R /Resources << /Properties << /A 5 0 R /B 6 0 R /C 7 0 R /D 8 0 R /E 9 0 R /M 10 0 R >> >> >>',
      `<< /Length ${content.length} >>\nstream\n${content}\nendstream`,
      '<< /Type /OCG /Name (Same) >>',
      '<< /Type /OCG /Name (Same) >>',
      `<< /Type /OCG /Name <FEFF00C9007400E9> /Usage << /View << /ViewState /OFF >> >> >>`,
      '<< /Type /OCG /Name (Design \\(old\\)) /Intent /Design >>',
      '<< /Type /OCG /Name (Last) >>',
      '<< /Type /OCMD /OCGs [5 0 R 6 0 R] /P /AllOn >>',
    ]),
  )

const CONFIGS = {
  'all shown': '<< /Order [5 0 R 6 0 R 7 0 R 8 0 R 9 0 R] >>',
  'some hidden, in a nested order': '<< /OFF [6 0 R 8 0 R] /Order [9 0 R [(Group) 6 0 R [5 0 R]] 7 0 R] >>',
  'hidden unless listed': '<< /BaseState /OFF /ON [5 0 R] >>',
}

for (const [name, config] of Object.entries(CONFIGS)) {
  test(`the list says what PDFium shows, and switching shows it: ${name}`, () => {
    const file = layered(config)
    const list = readLayers(file)
    const shown = drawn(file)
    assert.equal(list.length, 5)
    for (const l of list) assert.equal(l.shown, shown[l.id - 5], `${l.name} (${l.id})`)
    // Each layer on its own, by its id: two share a name.
    for (const l of list) {
      const want = shown.slice()
      want[l.id - 5] = !l.shown
      want[5] = want[0] && want[1]
      assert.deepEqual(drawn(switchLayers(file, { [l.id]: !l.shown })), want, `${l.name} (${l.id}) switched`)
    }
    const all = Object.fromEntries(list.map((l) => [l.id, true]))
    assert.deepEqual(drawn(switchLayers(file, all)), Array(6).fill(true))
  })
}

test('layers keep the file’s order and names, with those it leaves out last', () => {
  const list = readLayers(layered(CONFIGS['some hidden, in a nested order']))
  assert.deepEqual(list.map((l) => l.id), [9, 6, 5, 7, 8])
  assert.deepEqual(list.map((l) => l.name), ['Last', 'Same', 'Same', 'Été', 'Design (old)'])
})

test('a PDF without layers lists none, and an id that isn’t a layer changes nothing', () => {
  const plain = saved(pdf(['<< /Type /Catalog /Pages 2 0 R >>', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 10] >>']))
  assert.deepEqual(readLayers(plain), [])
  const file = layered(CONFIGS['all shown'])
  assert.deepEqual(drawn(switchLayers(file, { 3: false, 99: false })), drawn(file))
})

test('layers in packed objects are found, also after going on from where the time ran out', async () => {
  const pack = (text) => {
    const data = deflateSync(Buffer.from(text))
    return `<< /Type /ObjStm /N 1 /First 4 /Filter /FlateDecode /Length ${data.length} >>\nstream\n${data.toString('latin1')}\nendstream`
  }
  const none = pdf([pack('9 0 << /Type /Page >>'), pack('8 0 << /Type /Font >>')])
  const some = pdf([pack('9 0 << /Type /Page >>'), pack('8 0 << /Type /Catalog /OCProperties << >> >>')])
  assert.equal(await findPacked(none, 0, Infinity), false)
  assert.equal(await findPacked(some, 0, Infinity), true)
  let at = 0
  let calls = 0
  while (typeof at === 'number') {
    at = await findPacked(some, at, -1)
    calls++
  }
  assert.equal(at, true)
  assert.equal(calls, 3)
})

test('a mark’s file is found under a key its name isn’t under, stored plain or with Flate', () => {
  for (const [filter, data] of [['', Buffer.from('hello')], ['/Filter /FlateDecode', deflateSync(Buffer.from('hello'))]]) {
    const file = saved(
      pdf([
        '<< /Type /Catalog /Pages 2 0 R >>',
        '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
        '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 10] /Annots [4 0 R] >>',
        '<< /Type /Annot /Subtype /FileAttachment /Rect [0 0 10 10] /FS 5 0 R >>',
        '<< /Type /Filespec /UF (a.txt) /EF << /F 6 0 R >> >>',
        `<< /Type /EmbeddedFile ${filter} /Length ${data.length} >>\nstream\n${data.toString('latin1')}\nendstream`,
      ]),
    )
    const found = markFile(file, 4)
    assert.ok(found.filters.length <= 1 && found.filters.every((f) => f === 'FlateDecode'), found.filters.join())
    assert.equal(String(found.filters.length ? inflateSync(found.data) : Buffer.from(found.data)), 'hello')
    assert.equal(markFile(file, 3), null)
  }
})
