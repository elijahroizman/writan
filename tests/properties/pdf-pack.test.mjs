// Object streams in files PDFium saves (src/editors/pdf/engine/pack.ts), with the PDFium Writan
// ships: a file packed again is smaller, and PDFium reads every object in it as it was.
//
//   node --test tests/properties/pdf-pack.test.mjs

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { inflateSync } from 'node:zlib'
import { init } from '@embedpdf/pdfium'
import { packObjects, usesObjectStreams } from '../../src/editors/pdf/engine/pack.ts'

const pdfium = await init()
pdfium.PDFiumExt_Init()
const { malloc, free } = pdfium.pdfium.wasmExports
const latin1 = (bytes) => Buffer.from(bytes).toString('latin1')
/** A string's bytes in a buffer of their own (a Node Buffer's can be shared with others). */
const bytesOf = (s) => Uint8Array.from(s, (c) => c.charCodeAt(0))

/** PDFium's save of a file, after `edit`. */
function resave(bytes, edit = () => {}) {
  const ptr = malloc(bytes.length)
  pdfium.pdfium.HEAPU8.set(bytes, ptr)
  const doc = pdfium.FPDF_LoadMemDocument(ptr, bytes.length, '')
  assert.ok(doc, 'PDFium couldn’t open the file')
  edit(doc)
  const writer = pdfium.PDFiumExt_OpenFileWriter()
  assert.ok(pdfium.PDFiumExt_SaveAsCopy(doc, writer))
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

/** A form of `pages` pages, each with a dozen text fields, as many small objects as a tax form has. */
function form(pages = 20, catalog = '') {
  const objects = [`<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [] >> ${catalog}>>`, '']
  const kids = []
  for (let p = 0; p < pages; p++) {
    const page = objects.length + 1
    kids.push(`${page} 0 R`)
    const annots = Array.from({ length: 12 }, (_, i) => `${page + 1 + i} 0 R`)
    objects.push(`<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [${annots.join(' ')}] >>`)
    for (let i = 0; i < 12; i++) objects.push(`<< /Type /Annot /Subtype /Widget /FT /Tx /T (field ${p}.${i}) /V (answer ${p * 12 + i}) /Rect [72 ${700 - i * 40} 300 ${720 - i * 40}] /P ${page} 0 R /DA (/Helv 10 Tf 0 g) /F 4 >>`)
  }
  objects[1] = `<< /Type /Pages /Kids [${kids.join(' ')}] /Count ${pages} >>`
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

/** Each object PDFium writes, by number, apart from cross-reference streams. */
const objects = (bytes) =>
  new Map([...latin1(bytes).matchAll(/(\d+) 0 obj\r\n([^]*?)endobj/g)].filter(([, , body]) => !body.includes('/Type/XRef')).map(([, n, body]) => [Number(n), body]))

test('a packed file is smaller and reads as it was', async () => {
  const saved = resave(form())
  const packed = new Uint8Array(await packObjects(saved.slice().buffer))
  assert.ok(packed.length < saved.length * 0.6, `${saved.length} → ${packed.length}`)
  assert.ok([...objects(packed).values()].every((body) => body.includes('/Type/ObjStm')), 'everything else is in object streams')
  assert.deepEqual(objects(resave(packed)), objects(resave(saved)))
  // The table is a cross-reference stream that the trailer's entries went into.
  const at = Number(/startxref\r\n(\d+)/.exec(latin1(packed))[1])
  const head = latin1(packed.subarray(at, at + 200))
  assert.match(head, /^\d+ 0 obj\r\n<<\/Type\/XRef\/Size \d+\/W\[1 \d 2\]/)
  assert.match(head, /\/Root 1 0 R/)
  assert.match(head, /\/ID ?\[<[0-9A-F]+><[0-9A-F]+>\]/)
  // Packing what PDFium saved from the packed file gives the same again.
  const again = new Uint8Array(await packObjects(resave(packed).slice().buffer))
  assert.deepEqual(objects(resave(again)), objects(resave(saved)))
  // Every object is where the table says.
  const dict = latin1(packed.subarray(at, at + 400))
  const w = /\/W\[1 (\d) 2\]/.exec(dict)[1] * 1
  const length = Number(/\/Length (\d+)/.exec(dict)[1])
  const data = inflateSync(packed.subarray(at + dict.indexOf('stream\r\n') + 8, at + dict.indexOf('stream\r\n') + 8 + length))
  for (let row = 0; row < data.length; row += 3 + w) {
    const num = row / (3 + w)
    const field = data.subarray(row + 1, row + 1 + w).reduce((n, b) => n * 256 + b, 0)
    if (data[row] === 1) assert.match(latin1(packed.subarray(field, field + 12)), new RegExp(`^${num} 0 obj`), `object ${num}`)
  }
})

test('encrypted files, signed ones and those it wouldn’t shrink stay as they are', async () => {
  const same = async (bytes) => assert.deepEqual(new Uint8Array(await packObjects(bytes.slice().buffer)), bytes)
  await same(resave(form(), (doc) => assert.ok(pdfium.EPDF_SetEncryption(doc, '', 'owner', -4))))
  // A signature whose byte range fits the file as it is, around its /Contents.
  const signedFile = latin1(form(2, '/Sig << /Type /Sig /ByteRange [0 0000000000 0000000000 0000000000] /Contents <00> >> '))
  const before = signedFile.indexOf('/Contents <') + 10
  const after = before + 4
  const ranged = signedFile.replace('[0 0000000000 0000000000 0000000000]', `[0 ${String(before).padStart(10, '0')} ${String(after).padStart(10, '0')} ${String(signedFile.length - after).padStart(10, '0')}]`)
  await same(bytesOf(ranged))
  // Once the bytes around it change, it can't be valid, and the file is packed.
  assert.ok((await packObjects(bytesOf(ranged.replace('/Contents <00>', '/Contents  00>')).buffer)).byteLength < ranged.length)
  await same(resave(Uint8Array.from('%PDF-1.7\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] >>\nendobj\nxref\n0 4\n0000000000 65535 f \n0000000009 00000 n \n0000000058 00000 n \n0000000115 00000 n \ntrailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n181\n%%EOF\n', (c) => c.charCodeAt(0))))
})

test('only a file that had object streams gets them back', async () => {
  const classic = form(1)
  assert.equal(usesObjectStreams(classic), false)
  const packed = new Uint8Array(await packObjects(resave(form()).slice().buffer))
  assert.equal(usesObjectStreams(packed), true)
  // A classic table that names a cross-reference stream as well.
  const hybrid = latin1(classic).replace('/Root 1 0 R', '/Root 1 0 R /XRefStm 9')
  assert.equal(usesObjectStreams(bytesOf(hybrid)), true)
})
