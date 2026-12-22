// Form fields of inserted PDF pages (src/editors/pdf/engine/relink.ts), with the PDFium Writan
// ships: the source goes through prepareImport and PDFium's page import into the destination,
// and the destination's save through joinFields, as the PDF worker does. Every field must keep
// its own name and value, and the saved /AcroForm must list it.
//
//   node --test tests/properties/pdf-forms.test.mjs

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { init } from '@embedpdf/pdfium'
import { compact } from '../../src/editors/pdf/engine/compact.ts'
import { dropXfa, joinFields, prepareImport } from '../../src/editors/pdf/engine/relink.ts'
import { array, bool, map, property, tuple, unicode } from './prop.mjs'

const pdfium = await init()
pdfium.PDFiumExt_Init()
const WIDGET = 20
const malloc = (n) => pdfium.pdfium.wasmExports.malloc(n)
const free = (p) => pdfium.pdfium.wasmExports.free(p)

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

const wide = (read) => {
  const len = read(0, 0)
  if (len <= 2) return ''
  const buf = malloc(len)
  read(buf, len)
  const s = pdfium.pdfium.UTF16ToString(buf)
  free(buf)
  return s
}

/** Every widget's field name and value. With `listedOnly`, the form is read before any page loads,
 *  so PDFium knows only what the /AcroForm lists, and an unlisted field has type 0. */
function fields(doc, listedOnly = false) {
  const out = []
  const info = pdfium.PDFiumExt_OpenFormFillInfo()
  const form = pdfium.PDFiumExt_InitFormFillEnvironment(doc, info)
  for (let i = 0; i < pdfium.FPDF_GetPageCount(doc); i++) {
    const page = pdfium.FPDF_LoadPage(doc, i)
    if (!listedOnly) pdfium.FORM_OnAfterLoadPage(page, form)
    for (let k = 0; k < pdfium.FPDFPage_GetAnnotCount(page); k++) {
      const annot = pdfium.FPDFPage_GetAnnot(page, k)
      if (pdfium.FPDFAnnot_GetSubtype(annot) === WIDGET) {
        out.push({
          name: wide((b, l) => pdfium.FPDFAnnot_GetFormFieldName(form, annot, b, l)),
          value: wide((b, l) => pdfium.FPDFAnnot_GetFormFieldValue(form, annot, b, l)),
          type: pdfium.FPDFAnnot_GetFormFieldType(form, annot),
        })
      }
      pdfium.FPDFPage_CloseAnnot(annot)
    }
    if (!listedOnly) pdfium.FORM_OnBeforeClosePage(page, form)
    pdfium.FPDF_ClosePage(page)
  }
  pdfium.PDFiumExt_ExitFormFillEnvironment(form)
  pdfium.PDFiumExt_CloseFormFillInfo(info)
  return out
}

/** Insert all pages of `src` at the end of `dest`, as the worker's importPages does for fields
 *  without parents: an encrypted source is decrypted first, and the destination is read from a
 *  decrypted copy. */
