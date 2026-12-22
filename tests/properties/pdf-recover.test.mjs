// Opening a PDF cut off before its end (src/editors/pdf/engine/recover.ts), with the PDFium Writan
// ships: once the trailer names the catalog, PDFium finds every page that's still whole.
//
//   node --test tests/properties/pdf-recover.test.mjs

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { init } from '@embedpdf/pdfium'
import { withTrailer } from '../../src/editors/pdf/engine/recover.ts'

const pdfium = await init()
pdfium.PDFiumExt_Init()
const { malloc, free } = pdfium.pdfium.wasmExports

/** How many pages PDFium opens, or its error. */
function pages(bytes) {
  const ptr = malloc(bytes.length)
  pdfium.pdfium.HEAPU8.set(bytes, ptr)
  const doc = pdfium.FPDF_LoadMemDocument(ptr, bytes.length, '')
  try {
    return doc ? pdfium.FPDF_GetPageCount(doc) : `error ${pdfium.FPDF_GetLastError()}`
  } finally {
    if (doc) pdfium.FPDF_CloseDocument(doc)
    free(ptr)
  }
}

/** A PDF of `count` pages, the catalog after them, as some writers put it. */
function pdf(count, catalog = '/Type /Catalog /Pages 2 0 R', extra = []) {
  const kids = Array.from({ length: count }, (_, i) => `${4 + i} 0 R`).join(' ')
  const objects = [
    // An annotation's dictionary inside a page that mentions a catalog doesn't count.
    `<< /Type /Annot /Subtype /Text /Rect [0 0 1 1] /Contents (/Type /Catalog) /Data << /Type /Catalog >> >>`,
    `<< /Type /Pages /Kids [${kids}] /Count ${count} >>`,
    `<< ${catalog} >>`,
    ...Array.from({ length: count }, () => `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Annots [1 0 R] >>`),
    ...extra,
  ]
  let out = '%PDF-1.7\n'
  const offsets = objects.map((o, i) => {
    const at = out.length
    out += `${i + 1} 0 obj\n${o}\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((v) => `${String(v).padStart(10, '0')} 00000 n \n`).join('')}`
  out += `trailer\n<< /Size ${objects.length + 1} /Root 3 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return { bytes: Uint8Array.from(out, (c) => c.charCodeAt(0)), xref }
}

test('a file that lost its table and trailer opens with every page', () => {
  const { bytes, xref } = pdf(12)
  assert.equal(pages(bytes), 12)
  // Cut inside the table, as a download that stopped short leaves it.
  for (const cut of [xref + 40, xref, xref - 3]) {
    const short = bytes.subarray(0, cut)
    assert.equal(pages(short), 'error 3', `cut at ${cut} doesn’t open as it is`)
    assert.equal(pages(withTrailer(short)), 12, `cut at ${cut}`)
  }
})

test('the catalog an update added last is the one used', () => {
  const { bytes, xref } = pdf(3)
  const update = '\n9 0 obj\n<< /Type /Pages /Kids [4 0 R] /Count 1 >>\nendobj\n10 0 obj\n<</Type/Catalog/Pages 9 0 R>>\nendobj\n'
  const cut = new Uint8Array([...bytes.subarray(0, xref), ...Uint8Array.from(update, (c) => c.charCodeAt(0))])
  assert.equal(pages(withTrailer(cut)), 1)
})

test('nothing is made up when there is no catalog or the file is encrypted', () => {
  const { xref: noCatalogXref, bytes: noCatalog } = pdf(2, '/Type /Outlines')
  assert.equal(withTrailer(noCatalog.subarray(0, noCatalogXref)), null)
  const { bytes, xref } = pdf(2, '/Type /Catalog /Pages 2 0 R', ['<< /Filter /Standard /V 2 /R 3 /O <00> /U <00> /P -4 >>'])
  assert.equal(withTrailer(bytes.subarray(0, xref)), null)
})
