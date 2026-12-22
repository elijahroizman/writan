// XMP metadata in files PDFium saves (src/editors/pdf/engine/metadata.ts), with the PDFium Writan
// ships: compressed metadata stays readable.
//
//   node --test tests/properties/pdf-metadata.test.mjs

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { deflateSync, inflateSync } from 'node:zlib'
import { init } from '@embedpdf/pdfium'
import { restoreFilter } from '../../src/editors/pdf/engine/metadata.ts'

const pdfium = await init()
pdfium.PDFiumExt_Init()
const { malloc, free } = pdfium.pdfium.wasmExports
const XMP = `<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>${'<rdf:li>PDF/A</rdf:li>'.repeat(20)}<?xpacket end="w"?>`

/** Open a file, change it with `edit`, and save it as the worker does, or without `repair`, as PDFium does. */
async function resave(file, edit = () => {}, repair = true) {
  const bytes = file
  const src = malloc(bytes.length)
  pdfium.pdfium.HEAPU8.set(bytes, src)
  const doc = pdfium.FPDF_LoadMemDocument(src, bytes.length, '')
  assert.ok(doc, 'PDFium couldn’t open the file')
  edit(doc)
  const writer = pdfium.PDFiumExt_OpenFileWriter()
  assert.ok(pdfium.PDFiumExt_SaveAsCopy(doc, writer))
  const size = pdfium.PDFiumExt_GetFileWriterSize(writer)
  const ptr = malloc(size)
  pdfium.PDFiumExt_GetFileWriterData(writer, ptr, size)
  const out = pdfium.pdfium.HEAPU8.slice(ptr, ptr + size)
  free(ptr)
  pdfium.PDFiumExt_CloseFileWriter(writer)
  pdfium.FPDF_CloseDocument(doc)
  free(src)
  return repair ? new Uint8Array(await restoreFilter(out.buffer)) : out
}

const latin1 = (bytes) => Buffer.from(bytes).toString('latin1')

function pdf(dict, data, extra = []) {
  const stream = (d, s) => `<< ${d} /Length ${s.length} >>\nstream\n${s}\nendstream`
  const objects = [
    `<< /Type /Catalog /Pages 2 0 R /Metadata ${4 + extra.length} 0 R /Kept [${extra.map((_, i) => `${4 + i} 0 R`).join(' ')}] >>`,
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>',
    ...extra.map((s) => stream('/Type /EmbeddedFile', s)),
    stream(`/Type /Metadata /Subtype /XML ${dict}`, data),
  ]
  let out = '%PDF-1.7\n'
  const offsets = objects.map((o, i) => {
    const at = out.length
    out += `${i + 1} 0 obj\n${o}\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((v) => `${String(v).padStart(10, '0')} 00000 n \n`).join('')}`
  out += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return new Uint8Array(Buffer.from(out, 'latin1'))
}

/** A saved file's streams with `type`: each one's dictionary and data, decompressed when it says it's compressed. */
const streams = (bytes, type) =>
  latin1(bytes)
    .split(/\d+ 0 obj\r?\n/)
    .filter((o) => o.includes(`/Type${type}`))
    .map((o) => {
      const [dict, rest] = [o.slice(0, o.indexOf('stream')), o.slice(o.indexOf('stream') + 6).replace(/^\r?\n/, '')]
      const data = Buffer.from(rest.slice(0, Number(/\/Length (\d+)/.exec(dict)[1])), 'latin1')
      return dict.includes('/FlateDecode') ? inflateSync(data).toString('latin1') : data.toString('latin1')
    })

const Z = deflateSync(XMP).toString('latin1')
const compressed = () => pdf('/Filter /FlateDecode', Z)

test('compressed metadata can still be read after a save', async () => {
  const out = await resave(compressed())
  assert.deepEqual(streams(out, '/Metadata'), [XMP])
  // The objects after it moved: the table must still lead to each one.
  assert.deepEqual(streams(await resave(out), '/Metadata'), [XMP])
  const at = Number(/startxref\s+(\d+)/.exec(latin1(out))[1])
  assert.ok(latin1(out).startsWith('xref', at))
  const rows = [...latin1(out).slice(at).matchAll(/(\d{10}) 00000 n/g)].map((m) => latin1(out).slice(Number(m[1])))
  assert.ok(rows.length >= 4 && rows.every((o) => /^\d+ 0 obj/.test(o)), 'the table points between objects')
})

test('metadata that isn’t compressed stays that way, as PDF/A-1 asks', async () => {
  assert.ok(latin1(await resave(pdf('', XMP))).includes(XMP))
})

test('attachments keep their bytes, and the metadata after them is still repaired', async () => {
  // A PDF, and text with the names the repair uses. Looked at in the first save: a second one could hide what it broke.
  const files = [latin1(compressed()), '1 0 obj << /Type /Metadata /Subtype /XML >> stream']
  const out = await resave(pdf('/Filter /FlateDecode', Z, files))
  assert.deepEqual(streams(out, '/EmbeddedFile'), files)
  assert.deepEqual(streams(out, '/Metadata').at(-1), XMP)
})

test('what can’t be repaired for sure is saved as PDFium writes it', async () => {
  const same = async (file, edit) => {
    const raw = await resave(file, edit, false)
    assert.deepEqual(new Uint8Array(await restoreFilter(raw.slice().buffer)), raw)
  }
  await same(pdf('/Filter /FlateDecode', Z.slice(0, -1) + '\0'))
  await same(pdf('/Filter /FlateDecode', Z.slice(0, 40)))
  await same(compressed(), (doc) => assert.ok(pdfium.EPDF_SetEncryption(doc, 'pw', 'owner', -1)))
  const bomb = deflateSync(Buffer.alloc((16 << 20) + 1)).toString('latin1')
  await same(pdf('/Filter /FlateDecode', bomb))
})
