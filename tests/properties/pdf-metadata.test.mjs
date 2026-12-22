// XMP metadata in files PDFium saves (src/editors/pdf/engine/metadata.ts), with the PDFium Writan
// ships: compressed metadata stays readable, on the document, its pages and pictures, and an
// encrypted file's metadata is encrypted as a reader expects. PDFium itself is the reader that
// checks the encryption: it opens the repaired file with the password and writes what it decrypted.
//
//   node --test tests/properties/pdf-metadata.test.mjs

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { createCipheriv, createHash, randomBytes } from 'node:crypto'
import { deflateSync, inflateSync } from 'node:zlib'
import { init } from '@embedpdf/pdfium'
import { repairMetadata } from '../../src/editors/pdf/engine/metadata.ts'

const pdfium = await init()
pdfium.PDFiumExt_Init()
const { malloc, free } = pdfium.pdfium.wasmExports
const XMP = `<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>${'<rdf:li>PDF/A</rdf:li>'.repeat(20)}<?xpacket end="w"?>`

/** Open a file, change it with `edit`, and save it as the worker does, or without `repair`, as PDFium does. */
async function resave(file, edit = () => {}, repair = true, password = '') {
  const bytes = file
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
  return repair ? new Uint8Array(await repairMetadata(out.buffer, password)) : out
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
    assert.deepEqual(new Uint8Array(await repairMetadata(raw.slice().buffer)), raw)
  }
  await same(pdf('/Filter /FlateDecode', Z.slice(0, -1) + '\0'))
  await same(pdf('/Filter /FlateDecode', Z.slice(0, 40)))
  await same(compressed(), (doc) => assert.ok(pdfium.EPDF_SetEncryption(doc, 'pw', 'owner', -1)))
  const bomb = deflateSync(Buffer.alloc((16 << 20) + 1)).toString('latin1')
  await same(pdf('/Filter /FlateDecode', bomb))
})

// ── Pages, pictures and encryption

const xmp = (tag) => `<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?><x:xmpmeta xmlns:x="adobe:ns:meta/"><tag>${tag}</tag>${'<rdf:li>PDF/A</rdf:li>'.repeat(20)}</x:xmpmeta><?xpacket end="w"?>`
const TAGS = ['document', 'page', 'picture']

/**
 * A PDF whose document, page and picture each have metadata (compressed with `flate`), encrypted
 * with `security` if given: { r, aes, encryptMetadata }, revisions 2 to 4 of the standard handler,
 * with an empty user password and "owner" as the owner's.
 */
