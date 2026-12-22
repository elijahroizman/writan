// XMP metadata in files PDFium saves (src/editors/pdf/engine/metadata.ts), with the PDFium Writan
// ships: compressed metadata stays readable, and an encrypted file's stays encrypted.
//
//   node --test tests/properties/pdf-metadata.test.mjs

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { deflateSync, inflateSync } from 'node:zlib'
import { init } from '@embedpdf/pdfium'
import { hideMetadata, showMetadata } from '../../src/editors/pdf/engine/metadata.ts'

const pdfium = await init()
pdfium.PDFiumExt_Init()
const { malloc, free } = pdfium.pdfium.wasmExports
const XMP = `<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>${'<rdf:li>PDF/A</rdf:li>'.repeat(20)}<?xpacket end="w"?>`

/** Open a file as the worker does, change it with `edit`, and save it as the worker does. */
function resave(file, password = '', edit = () => {}) {
  const bytes = file.slice()
  const hidden = hideMetadata(bytes)
  const src = malloc(bytes.length)
  pdfium.pdfium.HEAPU8.set(bytes, src)
  const doc = pdfium.FPDF_LoadMemDocument(src, bytes.length, password)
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
  if (hidden) showMetadata(out)
  return out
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

const compressed = () => pdf('/Filter /FlateDecode', deflateSync(XMP).toString('latin1'))

test('compressed metadata can still be read after a save', () => {
  assert.deepEqual(streams(resave(compressed()), '/Metadata'), [XMP])
})

test('metadata that isn’t compressed stays that way, as PDF/A-1 asks', () => {
  const out = resave(pdf('', XMP))
  assert.ok(latin1(out).includes(XMP))
})

test('an encrypted file’s metadata stays encrypted', () => {
  const locked = resave(pdf('/Filter /FlateDecode', deflateSync(XMP).toString('latin1')), '', (doc) => assert.ok(pdfium.EPDF_SetEncryption(doc, 'pw', 'owner', -1)))
  const out = resave(locked, 'pw')
  assert.ok(latin1(out).includes('/Encrypt'))
  assert.ok(!latin1(out).includes('xpacket'), 'the metadata is readable without the password')
  assert.throws(() => streams(out, '/Metadata'), 'the metadata is only compressed, not encrypted')
  const opened = resave(out, 'pw', (doc) => pdfium.EPDF_RemoveEncryption(doc))
  assert.deepEqual(streams(opened, '/Metadata'), [XMP])
})

test('an attached PDF keeps its bytes', () => {
  const attached = latin1(compressed())
  assert.deepEqual(streams(resave(pdf('/Filter /FlateDecode', deflateSync(XMP).toString('latin1'), [attached])), '/EmbeddedFile'), [attached])
})
