// Opening a PDF cut off before its end (src/editors/pdf/engine/recover.ts), with the PDFium Writan
// ships: what's whole in it opens, also inside object streams and in encrypted files, pages that
// aren't whole are counted as lost, and a file without a whole page says so.
//
//   node --test tests/properties/pdf-recover.test.mjs

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { init } from '@embedpdf/pdfium'
import { packObjects } from '../../src/editors/pdf/engine/pack.ts'
import { recoverFile } from '../../src/editors/pdf/engine/recover.ts'
import { encryptedPdf } from './pdf-encrypt.mjs'

const pdfium = await init()
pdfium.PDFiumExt_Init()
const { malloc, free } = pdfium.pdfium.wasmExports
const latin1 = (bytes) => Buffer.from(bytes).toString('latin1')
const bytesOf = (s) => Uint8Array.from(s, (c) => c.charCodeAt(0))

/** How many pages PDFium opens, and how many of them draw something, or its error. */
function pages(bytes, password = '') {
  const ptr = malloc(bytes.length)
  pdfium.pdfium.HEAPU8.set(bytes, ptr)
  const doc = pdfium.FPDF_LoadMemDocument(ptr, bytes.length, password)
  try {
    if (!doc) return `error ${pdfium.FPDF_GetLastError()}`
    let drawn = 0
    for (let i = 0; i < pdfium.FPDF_GetPageCount(doc); i++) {
      const page = pdfium.FPDF_LoadPage(doc, i)
      if (page && pdfium.FPDFPage_CountObjects(page) > 0) drawn++
      if (page) pdfium.FPDF_ClosePage(page)
    }
    return { pages: pdfium.FPDF_GetPageCount(doc), drawn }
  } finally {
    if (doc) pdfium.FPDF_CloseDocument(doc)
    free(ptr)
  }
}

/** PDFium's save of a file, after `edit`. */
function resave(bytes, edit = () => {}) {
  const ptr = malloc(bytes.length)
  pdfium.pdfium.HEAPU8.set(bytes, ptr)
  const doc = pdfium.FPDF_LoadMemDocument(ptr, bytes.length, '')
  assert.ok(doc)
  edit(doc)
  const writer = pdfium.PDFiumExt_OpenFileWriter()
  pdfium.PDFiumExt_SaveAsCopy(doc, writer)
  const size = pdfium.PDFiumExt_GetFileWriterSize(writer)
  const out = malloc(size)
  pdfium.PDFiumExt_GetFileWriterData(writer, out, size)
  const saved = pdfium.pdfium.HEAPU8.slice(out, out + size)
  free(out)
  pdfium.PDFiumExt_CloseFileWriter(writer)
  pdfium.FPDF_CloseDocument(doc)
  free(ptr)
  return saved
}

/** The objects of a PDF of `count` pages, each drawing its number, the catalog after the pages. */
function objects(count) {
  const kids = Array.from({ length: count }, (_, i) => `${4 + 2 * i} 0 R`).join(' ')
  return [
    // An annotation's dictionary inside a page that mentions a catalog doesn't count.
    `<< /Type /Annot /Subtype /Text /Rect [0 0 1 1] /Contents (/Type /Catalog) /Data << /Type /Catalog >> >>`,
    `<< /Type /Pages /Kids [${kids}] /Count ${count} >>`,
    `<< /Type /Catalog /Pages 2 0 R /Lang (en) >>`,
    ...Array.from({ length: count }, (_, i) => [
      `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Annots [1 0 R] /Contents ${5 + 2 * i} 0 R >>`,
      ['<< >>', `BT /F1 12 Tf 10 50 Td (${'page '.repeat(40)}${i + 1}) Tj ET 0 0 50 50 re f`],
    ]).flat(),
  ]
}

