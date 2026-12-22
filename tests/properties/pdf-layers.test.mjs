// Layers and attached files (src/editors/pdf/engine/layers.ts), with the PDFium Writan
// ships: the list says what PDFium shows, a switched layer is drawn that way from the open file's
// own bytes, a flattened copy keeps it, and a conversion reads only what shows.
//
//   node --test tests/properties/pdf-layers.test.mjs

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { deflateSync, inflateSync } from 'node:zlib'
import { init } from '@embedpdf/pdfium'
import { md5, rc4 } from '../../src/editors/pdf/engine/crypt.ts'
import { attachedFile, HIDDEN_KEY, hasLayers, hideLayers, keepLayers, LayeredFile, openReader, readLayers, States } from '../../src/editors/pdf/engine/layers.ts'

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

const inflate = async (data, limit) => {
  const out = inflateSync(data)
  return out.length > limit ? null : out
}
const reader = (bytes, password = '') => openReader(bytes, inflate, password)
const heap = () => pdfium.pdfium.HEAPU8

async function withDoc(bytes, fn, password = '') {
  const src = malloc(bytes.length)
  heap().set(bytes, src)
  const doc = pdfium.FPDF_LoadMemDocument(src, bytes.length, password)
  assert.ok(doc, 'PDFium couldn’t open the file')
  try {
    return await fn(doc, src)
  } finally {
    pdfium.FPDF_CloseDocument(doc)
    free(src)
  }
}

/** What PDFium writes for a document: all of it, or with `after`, what follows the file's own bytes. */
function written(doc, after = 0) {
  const parts = []
  let at = 0
  const fn = pdfium.pdfium.addFunction((_, data, size) => {
    const from = Math.max(0, after - at)
    if (from < size) parts.push(heap().slice(data + from, data + size))
    at += size
    return 1
  }, 'iiii')
  const writer = malloc(8)
  pdfium.pdfium.setValue(writer, 1, 'i32')
  pdfium.pdfium.setValue(writer + 4, fn, 'i32')
  assert.ok(pdfium.FPDF_SaveAsCopy(doc, writer, after ? 1 : 2))
  pdfium.pdfium.removeFunction(fn)
  free(writer)
  return new Uint8Array(Buffer.concat(parts))
}
const saved = (bytes) => withDoc(bytes, (doc) => written(doc))

/** Which of the page's six 10-point squares a document draws. */
async function squares(doc, { hide } = {}) {
  const page = pdfium.FPDF_LoadPage(doc, 0)
  await hide?.(page)
  const bitmap = pdfium.FPDFBitmap_Create(60, 10, 0)
  pdfium.FPDFBitmap_FillRect(bitmap, 0, 0, 60, 10, 0xffffffff)
  pdfium.FPDF_RenderPageBitmap(bitmap, page, 0, 0, 60, 10, 0, 1)
  const buf = pdfium.FPDFBitmap_GetBuffer(bitmap)
  const stride = pdfium.FPDFBitmap_GetStride(bitmap)
  const out = Array.from({ length: 6 }, (_, i) => heap()[buf + 5 * stride + (i * 10 + 5) * 4] < 128)
  pdfium.FPDFBitmap_Destroy(bitmap)
  pdfium.FPDF_ClosePage(page)
  return out
}
const drawn = (bytes, password) => withDoc(bytes, (doc) => squares(doc), password)