function tagged({ flate = true, security } = {}) {
  const meta = (tag) => [`/Type /Metadata /Subtype /XML${flate ? ' /Filter /FlateDecode' : ''}`, flate ? deflateSync(xmp(tag)).toString('latin1') : xmp(tag)]
  const objects = [
    ['/Type /Catalog /Pages 2 0 R /Metadata 4 0 R'],
    ['/Type /Pages /Kids [3 0 R] /Count 1'],
    ['/Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Metadata 5 0 R /Resources << /XObject << /Im0 6 0 R >> >> /Contents 8 0 R'],
    meta('document'),
    meta('page'),
    ['/Type /XObject /Subtype /Image /Width 2 /Height 2 /BitsPerComponent 8 /ColorSpace /DeviceGray /Metadata 7 0 R', '\x80\x80\x80\x80'],
    meta('picture'),
    ['', 'q 50 0 0 50 25 25 cm /Im0 Do Q'],
  ]
  const id = Buffer.alloc(16, 7)
  let crypt
  let encrypt = ''
  if (security) {
    const { r, aes = false, encryptMetadata = true, length = true } = security
    const n = r === 2 ? 5 : 16
    const pad = Buffer.from('28bf4e5e4e758a4164004e56fffa01082e2e00b6d0683e802f0ca9fe6453697a', 'hex')
    const md5 = (...parts) => createHash('md5').update(Buffer.concat(parts)).digest()
    const xorKey = (key, i) => key.map((b) => b ^ i)
    let h = md5(Buffer.concat([Buffer.from('owner'), pad]).subarray(0, 32))
    if (r >= 3) for (let i = 0; i < 50; i++) h = md5(h)
    let o = rc4(h.subarray(0, n), pad)
    if (r >= 3) for (let i = 1; i <= 19; i++) o = rc4(xorKey(h.subarray(0, n), i), o)
    const p = Buffer.alloc(4)
    p.writeInt32LE(-4)
    let key = md5(pad, o, p, id, r >= 4 && !encryptMetadata ? Buffer.alloc(4, 0xff) : Buffer.alloc(0))
    if (r >= 3) for (let i = 0; i < 50; i++) key = md5(key.subarray(0, n))
    key = key.subarray(0, n)
    let u = rc4(key, pad)
    if (r >= 3) {
      u = rc4(key, md5(pad, id))
      for (let i = 1; i <= 19; i++) u = rc4(xorKey(key, i), u)
      u = Buffer.concat([u, Buffer.alloc(16)])
    }
    crypt = (num, data) => {
      const k = md5(key, Buffer.from([num, 0, 0, 0, 0]), aes ? Buffer.from('sAlT') : Buffer.alloc(0)).subarray(0, Math.min(n + 5, 16))
      if (!aes) return rc4(k, data)
      const iv = randomBytes(16)
      const c = createCipheriv('aes-128-cbc', k, iv)
      return Buffer.concat([iv, c.update(data), c.final()])
    }
    // Some writers leave /Length out of an AES-128 file, which still has a 128-bit key.
    const filters = r === 4 ? `/CF << /StdCF << /CFM /${aes ? 'AESV2' : 'V2'}${length ? ' /Length 16' : ''} /AuthEvent /DocOpen >> >> /StmF /StdCF /StrF /StdCF${encryptMetadata ? '' : ' /EncryptMetadata false'}` : ''
    encrypt = `<< /Filter /Standard /V ${r === 2 ? 1 : r === 3 ? 2 : 4} /R ${r}${length ? ` /Length ${n * 8}` : ''} /P -4 /O <${o.toString('hex')}> /U <${u.toString('hex')}> ${filters} >>`
  }
  let out = '%PDF-1.7\n'
  const offsets = objects.map(([dict, data], i) => {
    const at = out.length
    if (data === undefined) out += `${i + 1} 0 obj\n<< ${dict} >>\nendobj\n`
    else {
      const plain = i + 1 === 4 && security && !(security.encryptMetadata ?? true)
      const body = crypt && !plain ? crypt(i + 1, Buffer.from(data, 'latin1')).toString('latin1') : data
      out += `${i + 1} 0 obj\n<< ${dict} /Length ${body.length} >>\nstream\n${body}\nendstream\nendobj\n`
    }
    return at
  })
  if (encrypt) {
    offsets.push(out.length)
    out += `${objects.length + 1} 0 obj\n${encrypt}\nendobj\n`
  }
  const xref = out.length
  out += `xref\n0 ${offsets.length + 1}\n0000000000 65535 f \n${offsets.map((v) => `${String(v).padStart(10, '0')} 00000 n \n`).join('')}`
  out += `trailer\n<< /Size ${offsets.length + 1} /Root 1 0 R /ID [<${id.toString('hex')}> <${id.toString('hex')}>]${encrypt ? ` /Encrypt ${objects.length + 1} 0 R` : ''} >>\nstartxref\n${xref}\n%%EOF\n`
  return new Uint8Array(Buffer.from(out, 'latin1'))
}

function rc4(key, data) {
  const s = [...Array(256).keys()]
  for (let i = 0, j = 0; i < 256; i++) {
    j = (j + s[i] + key[i % key.length]) & 0xff
    ;[s[i], s[j]] = [s[j], s[i]]
  }
  const out = Buffer.alloc(data.length)
  for (let n = 0, i = 0, j = 0; n < data.length; n++) {
    i = (i + 1) & 0xff
    j = (j + s[i]) & 0xff
    ;[s[i], s[j]] = [s[j], s[i]]
    out[n] = data[n] ^ s[(s[i] + s[j]) & 0xff]
  }
  return out
}