function insert(dest, src, { password = '', destPassword = '' } = {}) {
  const at = pdfium.FPDF_GetPageCount(dest)
  let doc = load(src, password)
  if (pdfium.EPDF_IsEncrypted(doc)) pdfium.EPDF_RemoveEncryption(doc)
  const count = pdfium.FPDF_GetPageCount(doc)
  const plain = () => {
    if (!pdfium.EPDF_IsEncrypted(dest)) return save(dest)
    const copy = load(save(dest), destPassword)
    pdfium.EPDF_RemoveEncryption(copy)
    return save(copy)
  }
  const fixed = prepareImport(save(doc), undefined, plain)
  if (fixed) doc = load(fixed.bytes)
  const ptr = malloc(count * 4)
  for (let i = 0; i < count; i++) pdfium.pdfium.setValue(ptr + i * 4, i, 'i32')
  assert.ok(pdfium.FPDF_ImportPagesByIndex(dest, doc, ptr, count, at))
  free(ptr)
  pdfium.FPDF_CloseDocument(doc)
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

const utf16 = (s) => `<FEFF${s.split('').map((c) => c.charCodeAt(0).toString(16).padStart(4, '0')).join('')}>`

/** A one-page form, one text field per entry of `names` ([PDF string, value]), plus `extra` objects. */
function form(names, { dr = '', da = '', extra = [] } = {}) {
  const widgets = names.map(([t, v, own = ''], i) => `<< /Type /Annot /Subtype /Widget /FT /Tx /T ${t} /V ${v} /Rect [72 ${700 - i * 30} 300 ${720 - i * 30}] /P 3 0 R /F 4 ${own} >>`)
  const refs = widgets.map((_, i) => `${i + 4} 0 R`).join(' ')
  return pdf([
    `<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [${refs}] ${dr} ${da} >> >>`,
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [${refs}] >>`,
    ...widgets,
    ...extra,
  ])
}

const saved = (doc) => load(joinFields(save(doc)))
const latin1 = (bytes) => Array.from(bytes, (b) => String.fromCharCode(b)).join('')

test('a field whose page was deleted still has its name', () => {
  // Deleting a page leaves its field in the /AcroForm.
  const widget = (page, rest) => `<< /Type /Annot /Subtype /Widget /FT /Tx /Rect [72 600 300 630] /P ${page} 0 R /F 4 ${rest} >>`
  const dest = load(pdf([
    '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R] >> >>',
    '<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [5 0 R] >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [6 0 R] >>',
    widget(3, '/T (Keep) /V (k)'),
    widget(4, '/T (Shared) /V (Base)'),
  ]))
  pdfium.FPDFPage_Delete(dest, 1)
  insert(dest, form([['(Shared)', '(Source)']]))
  assert.deepEqual(fields(saved(dest)).map((f) => `${f.name}=${f.value}`), ['Keep=k', 'Shared_2=Source'])
})

test('a name kept in an object of its own is renamed too', () => {
  const dest = load(form([['(Shared)', '(Base)']]))
  insert(dest, form([['5 0 R', '(Source)']], { extra: ['(Shared)'] }))
  assert.deepEqual(fields(saved(dest)).map((f) => `${f.name}=${f.value}`), ['Shared=Base', 'Shared_2=Source'])
})

test('a PDFDocEncoding name clashes with the same name in UTF-16', () => {
  const dest = load(form([['<FEFF2022>', '(Base)']]))
  insert(dest, form([['<80>', '(Source)']]))
  assert.deepEqual(fields(saved(dest)).map((f) => `${f.name}=${f.value}`), ['•=Base', '•_2=Source'])
})

test('an inserted font that has another font’s name gets a new one', () => {
  const font = (base) => `<< /Type /Font /Subtype /Type1 /BaseFont /${base} >>`
  const dest = load(form([['(A)', '(Base)']], { dr: '/DR << /Font << /F1 5 0 R >> >>', da: '/DA (/F1 12 Tf 0 g)', extra: [font('Helvetica')] }))
  insert(dest, form([['(B)', '(Source)', '/DA (/F1 10 Tf 0 g)']], { dr: '/DR << /Font << /F1 5 0 R /Helv 6 0 R >> >>', da: '/DA (/F1 12 Tf 0 g)', extra: [font('Courier'), font('Helvetica')] }))
  const out = latin1(joinFields(save(dest)))
  const fontRef = (name) => new RegExp(`/${name}\\s+(\\d+) 0 R`).exec(out)?.[1]
  const baseOf = (num) => new RegExp(`(?:^|\\n)${num} 0 obj\\s*<<[^>]*/BaseFont\\s*/(\\w+)`).exec(out)?.[1]
  assert.equal(baseOf(fontRef('F1')), 'Helvetica')
  assert.equal(baseOf(fontRef('F1_2')), 'Courier')
  assert.ok(out.includes('(/F1_2 10 Tf 0 g)'), 'the inserted field’s /DA still names the document’s font')
  assert.ok(!out.includes('Writan'), 'the saved file still has the temporary mark')
})

test('after the inserted pages are deleted, a save leaves the form alone', () => {
  // An XFA form whose own field isn't listed: only inserted fields join the form.
  const dest = load(pdf([
    '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [] /XFA 5 0 R >> >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R] >>',
    '<< /Type /Annot /Subtype /Widget /FT /Tx /T (Old) /Rect [72 600 300 630] /P 3 0 R >>',
    '<< /Length 0 >>\nstream\n\nendstream',
  ]))
  insert(dest, form([['(B)', '(Source)']]))
  pdfium.FPDFPage_Delete(dest, 1)
  const bytes = save(dest)
  assert.equal(joinFields(bytes), bytes)
})

test('a file with many objects still saves', () => {
  const objects = ['', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>']
  for (let i = 0; i < 140000; i++) objects.push(`<< /N ${i} >>`)
  objects[0] = `<< /Type /Catalog /Pages 2 0 R /Extra [${objects.slice(3).map((_, i) => `${i + 4} 0 R`).join(' ')}] >>`
  const dest = load(pdf(objects))
  insert(dest, form([['(B)', '(Source)']]))
  assert.deepEqual(fields(saved(dest), true).map((f) => `${f.name}=${f.value}`), ['B=Source'])
})

// Names: any text without NUL, written as UTF-16, or literally when it's printable ASCII. PDFium
// doesn't count a widget with an empty name as a field at all.
const name = map(tuple(unicode(6), bool()), ([s, literal]) => {
  const text = s.replace(/\0/g, '') || 'x'
  return { text, pdf: literal && /^[\x20-\x7e]*$/.test(text) ? `(${text.replace(/[\\()]/g, '\\$&')})` : utf16(text) }
})
const unique = (names) => [...new Map(names.map((n) => [n.text, n])).values()]

property('inserted fields keep their own names and values, and the /AcroForm lists them', tuple(array(name, 4, 1), array(name, 4, 1), array(name, 4, 1)), (groups) => {
  const [first, ...rest] = groups.map(unique)
  const value = (g, i) => `(g${g}v${i})`
  const dest = load(form(first.map((n, i) => [n.pdf, value(0, i)])))
  rest.forEach((names, g) => insert(dest, form(names.map((n, i) => [n.pdf, value(g + 1, i)]))))
  const out = saved(dest)
  const all = fields(out)
  assert.equal(all.length, first.length + rest.reduce((n, names) => n + names.length, 0))
  assert.equal(new Set(all.map((f) => f.name)).size, all.length, `two fields share a name: ${all.map((f) => JSON.stringify(f.name)).join(' ')}`)
  assert.deepEqual(all.map((f) => f.value), [first, ...rest].flatMap((names, g) => names.map((_, i) => value(g, i).slice(1, -1))))
  assert.deepEqual(fields(out, true).filter((f) => f.type <= 0), [], 'the /AcroForm doesn’t list every field')
}, { cases: 40 })

test('top fields that share a name in the inserted file stay one field', () => {
  const dest = load(form([['(Shared)', '(Base)']]))
  insert(dest, form([['(Shared)', '(Source)'], ['(Shared)', '(Source)']]))
  const out = saved(dest)
  assert.deepEqual(fields(out).map((f) => `${f.name}=${f.value}`), ['Shared=Base', 'Shared_2=Source', 'Shared_2=Source'])
  assert.deepEqual(fields(out, true).filter((f) => f.type <= 0), [])
})

test('encrypted forms keep their own fields', () => {
  /** The file, saved with the password `pw`. */
  const lock = (bytes) => {
    const doc = load(bytes)
    assert.ok(pdfium.EPDF_SetEncryption(doc, 'pw', 'owner', -1))
    return save(doc)
  }
  const widget = (page, rest) => `<< /Type /Annot /Subtype /Widget /FT /Tx /Rect [72 600 300 630] /P ${page} 0 R /F 4 ${rest} >>`
  const dest = load(lock(pdf([
    '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R] /DA (/Helv 0 Tf 0 g) >> >>',
    '<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [5 0 R] >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [6 0 R] >>',
    widget(3, '/T (Keep) /V (k)'),
    widget(4, '/T (Shared) /V (Base)'),
  ])), 'pw')
  // The deleted page's field is left only in the /AcroForm, where its name is encrypted.
  pdfium.FPDFPage_Delete(dest, 1)
  insert(dest, lock(form([['(Shared)', '(Source)'], ['(Keep)', '(Source 2)']], { da: '/DA (/Helv 0 Tf 0 g)' })), { password: 'pw', destPassword: 'pw' })
  const bytes = joinFields(save(dest))
  assert.ok(latin1(bytes).includes('/Encrypt'), 'the document lost its password')
  const out = load(bytes, 'pw')
  assert.deepEqual(fields(out).map((f) => `${f.name}=${f.value}`), ['Keep=k', 'Shared_2=Source', 'Keep_2=Source 2'])
  assert.deepEqual(fields(out, true).filter((f) => f.type <= 0), [])
})

test('renamed fonts don’t rename each other in a /DA', () => {
  const font = (base) => `<< /Type /Font /Subtype /Type1 /BaseFont /${base} >>`
  const dest = load(form([['(A)', '(Base)']], { dr: '/DR << /Font << /F1 5 0 R /F1_2 6 0 R >> >>', extra: [font('Helvetica'), font('Symbol')] }))
  insert(dest, form([['(B)', '(Source)', '/DA (/F1 10 Tf 0 g)'], ['(C)', '(Other)', '/DA (/F1_2 9 Tf 0 g)']], { dr: '/DR << /Font << /F1 6 0 R /F1_2 7 0 R >> >>', extra: [font('Courier'), font('Times-Roman')] }))
  const out = latin1(joinFields(save(dest)))
  const baseOf = (name) => new RegExp(`(?:^|\\n)${new RegExp(`/${name}\\s+(\\d+) 0 R`).exec(out)?.[1]} 0 obj\\s*<<[^>]*/BaseFont\\s*/([\\w-]+)`).exec(out)?.[1]
  const da = (field) => new RegExp(`/T\\s*\\(${field}\\)[^>]*?/DA\\s*\\(([^)]*)\\)|/DA\\s*\\(([^)]*)\\)[^>]*?/T\\s*\\(${field}\\)`).exec(out)?.slice(1).find(Boolean)
  assert.equal(baseOf(da('B').split(' ')[0].slice(1)), 'Courier', da('B'))
  assert.equal(baseOf(da('C').split(' ')[0].slice(1)), 'Times-Roman', da('C'))
})

test('a filled-in form loses its XFA copy of the answers, and nothing else', () => {
  const xfa = '<< /OldAnswers true /Length 20 >>\nstream\n<xfa>old answer</xfa>\nendstream'
  // The /AcroForm in the catalog, and as an object of its own; names in the array with brackets in them.
  for (const own of [false, true]) {
    const acro = '<< /Fields [4 0 R] /XFA [(da\\)ta >>) 5 0 R (end) 5 0 R] /DA (/Helv 0 Tf 0 g /XFA) >>'
    const doc = load(pdf([
      `<< /Type /Catalog /Pages 2 0 R /AcroForm ${own ? '6 0 R' : acro}${own ? ' /NeedsRendering true' : ''} /Lang (en) >>`,
      '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
      '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R] >>',
      '<< /Type /Annot /Subtype /Widget /FT /Tx /T (Name) /V (New) /Rect [72 600 300 630] /P 3 0 R /F 4 >>',
      xfa,
      acro,
    ]))
    assert.equal(pdfium.FPDF_GetFormType(doc), own ? 2 : 3)
    const bytes = save(doc)
    // PDFium compresses the stream, so its dictionary marks it.
    assert.ok(latin1(bytes).includes('/OldAnswers'))
    dropXfa(bytes)
    const out = bytes.subarray(0, compact(bytes))
    assert.ok(!latin1(out).includes('/OldAnswers'), 'the old answers are still in the file')
    assert.ok(latin1(out).includes('/Helv 0 Tf 0 g /XFA)'))
    assert.ok(!latin1(out).includes('NeedsRendering'))
    const saved = load(out)
    assert.equal(pdfium.FPDF_GetFormType(saved), 1)
    assert.deepEqual(fields(saved, true).map((f) => `${f.name}=${f.value}`), ['Name=New'])
  }
})

test('a form that’s only XFA keeps it', () => {
  const doc = load(pdf([
    '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [] /XFA 4 0 R >> /NeedsRendering true >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>',
    '<< /Length 11 >>\nstream\n<xfa></xfa>\nendstream',
  ]))
  const bytes = save(doc)
  const before = bytes.slice()
  dropXfa(bytes)
  assert.deepEqual(bytes, before)
})