/** The squares drawn from a second document that reads the open one's bytes (LayeredFile), after `edit`, and how many bytes it takes itself. */
async function switched(bytes, changes, { password = '', edit } = {}) {
  const src = malloc(bytes.length)
  heap().set(bytes, src)
  const doc = pdfium.FPDF_LoadMemDocument(src, bytes.length, password)
  assert.ok(doc)
  // PDFium writes every stream it has read once more.
  await squares(doc)
  edit?.(doc)
  const pdf = await reader(bytes, password)
  const added = edit ? written(doc, pdf.b.length) : new Uint8Array()
  const file = await LayeredFile.make(pdf, added, changes)
  const fn = pdfium.pdfium.addFunction((_, at, to, size) => (file.read(heap(), src, at, to, size) ? 1 : 0), 'iiiii')
  const access = malloc(12)
  ;[file.length, fn, 0].forEach((v, i) => pdfium.pdfium.setValue(access + i * 4, v, 'i32'))
  const second = pdfium.FPDF_LoadCustomDocument(access, password)
  assert.ok(second, 'PDFium couldn’t open the second document')
  const count = pdfium.FPDF_GetPageCount(second)
  const states = await States.read(await reader(bytes, password), changes)
  // As the worker does: PDFium shows a mark whatever its layer.
  const hide = async (page) => {
    for (let i = pdfium.FPDFPage_GetAnnotCount(page) - 1; i >= 0; i--) {
      const annot = pdfium.FPDFPage_GetAnnot(page, i)
      if (await states.hides(pdfium.EPDFAnnot_GetObjectNumber(annot), bytes)) pdfium.FPDFAnnot_SetFlags(annot, 2)
      pdfium.FPDFPage_CloseAnnot(annot)
    }
  }
  const out = { squares: await squares(second, { hide }), open: await squares(doc), own: file.own, count }
  pdfium.FPDF_CloseDocument(second)
  pdfium.FPDF_CloseDocument(doc)
  pdfium.pdfium.removeFunction(fn)
  free(access)
  free(src)
  return out
}

// Squares 1 to 5 are each in a layer, and square 6 in both 1 and 2.
const content = ['A', 'B', 'C', 'D', 'E', 'M'].map((n, i) => `/OC /${n} BDC 0 g ${i * 10} 0 10 10 re f EMC`).join('\n')
const layered = (config) =>
    pdf([
      `<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [5 0 R 6 0 R 7 0 R 8 0 R 9 0 R] /D ${config} >> >>`,
      '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
      '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 10] /Contents 4 0 R /Resources << /Properties << /A 5 0 R /B 6 0 R /C 7 0 R /D 8 0 R /E 9 0 R /M << /Type /OCMD /OCGs [5 0 R 6 0 R] /P /AllOn >> /N 10 0 R >> >> >>',
      `<< /Length ${content.length} >>\nstream\n${content}\nendstream`,
      '<< /Type /OCG /Name (Same) >>',
      '<< /Type /OCG /Name (Same) >>',
      `<< /Type /OCG /Name <FEFF00C9007400E9> /Usage << /View << /ViewState /OFF >> >> >>`,
      '<< /Type /OCG /Name (Design \\(old\\)) /Intent /Design >>',
      '<< /Type /OCG /Name (Last) >>',
      '<< /Type /OCMD /OCGs [5 0 R 6 0 R] /P /AllOn >>',
    ])

const CONFIGS = {
  'all shown': '<< /Order [5 0 R 6 0 R 7 0 R 8 0 R 9 0 R] >>',
  'some hidden, in a nested order': '<< /OFF [6 0 R 8 0 R] /Order [9 0 R [(Group) 6 0 R [5 0 R]] 7 0 R] >>',
  'hidden unless listed': '<< /BaseState /OFF /ON [5 0 R] >>',
}

