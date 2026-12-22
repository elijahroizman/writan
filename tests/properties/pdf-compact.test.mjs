// The cleanup of files PDFium saves (src/editors/pdf/engine/compact.ts), with the PDFium Writan
// ships: a repeated picture is stored once, objects nothing uses are left out, everything else
// stays, and a file with nothing to take out or with a signature that fits it isn't touched.
//
//   node --test tests/properties/pdf-compact.test.mjs

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { init } from '@embedpdf/pdfium'
import { compact } from '../../src/editors/pdf/engine/compact.ts'

const pdfium = await init()
pdfium.PDFiumExt_Init()
const { malloc, free } = pdfium.pdfium.wasmExports

function load(bytes, password = '') {
  const ptr = malloc(bytes.length)
  pdfium.pdfium.HEAPU8.set(bytes, ptr)
  const doc = pdfium.FPDF_LoadMemDocument(ptr, bytes.length, password)
  assert.ok(doc, 'PDFium couldn’t open the file')
  return doc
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

const latin1 = (bytes) => Buffer.from(bytes).toString('latin1')
const count = (bytes, re) => (latin1(bytes).match(re) ?? []).length
const trim = (bytes, plain) => {
  const copy = bytes.slice()
  return copy.subarray(0, compact(copy, plain))
}

/** A PDF from object bodies; object 1 is the catalog. */
function pdf(objects) {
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

const stream = (dict, data) => `<< ${dict} /Length ${data.length} >>\nstream\n${data}\nendstream`
const gray = (data, mask) => stream(`/Type /XObject /Subtype /Image /Width 8 /Height 8 /BitsPerComponent 8 /ColorSpace /DeviceGray ${mask ? `/SMask ${mask} 0 R` : ''}`, data)

/** Pages 3 to 5, each drawing its own picture with a mask of its own: the first two the same, the
 *  third with another mask. Object 14 is a string that looks like a reference to a repeat.
 *  `form` and `extra` add a form to the catalog and objects from 15 on. */
function pictures(form = '', extra = []) {
  const [ink, soft, hard] = ['i', 's', 'h'].map((c) => c.repeat(64))
  const page = (image) => `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 12 0 R /Resources << /XObject << /Im ${image} 0 R >> >> >>`
  return pdf([
    `<< /Type /Catalog /Pages 2 0 R /Note 14 0 R ${form} >>`,
    '<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>',
    page(6),
    page(7),
    page(8),
    gray(ink, 9),
    gray(ink, 10),
    gray(ink, 11),
    gray(soft),
    gray(soft),
    gray(hard),
    stream('', 'q 80 0 0 80 10 10 cm /Im Do Q'),
    '<< /Nothing /UsesThis >>',
    '(see 7 0 R \\) and 10 0 R)',
    ...extra,
  ])
}

const pageImages = (bytes, password = '') => {
  const doc = load(bytes, password)
  const out = []
  for (let i = 0; i < pdfium.FPDF_GetPageCount(doc); i++) {
    const page = pdfium.FPDF_LoadPage(doc, i)
    const bitmap = pdfium.FPDFBitmap_Create(100, 100, 0)
    pdfium.FPDFBitmap_FillRect(bitmap, 0, 0, 100, 100, 0xffffffff)
    pdfium.FPDF_RenderPageBitmap(bitmap, page, 0, 0, 100, 100, 0, 0)
    const ptr = pdfium.FPDFBitmap_GetBuffer(bitmap)
    out.push(Buffer.from(pdfium.pdfium.HEAPU8.slice(ptr, ptr + 40000)).toString('base64'))
    pdfium.FPDFBitmap_Destroy(bitmap)
    pdfium.FPDF_ClosePage(page)
  }
  pdfium.FPDF_CloseDocument(doc)
  return out
}

test('a repeated picture and its mask are stored once', () => {
  const before = save(load(pictures()))
  assert.equal(count(before, /\/Subtype\/Image/g), 6)
  const after = trim(before)
  // Two pictures with different masks, and the two masks.
  assert.equal(count(after, /\/Subtype\/Image/g), 4)
  assert.ok(latin1(after).includes('see 7 0 R'), 'text that looks like a reference was changed')
  assert.deepEqual(pageImages(after), pageImages(before))
  const again = save(load(after))
  assert.equal(count(again, /\/Subtype\/Image/g), 4)
})

test('pictures that share a mask with one copy and not another all lead to the copy that stays', () => {
  // Page 1 has a mask of its own; pages 2 and 3 share one. Pages 2 and 3 are matched first, then
  // the masks, then page 1 with page 2.
  const shared = Buffer.from(pictures()).toString('latin1').replace('/SMask 11 0 R', '/SMask 10 0 R')
  const before = save(load(Uint8Array.from(shared, (c) => c.charCodeAt(0))))
  const after = trim(before)
  assert.equal(count(after, /\/Subtype\/Image/g), 2)
  assert.deepEqual(pageImages(after), pageImages(before))
})

test('the trailer leads to the copy that stays', () => {
  const file = Buffer.from(pictures()).toString('latin1').replace('/Root 1 0 R', '/Root 1 0 R /Own 7 0 R /Note (look /Size 123)')
  const before = save(load(Uint8Array.from(file, (c) => c.charCodeAt(0))))
  const own = (bytes) => /trailer[^]*\/Own (\d+) +0 R/.exec(latin1(bytes))?.[1]
  assert.equal(own(before), '7')
  const after = trim(before)
  assert.equal(own(after), '6')
  assert.ok(latin1(after).includes('(look /Size 123)'), 'text in the trailer was changed')
})

test('drawings that aren’t pictures are left alone', () => {
  // Each names a resource /Image, and says /Subtype /Image where it isn't its type.
  const form = stream('/Type /XObject /Subtype /Form /BBox [0 0 9 9] /Resources << /XObject << /Image 9 0 R >> >> /Custom [/Subtype /Image] /Hint /Subtype /Image 9 0 R', '/Image Do')
  const before = save(load(pictures('/Forms [15 0 R 16 0 R]', [form, form])))
  assert.equal(count(trim(before), /\/Subtype\/Form/g), 2)
})

test('an added page that was deleted again leaves the file', () => {
  const doc = load(pictures())
  const index = malloc(4)
  pdfium.pdfium.setValue(index, 2, 'i32')
  assert.ok(pdfium.FPDF_ImportPagesByIndex(doc, doc, index, 1, 3))
  free(index)
  pdfium.FPDFPage_Delete(doc, 3)
  pdfium.FPDFPage_Delete(doc, 2)
  const before = save(doc)
  // Pages 1 and 2, whose picture and mask are the same, and what the added page drew.
  assert.equal(count(before, /\/Subtype\/Image/g), 6, 'PDFium leaves the added page out itself now')
  const after = trim(before)
  assert.equal(count(after, /\/Subtype\/Image/g), 2)
  assert.equal(count(after, /\/Type\/Page\b/g), 2)
  assert.deepEqual(pageImages(after), pageImages(before))
})

test('an encrypted file keeps its password and stores a repeated picture once', () => {
  const doc = load(pictures())
  assert.ok(pdfium.EPDF_SetEncryption(doc, 'pw', 'owner', -1))
  const before = save(doc)
  const plain = (bytes) => {
    const copy = load(bytes, 'pw')
    pdfium.EPDF_RemoveEncryption(copy)
    return save(copy)
  }
  const after = trim(before, plain)
  assert.ok(latin1(after).includes('/Encrypt'))
  assert.equal(count(after, /\/Subtype\/Image/g), 4)
  assert.deepEqual(pageImages(after, 'pw'), pageImages(before, 'pw'))
})

test('a file with nothing to take out stays as it is', () => {
  const clean = save(load(trim(save(load(pictures())))))
  assert.deepEqual(trim(clean), clean)
  const other = pictures()
  assert.deepEqual(trim(other.subarray(0, other.length - 20)), other.subarray(0, other.length - 20))
})

test('a file whose signature still fits it isn’t touched', () => {
  const draft = save(load(pictures('/AcroForm << /Fields [15 0 R] /SigFlags 3 >>', [
    '<< /FT /Sig /T (Sig) /V 16 0 R >>',
    `<< /Type /Sig /Filter /Adobe.PPKLite /ByteRange [0 1000 1000 1000] /Contents <${'ab'.repeat(40)}> >>`,
  ])))
  // The numbers keep their width, so filling them in moves nothing.
  const at = latin1(draft).indexOf('/Contents<') + '/Contents'.length
  const end = latin1(draft).indexOf('>', at) + 1
  const pad = (n) => String(n).padStart(4, '0')
  const fill = (b, a, z, rest) => Buffer.from(latin1(b).replace(/1000 1000 1000/, `${pad(a)} ${pad(z)} ${pad(rest)}`), 'latin1')
  const fits = new Uint8Array(fill(draft, at, end, draft.length - end))
  assert.deepEqual(trim(fits), fits)
  // One the save has already broken is cleaned up like any other file.
  const broken = new Uint8Array(fill(draft, at - 7, end, draft.length - end))
  assert.ok(trim(broken).length < broken.length)
})