function pdf(count) {
  let out = '%PDF-1.7\n'
  const list = objects(count)
  const offsets = list.map((o, i) => {
    const at = out.length
    const [dict, data] = Array.isArray(o) ? o : [o]
    out += data === undefined ? `${i + 1} 0 obj\n${dict}\nendobj\n` : `${i + 1} 0 obj\n<< /Length ${data.length} >>\nstream\n${data}\nendstream\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 ${list.length + 1}\n0000000000 65535 f \n${offsets.map((v) => `${String(v).padStart(10, '0')} 00000 n \n`).join('')}`
  out += `trailer\n<< /Size ${list.length + 1} /Root 3 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return { bytes: bytesOf(out), xref }
}

async function opens(bytes, want, password = '') {
  const r = await recoverFile(bytes, password)
  assert.equal(typeof r, 'object', `recovered: ${r}`)
  assert.deepEqual({ pages: r.pages, lost: r.lost, cut: r.cut }, { pages: want.pages, lost: want.lost ?? 0, cut: want.cut ?? true })
  assert.deepEqual(pages(r.bytes, password), { pages: want.pages, drawn: want.pages })
  return r
}

test('a file that lost its table and trailer opens with every page', async () => {
  const { bytes, xref } = pdf(12)
  for (const cut of [xref + 40, xref, xref - 3]) {
    assert.equal(pages(bytes.subarray(0, cut)), 'error 3', `cut at ${cut} doesn’t open as it is`)
    await opens(bytes.subarray(0, cut), { pages: 12 })
  }
})

test('a page cut off in the middle is left out, and counted', async () => {
  const { bytes } = pdf(5)
  // Into the last page's content stream.
  const last = latin1(bytes).lastIndexOf('\nstream\n') + 30
  await opens(bytes.subarray(0, last), { pages: 4, lost: 1 })
  // Before any whole page: nothing to show.
  assert.equal(await recoverFile(bytes.subarray(0, latin1(bytes).indexOf('4 0 obj') + 20)), 'no-pages')
  // Nothing at all isn't a damaged PDF: the reader's own error stays.
  assert.equal(await recoverFile(new Uint8Array()), 'not-mine')
})

test('objects in object streams are found, the catalog too', async () => {
  // Packed as a writer of object streams does, the catalog in one of them, then cut at the table.
  const packed = new Uint8Array(await packObjects(resave(pdf(30).bytes).slice().buffer))
  assert.match(latin1(packed), /\/Type\/ObjStm/)
  const cut = packed.subarray(0, latin1(packed).lastIndexOf('/Type/XRef') - 20)
  assert.equal(pages(cut), 'error 3')
  await opens(cut, { pages: 30 })
})

test('an encrypted file opens with its password, unless what unlocks it is gone', async () => {
  // AES-256 needs no /ID: what's whole opens, inside encrypted object streams too.
  const aes256 = new Uint8Array(await packObjects(resave(pdf(8).bytes, (doc) => assert.ok(pdfium.EPDF_SetEncryption(doc, 'pw', 'owner', -4))).slice().buffer, 'pw'))
  const cut = aes256.subarray(0, latin1(aes256).lastIndexOf('/Type/XRef') - 20)
  assert.equal(await recoverFile(cut, ''), 'password')
  await opens(cut, { pages: 8 }, 'pw')
  await opens(cut, { pages: 8 }, 'owner')
  // RC4 makes its key from the trailer's /ID: once that's cut off, nothing can be decrypted.
  const rc4 = encryptedPdf(objects(3), { r: 3 }).bytes
  assert.equal(await recoverFile(rc4.subarray(0, latin1(rc4).lastIndexOf('\nxref')), ''), 'locked')
  // An earlier trailer that survived still has it.
  const update = '1 0 obj\n<< /Type /Annot /Subtype /Text /Rect [0 0 2 2] >>\nendobj\n'
  const updated = bytesOf(latin1(rc4) + update)
  await opens(updated, { pages: 3 })
  // A whole file with a wrong table was damaged, not cut off.
  await opens(bytesOf(latin1(pdf(4).bytes).replace(/startxref\n\d+/, 'startxref\n1')), { pages: 4, cut: false })
})

test('a big file is read by its bytes, never as one string', async () => {
  // 64 MB of a damaged stream before a whole page: a string of all of it would be slow, and past
  // half a gigabyte it can't be made at all.
  const { bytes, xref } = pdf(1)
  const big = new Uint8Array((64 << 20) + xref)
  big.set(bytesOf('%PDF-1.7\n99 0 obj\n<< /Length 9 >>\nstream\n'))
  big.set(bytes.subarray(9, xref), 64 << 20)
  const fromCharCode = String.fromCharCode
  let chars = 0
  String.fromCharCode = (...codes) => ((chars += codes.length), fromCharCode(...codes))
  try {
    await opens(big, { pages: 1 })
  } finally {
    String.fromCharCode = fromCharCode
  }
  assert.ok(chars < 1 << 20, `${chars} characters`)
})

test('what recovery can’t help with keeps the reader’s own error', async () => {
  // Not a PDF at all.
  assert.equal(await recoverFile(bytesOf('<!doctype html><title>Sign in</title>')), 'not-mine')
  // Another security handler than the password one, cut off or whole.
  const { bytes, xref } = pdf(2)
  const pubsec = latin1(bytes.subarray(0, xref)) + '99 0 obj\n<< /Filter /Adobe.PubSec /V 4 /R 4 /SubFilter /adbe.pkcs7.s5 /Recipients [<00>] >>\nendobj\n'
  assert.equal(await recoverFile(bytesOf(pubsec)), 'not-mine')
  assert.equal(await recoverFile(bytesOf(pubsec + latin1(bytes.subarray(xref)).replace('/Root 3 0 R', '/Root 3 0 R /Encrypt 99 0 R'))), 'not-mine')
})

test('a later copy of an object that was cut off doesn’t hide the whole one before it', async () => {
  const { bytes, xref } = pdf(3)
  // An update that redefines a page's content stream, cut off in the middle.
  const update = `\n5 0 obj\n<< /Length 400 >>\nstream\nBT (a newer first page`
  await opens(bytesOf(latin1(bytes.subarray(0, xref)) + update), { pages: 3 })
})