for (const [name, config] of Object.entries(CONFIGS)) {
  test(`the list says what PDFium shows, and switching shows it: ${name}`, async () => {
    const file = layered(config)
    const list = await readLayers(await reader(file))
    const shown = await drawn(file)
    assert.equal(list.length, 5)
    for (const l of list) assert.equal(l.shown, shown[l.id - 5], `${l.name} (${l.id})`)
    const ways = [...list.map((l) => ({ [l.id]: !l.shown })), Object.fromEntries(list.map((l) => [l.id, true])), Object.fromEntries(list.map((l) => [l.id, false]))]
    for (const changes of ways) {
      // Each layer by its id: two share a name.
      const want = shown.map((s, i) => changes[i + 5] ?? s)
      want[5] = want[0] && want[1]
      const why = JSON.stringify(changes)
      const second = await switched(file, changes)
      assert.deepEqual(second.squares, want, why)
      assert.deepEqual(second.open, shown, 'the open document is as it was')
      // A flattened copy has the states for every reader: as PDFium draws it, and in the default configuration.
      const raw = await saved(file)
      const kept = await keepLayers(raw, await reader(raw), changes)
      assert.deepEqual(await drawn(kept), want, why)
      const states = await readLayers(await reader(kept))
      for (const l of states) assert.equal(l.shown, want[l.id - 5], `${why}: ${l.name} in the copy`)
      const off = /\/OFF ?\[([^\]]*)\]/.exec(Buffer.from(kept).toString('latin1'))?.[1] ?? ''
      for (const id of Object.keys(changes)) assert.equal(off.includes(`${id} 0 R`), !changes[id], `${why}: /OFF`)
      // A conversion leaves out what's hidden: its layer says so.
      const marked = Buffer.from(await hideLayers(raw, await reader(raw), changes)).toString('latin1')
      for (const id of [5, 6, 7, 8, 9, 10]) assert.equal(new RegExp(`\\n${id} 0 obj[^]*?endobj`).exec(marked)[0].includes(HIDDEN_KEY), !want[id - 5], `${why}: ${id} marked`)
      assert.equal(/\n3 0 obj[^]*?endobj/.exec(marked)[0].includes(HIDDEN_KEY), !want[5], `${why}: the page’s own combination marked`)
    }
  })
}

test('layers keep the file’s order and names, with those it leaves out last', async () => {
  const list = await readLayers(await reader(layered(CONFIGS['some hidden, in a nested order'])))
  assert.deepEqual(list.map((l) => l.id), [9, 6, 5, 7, 8])
  assert.deepEqual(list.map((l) => l.name), ['Last', 'Same', 'Same', 'Été', 'Design (old)'])
})

test('names of layers in a file with AES encryption are read', async () => {
  const file = await withDoc(layered(CONFIGS['all shown']), (doc) => {
    assert.ok(pdfium.EPDF_SetEncryption(doc, 'pw', 'owner', -1))
    return written(doc)
  })
  assert.deepEqual((await readLayers(await reader(file, 'pw'))).map((l) => l.name), ['Same', 'Same', 'Été', 'Design (old)', 'Last'])
  assert.deepEqual((await switched(file, { 5: false }, { password: 'pw', edit: (doc) => pdfium.FPDFPage_New(doc, 1, 60, 10) })).squares, [false, true, false, true, true, false])
})