/** The metadata a reader gets from a file, by its tag: PDFium decrypts it on opening and writes it out plain. */
async function readMetadata(bytes, password = '') {
  const plain = await resave(bytes, () => {}, false, password)
  const out = {}
  for (const data of streams(plain, '/Metadata').map((s) => Buffer.from(s, 'latin1'))) {
    let text = data.toString('latin1')
    try {
      text = inflateSync(data).toString('latin1')
    } catch {}
    const tag = /<tag>(\w+)<\/tag>/.exec(text)?.[1] ?? 'unreadable'
    out[tag] = text === xmp(tag) ? 'ok' : 'damaged'
  }
  return out
}

/** Whether a saved file says its streams are compressed: the ones it marks with /FlateDecode, by object. */
const flateMarked = (bytes) => latin1(bytes).split(/\d+ 0 obj\r?\n/).filter((o) => o.includes('/Type/Metadata') && o.includes('/FlateDecode')).length

test('the metadata of pages and pictures stays readable too', async () => {
  for (const flate of [true, false]) {
    const out = await resave(tagged({ flate }))
    assert.deepEqual(await readMetadata(out), { document: 'ok', page: 'ok', picture: 'ok' }, `compressed: ${flate}`)
    assert.equal(flateMarked(out), flate ? 3 : 0)
  }
})

test('an encrypted file’s metadata is encrypted again, in every kind of encryption', async () => {
  const kinds = [
    { r: 2 },
    { r: 3 },
    { r: 4 },
    { r: 4, aes: true },
    { r: 4, aes: true, encryptMetadata: false },
    { r: 4, encryptMetadata: false },
    { r: 4, aes: true, length: false },
  ]
  for (const security of kinds) {
    for (const flate of [true, false]) {
      const file = tagged({ flate, security })
      const what = JSON.stringify({ ...security, flate })
      assert.deepEqual(await readMetadata(file), { document: 'ok', page: 'ok', picture: 'ok' }, `the original reads: ${what}`)
      // As PDFium writes it, a reader can't.
      assert.notDeepEqual(await readMetadata(await resave(file, () => {}, false)), { document: 'ok', page: 'ok', picture: 'ok' }, what)
      const out = await resave(file)
      assert.deepEqual(await readMetadata(out), { document: 'ok', page: 'ok', picture: 'ok' }, what)
      // The bytes in the file aren't readable without the key, except the document's when the file says so.
      const open = latin1(out).includes('<tag>')
      assert.equal(open, !flate && security.encryptMetadata === false, `${what}: plain XMP in the file`)
      // Each repaired object's length fits.
      assert.ok(latin1(out).split(/\d+ 0 obj\r?\n/).filter((o) => o.includes('/Type/Metadata')).every((o) => {
        const length = Number(/\/Length (\d+)/.exec(o)[1])
        return /^\r?\n?endstream/.test(o.slice(o.indexOf('stream') + 6).replace(/^\r?\n/, '').slice(length))
      }), what)
    }
  }
})

test('the owner’s password and AES-256 work too', async () => {
  const owner = tagged({ security: { r: 4, aes: true } })
  assert.deepEqual(await readMetadata(await resave(owner, () => {}, true, 'owner'), 'owner'), { document: 'ok', page: 'ok', picture: 'ok' })
  // PDFium encrypts a file with AES-256 itself; its metadata comes out plain, and is repaired.
  const aes256 = await resave(tagged(), (doc) => assert.ok(pdfium.EPDF_SetEncryption(doc, '', 'owner', -4)), false)
  assert.match(latin1(aes256), /\/V 5|\/V5/)
  assert.deepEqual(await readMetadata(new Uint8Array(await repairMetadata(aes256.slice().buffer, ''))), { document: 'ok', page: 'ok', picture: 'ok' })
  assert.deepEqual(await readMetadata(new Uint8Array(await repairMetadata(aes256.slice().buffer, 'owner'))), { document: 'ok', page: 'ok', picture: 'ok' })
  // A password that doesn't open it leaves it as PDFium wrote it.
  assert.deepEqual(new Uint8Array(await repairMetadata(aes256.slice().buffer, 'wrong')), aes256)
})