test('a PDF without layers has none', async () => {
  const plain = pdf(['<< /Type /Catalog /Pages 2 0 R >>', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 10] >>'])
  assert.equal(await hasLayers(await reader(plain)), false)
  assert.deepEqual(await readLayers(await reader(plain)), [])
})

/**
 * A page with a layer on a form, square 1, another on an annotation, square 2, and a big picture on
 * square 3, with its small objects in an object stream. `key` encrypts it, RC4 128-bit, with the password "pw".
 */
function packed(encrypted, before = '') {
  const pad = Buffer.from('28bf4e5e4e758a4164004e56fffa01082e2e00b6d0683e802f0ca9fe6453697a', 'hex')
  const id = Buffer.alloc(16, 7)
  const user = Buffer.concat([Buffer.from('pw'), pad]).subarray(0, 32)
  const o = Buffer.alloc(32, 9)
  let key = md5(Buffer.concat([user, o, Buffer.from([0xfc, 0xff, 0xff, 0xff]), id]))
  for (let i = 0; i < 50; i++) key = md5(key)
  let u = rc4(key, md5(Buffer.concat([pad, id])))
  for (let i = 1; i <= 19; i++) u = rc4(key.map((b) => b ^ i), u)
  const crypt = (num, data) => (encrypted ? Buffer.from(rc4(md5(Buffer.concat([key, Buffer.from([num, 0, 0, 0, 0])])), data)) : data)
  const small = {
    1: '<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [5 0 R 6 0 R] /D << /Order [6 0 R 5 0 R] /OFF [] >> >> >>',
    2: '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    3: '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 10] /Contents 7 0 R /Annots [4 0 R] /Resources << /XObject << /F 8 0 R /I 10 0 R >> >> >>',
    4: '<< /Type /Annot /Subtype /Square /Rect [10 0 20 10] /F 4 /OC 6 0 R /AP << /N 9 0 R >> >>',
    5: '<< /Type /OCG /Name (On a form) >>',
    6: '<< /Type /OCG /Name (On a mark) >>',
  }
  const picture = Buffer.alloc(200 * 200)
  for (let i = 0; i < picture.length; i++) picture[i] = (i * 7919) % 60
  const streams = {
    7: ['', '/F Do q 10 0 0 10 20 0 cm /I Do Q'],
    8: ['/Type /XObject /Subtype /Form /BBox [0 0 10 10] /OC 5 0 R', '0 g 0 0 10 10 re f'],
    9: ['/Type /XObject /Subtype /Form /BBox [0 0 10 10]', '0 g 0 0 10 10 re f'],
    10: ['/Type /XObject /Subtype /Image /Width 200 /Height 200 /ColorSpace /DeviceGray /BitsPerComponent 8', picture],
  }
  let out = Buffer.from(`${before}%PDF-1.7\n`, 'latin1')
  const rows = [[0, 0, 0]]
  const add = (num, dict, data, plain) => {
    rows[num] = [1, out.length - before.length, 0]
    const body = plain ? data : crypt(num, Buffer.from(data, 'latin1'))
    out = Buffer.concat([out, Buffer.from(`${num} 0 obj\n<< ${dict} /Length ${body.length} >>\nstream\n`), body, Buffer.from('\nendstream\nendobj\n')])
  }
  for (const [num, [dict, data]] of Object.entries(streams)) add(Number(num), dict, data)
  let head = ''
  let body = ''
  Object.entries(small).forEach(([num, text], i) => {
    rows[num] = [2, 11, i]
    head += `${num} ${body.length} `
    body += `${text} `
  })
  add(11, `/Type /ObjStm /N 6 /First ${head.length} /Filter /FlateDecode`, deflateSync(Buffer.from(head + body)))
  if (encrypted) {
    rows[12] = [1, out.length - before.length, 0]
    out = Buffer.concat([out, Buffer.from(`12 0 obj\n<< /Filter /Standard /V 2 /R 3 /Length 128 /P -4 /O <${o.toString('hex')}> /U <${Buffer.from(u).toString('hex')}> >>\nendobj\n`)])
  }
  const num = rows.length
  const at = out.length - before.length
  rows[num] = [1, at, 0]
  const table = Buffer.from(rows.flatMap(([kind, a, b]) => [kind, a >> 24, (a >> 16) & 255, (a >> 8) & 255, a & 255, b]))
  add(num, `/Type /XRef /Size ${num + 1} /W [1 4 1] /Root 1 0 R /ID [<${id.toString('hex')}> <${id.toString('hex')}>]${encrypted ? ' /Encrypt 12 0 R' : ''}`, table, true)
  return new Uint8Array(Buffer.concat([out, Buffer.from(`startxref\n${at}\n%%EOF\n`)]))
}

for (const [name, file, password] of [['packed', packed(false), ''], ['packed and encrypted', packed(true), 'pw'], ['with bytes before its header', packed(false, 'junk\n'), '']]) {
  test(`layers of a file with object streams: ${name}`, async () => {
    const pdf = await reader(file, password)
    assert.equal(await hasLayers(pdf), true)
    assert.deepEqual(await readLayers(pdf), [{ id: 6, name: 'On a mark', shown: true }, { id: 5, name: 'On a form', shown: true }])
    assert.deepEqual((await drawn(file, password)).slice(0, 3), [true, true, true])
    for (const [changes, want] of [[{ 5: false }, [false, true, true]], [{ 6: false }, [true, false, true]], [{ 5: false, 6: false }, [false, false, true]]]) {
      const second = await switched(file, changes, { password })
      assert.deepEqual(second.squares.slice(0, 3), want, JSON.stringify(changes))
      assert.deepEqual(second.open.slice(0, 3), [true, true, true])
      assert.ok(second.own < 1500, `it takes ${second.own} bytes`)
      // After an edit, the second document has it, and still not the picture's 40,000 bytes.
      const edited = await switched(file, changes, {
        password,
        edit: (doc) => {
          const page = pdfium.FPDF_LoadPage(doc, 0)
          pdfium.FPDFPage_SetRotation(page, 2)
          pdfium.FPDF_ClosePage(page)
          pdfium.FPDFPage_New(doc, 1, 60, 10)
        },
      })
      assert.deepEqual(edited.squares, [...Array(3).fill(false), want[2], want[1], want[0]], `${JSON.stringify(changes)} after an edit`)
      assert.equal(edited.count, 2)
      assert.ok(edited.own < 6000, `after an edit it takes ${edited.own} bytes`)
    }
    // A mark in a hidden layer isn't made part of a flattened page, and a hidden form isn't read.
    const raw = await withDoc(file, (doc) => written(doc), password)
    const kept = Buffer.from(await keepLayers(raw, await reader(raw, password), { 6: false })).toString('latin1')
    assert.match(/\n4 0 obj[^]*?endobj/.exec(kept)[0], /\/F 2(?!\d)/)
    const marked = Buffer.from(await hideLayers(raw, await reader(raw, password), { 5: false })).toString('latin1')
    assert.match(/\n8 0 obj[^]*?stream/.exec(marked)[0], new RegExp(`/Subtype ?/${HIDDEN_KEY}`))
  })
}

const small = (extra, catalog = '') =>
  pdf([`<< /Type /Catalog /Pages 2 0 R ${catalog} >>`, '<< /Type /Pages /Kids [3 0 R] /Count 1 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 10] /Contents 4 0 R /Resources << /Properties << /A 5 0 R /B 6 0 R >> >> >>', '<< /Length 73 >>\nstream\n/OC /A BDC 0 g 0 0 10 10 re f EMC /OC /B BDC 0 g 10 0 10 10 re f EMC      \nendstream', ...extra])

test('hiding a layer in a copy leaves others that share its usage alone', async () => {
  const raw = await saved(small(['<< /Type /OCG /Name (A) /Usage 7 0 R >>', '<< /Type /OCG /Name (B) /Usage 7 0 R >>', '<< /CreatorInfo << /Creator (x) >> /View << /ViewState /ON >> >>'], '/OCProperties << /OCGs [5 0 R 6 0 R] /D << >> >>'))
  assert.deepEqual((await drawn(raw)).slice(0, 2), [true, true])
  for (const changes of [{ 5: false }, { 5: false, 6: true }, { 6: false }]) {
    const kept = await keepLayers(raw, await reader(raw), changes)
    assert.deepEqual((await drawn(kept)).slice(0, 2), [changes[5] ?? true, changes[6] ?? true], JSON.stringify(changes))
    assert.match(Buffer.from(kept).toString('latin1'), /\/Creator ?\(x\)/)
  }
})

test('layers of a group turn each other off, and a locked one says so', async () => {
  const file = small(['<< /Type /OCG /Name (English) >>', '<< /Type /OCG /Name (French) >>', '<< /Type /OCG /Name (Logo) >>'], '/OCProperties << /OCGs [5 0 R 6 0 R 7 0 R] /D << /OFF [6 0 R] /RBGroups [[5 0 R 6 0 R]] /Locked [7 0 R] >> >>')
  assert.deepEqual(await readLayers(await reader(file)), [
    { id: 5, others: [6], name: 'English', shown: true },
    { id: 6, others: [5], name: 'French', shown: false },
    { id: 7, locked: true, name: 'Logo', shown: true },
  ])
})

test('a rule that refers to its parts over and over ends', async () => {
  const levels = Array.from({ length: 31 }, (_, i) => `[/And ${8 + i} 0 R ${8 + i} 0 R]`)
  const file = small(['<< /Type /OCG /Name (A) >>', `<< /Type /OCMD /VE 7 0 R >>`, ...levels, '[/And 5 0 R]'], '/OCProperties << /OCGs [5 0 R] /D << >> >>')
  const states = await States.read(await reader(file))
  const started = performance.now()
  assert.equal(await states.visible({ r: 6 }), false)
  assert.ok(performance.now() - started < 1000)
})

test('many groups of many layers are read quickly', async () => {
  const ids = Array.from({ length: 1000 }, (_, i) => `${5 + i} 0 R`).join(' ')
  const file = small([...Array.from({ length: 1000 }, (_, i) => `<< /Type /OCG /Name (${i}) >>`), `[${ids}]`], `/OCProperties << /OCGs [${ids}] /D << /RBGroups [${'1005 0 R '.repeat(1000)} ${`[${ids}] `.repeat(20)}] >> >>`)
  const started = performance.now()
  const list = await readLayers(await reader(file))
  assert.equal(list.length, 1000)
  assert.equal(list[0].others.length, 999)
  assert.ok(performance.now() - started < 5000, `${performance.now() - started} ms`)
})

test('an attached file stored with a predictor is read whole', async () => {
  const text = Buffer.from('hello, a file of 23 byte')
  /** The bytes as a predictor stores them: rows of `width`, each byte less the one `pixel` before it, and for PNG less the one above on every second row. */
  const store = (width, pixel, png) => {
    const rows = []
    for (let y = 0; y * width < text.length; y++) {
      const row = text.subarray(y * width, (y + 1) * width)
      const up = png && y % 2
      rows.push(Buffer.concat([Buffer.from(png ? [up ? 2 : 1] : []), Buffer.from(row.map((v, x) => v - (up ? text[(y - 1) * width + x] : x >= pixel ? row[x - pixel] : 0)))]))
    }
    return deflateSync(Buffer.concat(rows))
  }
  for (const [parms, data] of [['/Predictor 12 /Columns 5', store(5, 1, true)], ['/Predictor 15 /Columns 3 /Colors 3', store(9, 3, true)], ['/Predictor 2 /Columns 2 /Colors 3', store(6, 3, false)]]) {
    const file = await saved(pdf(['<< /Type /Catalog /Pages 2 0 R /Names << /EmbeddedFiles << /Names [(a) 4 0 R] >> >> >>', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 10] >>', '<< /Type /Filespec /UF (a.txt) /EF << /F 5 0 R >> >>', `<< /Type /EmbeddedFile /Filter /FlateDecode /DecodeParms << ${parms} >> /Length ${data.length} >>\nstream\n${data.toString('latin1')}\nendstream`]))
    assert.equal(String(Buffer.from(await attachedFile(await reader(file), { index: 0 }, 1000))), String(text), parms)
  }
})

test('an attached file is found under a key its name isn’t under, on a mark or in the document', async () => {
  for (const [filter, data] of [['', Buffer.from('hello')], ['/Filter /FlateDecode', deflateSync(Buffer.from('hello'))]]) {
    const file = await saved(
      pdf([
        '<< /Type /Catalog /Pages 2 0 R /Names << /EmbeddedFiles << /Kids [7 0 R 8 0 R] >> >> >>',
        '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
        '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 10] /Annots [4 0 R << /Type /Annot /Subtype /FileAttachment /Rect [0 0 1 1] /FS 9 0 R >>] >>',
        '<< /Type /Annot /Subtype /FileAttachment /Rect [0 0 10 10] /FS 5 0 R >>',
        '<< /Type /Filespec /UF (a.txt) /EF << /F 6 0 R >> >>',
        `<< /Type /EmbeddedFile ${filter} /Length ${data.length} >>\nstream\n${data.toString('latin1')}\nendstream`,
        '<< /Limits [(a) (a)] /Names [(a) 9 0 R] >>',
        '<< /Limits [(b) (b)] /Names [(b) 5 0 R] >>',
        '<< /Type /Filespec /UF (b.txt) /EF << /F 10 0 R >> >>',
        '<< /Type /EmbeddedFile /Length 5 >>\nstream\nother\nendstream',
      ]),
    )
    const copy = await reader(file)
    for (const [where, want] of [[{ key: 3, nth: 0 }, 'hello'], [{ key: 3, nth: 1 }, 'other'], [{ index: 0 }, 'other'], [{ index: 1 }, 'hello']]) assert.equal(String(Buffer.from(await attachedFile(copy, where, 1000))), want, JSON.stringify(where))
    assert.equal(await attachedFile(copy, { index: 2 }, 1000), null)
    assert.equal(await attachedFile(copy, { key: 3, nth: 2 }, 1000), null)
  }
})
