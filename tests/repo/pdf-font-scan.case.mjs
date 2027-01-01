// scanFonts (src/editors/pdf/engine/fontScan.ts): which fonts from outside a PDF its text needs,
// read from its bytes before PDFium opens it.
import '../properties/ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { inflateSync } from 'node:zlib'
import { classic, encryption, packed } from './pdf-build.mjs'

const { scanFonts } = await import('../../src/editors/pdf/engine/fontScan.ts')
const crypt = await import('../../src/editors/pdf/engine/crypt.ts')
const { letterOf } = await import('../../src/editors/pdf/engine/glyphNames.ts')
const other = await import('../../src/editors/pdf/engine/otherScripts.ts')
const inflate = async (data, limit) => {
  const out = inflateSync(data)
  return out.length > limit ? null : new Uint8Array(out)
}
const scanAll = (pdf) => scanFonts(new Uint8Array(pdf), inflate)
const scan = async (pdf) => (await scanAll(pdf)).wants

const CATALOG = '<< /Type /Catalog /Pages 2 0 R >>'
const PAGES = '<< /Type /Pages /Kids [3 0 R] /Count 1 >>'
const page = (fonts) => `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << ${fonts} >> >> >>`
const arial = (names, descriptor = '/FontDescriptor 5 0 R') =>
  `<< /Type /Font /Subtype /TrueType /BaseFont /Arial ${descriptor} /Encoding << /BaseEncoding /WinAnsiEncoding /Differences [65 ${names}] >> >>`
const DESCRIPTOR = '<< /Type /FontDescriptor /FontName /Arial /Flags 32 >>'
const japanese = (encoding, ordering) =>
  `<< /Type /Font /Subtype /Type0 /BaseFont /HeiseiMin-W3 /Encoding /${encoding} /DescendantFonts [<< /Type /Font /Subtype /CIDFontType0 /BaseFont /HeiseiMin-W3 /CIDSystemInfo << /Registry (Adobe) /Ordering (${ordering}) /Supplement 2 >> >>] >>`

test('a font outside the file is wanted for Cyrillic, Greek and Czech letters, by its name', async () => {
  for (const names of ['/afii10017 /afii10018', '/Alpha /Omega', '/Ccaron /ecaron', '/uni0416']) {
    assert.deepEqual(await scan(classic([CATALOG, PAGES, page('/F 4 0 R'), arial(names), DESCRIPTOR])), [{ charset: 0, face: 'Arial' }], names)
  }
})

test('a ligature is known by the letters in its name', async () => {
  const font = (more = '') => `<< /Type /Font /Subtype /Type1 /BaseFont /ABCDEF+Gotham-Bold ${more} /Encoding << /Differences [2 /f_f_i /o 13 /f_f.alt /f_fi /one.tab /f_unknown] >> >>`
  const found = async (...fonts) => (await scanAll(classic([CATALOG, PAGES, page('/F 4 0 R /G 5 0 R'), ...fonts]))).ligatures
  assert.deepEqual(await found(font(), DESCRIPTOR), new Map([['Gotham-Bold', new Map([[2, 'ffi'], [13, 'ff'], [14, 'ffi'], [16, '']])]]))
  assert.equal((await found(font(), font().replace('f_f_i', '.notdef'))).get('Gotham-Bold').get(2), 'ffi')
  // PDFium asks for them only where the ToUnicode doesn't say.
  assert.deepEqual(await found(font('/ToUnicode 6 0 R'), DESCRIPTOR), new Map([['Gotham-Bold', new Map([[2, 'ffi'], [13, 'ff'], [14, 'ffi']])]]))
  // Another subset of the font, where those codes are something else.
  for (const name of ['f_j', 'odd']) {
    for (const fonts of [[font(), font().replace('f_f_i', name)], [font().replace('f_f_i', name), font()]]) {
      assert.equal((await found(...fonts)).get('Gotham-Bold').get(2), '', name)
    }
  }
  assert.deepEqual(await found(font().replace(/\[.*\]/, '[2 /odd]'), DESCRIPTOR), new Map())
})

test('a ligature its ToUnicode cuts to one letter is known by its name and width, in each subset', async () => {
  const cmap = (codes) => `<< /Length ${codes.length + 32} >>\nstream\n1 beginbfchar ${codes} endbfchar  \nendstream`
  const subset = (glyph, width, map) => `<< /Type /Font /Subtype /Type1 /BaseFont /ABCDEF+Foo /FirstChar 1 /LastChar 2 /Widths [${width} 500] /ToUnicode ${map} 0 R /Encoding << /Differences [1 ${glyph} /h] >> >>`
  const found = async (...fonts) => (await scanAll(classic([CATALOG, PAGES, page('/F 4 0 R /G 5 0 R'), ...fonts, cmap('<01> <0068> <02> <0068>'), cmap('<01> <0069> <02> <0068>')]))).cutLigatures.get('Foo')
  const th = { text: 'Th', width: 1.1 }
  assert.deepEqual(await found(subset('/T_h', 1100, 6), subset('/f_f_i', 800, 7)), new Map([['h', [th]], ['i', [{ text: 'ffi', width: 0.8 }]]]))
  // The same code is a plain letter in the other.
  assert.deepEqual(await found(subset('/T_h', 1100, 6), subset('/h', 500, 6)), new Map([['h', [th]]]))
})

test('an identity-encoded font is known by its ToUnicode', async () => {
  const cmap = (to) => {
    const s = `/CIDInit /ProcSet findresource begin begincmap 1 begincodespacerange <0000> <FFFF> endcodespacerange 2 beginbfchar <0001> <${to[0]}> <0002> <${to[1]}> endbfchar endcmap end`
    return `<< /Length ${s.length} >>\nstream\n${s}\nendstream`
  }
  const font = '<< /Type /Font /Subtype /Type0 /BaseFont /ABCDEF+MS-Gothic /Encoding /Identity-H /ToUnicode 5 0 R /DescendantFonts [<< /Type /Font /Subtype /CIDFontType2 /BaseFont /ABCDEF+MS-Gothic /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> >>] >>'
  assert.deepEqual(await scan(classic([CATALOG, PAGES, page('/F 4 0 R'), font, cmap(['65E5', '3042'])])), [{ charset: 128, face: 'MS-Gothic' }])
  assert.deepEqual(await scan(classic([CATALOG, PAGES, page('/F 4 0 R'), font, cmap(['D55C', 'AE00'])])), [{ charset: 129, face: 'MS-Gothic' }])
  assert.deepEqual(await scan(classic([CATALOG, PAGES, page('/F 4 0 R'), font, cmap(['0416', '0430'])])), [{ charset: 0, face: 'MS-Gothic' }])
  assert.deepEqual(await scan(classic([CATALOG, PAGES, page('/F 4 0 R'), font, cmap(['0041', '0042'])])), [])
})

test('fonts packed in an object stream, with a cross-reference stream', async () => {
  assert.deepEqual(await scan(packed([CATALOG, PAGES, page('/F 4 0 R /J 6 0 R'), arial('/afii10017'), DESCRIPTOR, japanese('UniJIS-UCS2-H', 'Japan1')])), [{ charset: 0, face: 'Arial' }, { charset: 128 }])
})

test('resources a page inherits, forms it draws, and the form’s fonts are looked at', async () => {
  const inherited = '<< /Type /Pages /Kids [3 0 R] /Count 1 /Resources << /Font << /F 4 0 R >> >> >>'
  assert.deepEqual(await scan(classic([CATALOG, inherited, '<< /Type /Page /Parent 2 0 R >>', arial('/afii10017'), DESCRIPTOR])), [{ charset: 0, face: 'Arial' }])
  const form = '<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /Font << /F 4 0 R >> >> /Length 0 >>\nstream\n\nendstream'
  assert.deepEqual(await scan(classic([CATALOG, PAGES, '<< /Type /Page /Parent 2 0 R /Resources << /XObject << /X 6 0 R >> >> >>', arial('/afii10017'), DESCRIPTOR, form])), [{ charset: 0, face: 'Arial' }])
  const acroForm = '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [] /DR << /Font << /J 4 0 R >> >> >> >>'
  // Only when an answer has letters for them: many forms list such fonts and use none.
  assert.deepEqual(await scan(classic([acroForm, PAGES, page(''), japanese('UniGB-UCS2-H', 'GB1')])), [])
  const answered = (v) => acroForm.replace('/Fields []', `/Fields [<< /T (A) /Kids [<< /T (B) /V ${v} >>] >>]`)
  assert.deepEqual(await scan(classic([answered('<FEFF0041>'), PAGES, page(''), japanese('UniGB-UCS2-H', 'GB1')])), [])
  assert.deepEqual(await scan(classic([answered('<FEFF00415C71>'), PAGES, page(''), japanese('UniGB-UCS2-H', 'GB1')])), [{ charset: 134 }])
})

test('an encrypted file with its fonts in an object stream is read', async () => {
  const found = await scanAll(packed([CATALOG, PAGES, page('/F 4 0 R /J 6 0 R'), arial('/afii10017'), DESCRIPTOR, japanese('UniJIS-UCS2-H', 'Japan1')], { encrypt: encryption(crypt) }))
  assert.deepEqual([found.wants, found.unread], [[{ charset: 0, face: 'Arial' }, { charset: 128 }], false])
  assert.equal(typeof (await found.security())?.encryptStream, 'function')
})

test('a wrong cross-reference table, a damaged file and one encrypted another way', async () => {
  // Every offset is off by 7: the objects are found by looking through the file.
  assert.deepEqual(await scan(classic([CATALOG, PAGES, page('/F 4 0 R'), arial('/afii10017'), DESCRIPTOR], { shift: 7 })), [{ charset: 0, face: 'Arial' }])
  const good = classic([CATALOG, PAGES, page('/F 4 0 R'), arial('/afii10017'), DESCRIPTOR]).toString('latin1')
  assert.deepEqual(await scan(Buffer.from(good.replace(/startxref\n\d+/, 'startxref\n3'), 'latin1')), [{ charset: 0, face: 'Arial' }])
  assert.deepEqual(await scan(Buffer.from('%PDF-1.7\nnot a PDF at all')), [])
  assert.deepEqual(await scan(Buffer.alloc(0)), [])
  // What can't be read is said, for PDFium to read instead.
  assert.equal((await scanAll(classic([CATALOG, PAGES, page('/F 4 0 R'), arial('/afii10017'), DESCRIPTOR]))).unread, false)
  assert.equal((await scanAll(Buffer.from('%PDF-1.7\nnot a PDF at all'))).unread, true)
  const cut = packed([CATALOG, PAGES, page('/F 4 0 R'), arial('/afii10017'), DESCRIPTOR]).toString('latin1')
  assert.equal((await scanAll(Buffer.from(cut.slice(0, cut.indexOf('startxref')), 'latin1'))).unread, true, 'no trailer to be found')
  assert.equal((await scanAll(packed([CATALOG, PAGES, page('/F 4 0 R'), arial('/afii10017'), DESCRIPTOR], { trailer: '/Encrypt << /Filter /Other >>' }))).unread, true)
})

test('an object stream that needs itself ends', { timeout: 5000 }, async () => {
  const good = packed([CATALOG, PAGES, page('/F 4 0 R'), arial('/afii10017'), DESCRIPTOR]).toString('latin1')
  // Its length is said to be in object 5, which is packed in it. Padded, so no offset moves.
  const bad = good.replace(/(\/ObjStm.*?\/Filter \/FlateDecode) \/Length \d+/, (all, start) => {
    const swapped = start.replace('/Type /ObjStm', '/Type/ObjStm').replace('/Filter /FlateDecode', '/Filter/FlateDecode')
    return `${swapped}/Length 5 0 R`.padEnd(all.length)
  })
  assert.notEqual(bad, good)
  assert.equal(bad.length, good.length)
  await scan(Buffer.from(bad, 'latin1'))
})

test('a page tree that loops ends', async () => {
  const loop = '<< /Type /Pages /Kids [2 0 R 3 0 R] /Count 1 >>'
  assert.deepEqual(await scan(classic([CATALOG, loop, page('/F 4 0 R'), arial('/afii10017'), DESCRIPTOR])), [{ charset: 0, face: 'Arial' }])
})

test('Arabic is told by its letters or its glyph names, also in a drawing of a note', async () => {
  assert.deepEqual(['afii57415', 'uni0645.init', 'uniFEB3', 'meemfinalarabic', 'lamarabic', 'laminitialarabic', 'lamalefisolatedarabic', 'arabic', 'g12'].map(letterOf), ['ا', 'م', '\ufeb3', 'م', 'ل', 'ل', 'لا', '', ''])
  assert.equal((await scanAll(classic([CATALOG, PAGES, page('/F 4 0 R'), arial('/afii57415'), DESCRIPTOR]))).others, true)
  const note = '<< /Type /Annot /Subtype /FreeText /Rect [0 0 9 9] /AP << /N 5 0 R >> >>'
  const drawing = `<< /Type /XObject /Subtype /Form /BBox [0 0 9 9] /Resources << /Font << /J ${japanese('90ms-RKSJ-H', 'Japan1')} >> >> /Length 0 >>\nstream\n\nendstream`
  assert.deepEqual(await scan(classic([CATALOG, PAGES, `<< /Type /Page /Parent 2 0 R /Annots [4 0 R] >>`, note, drawing])), [{ charset: 128 }])
})

test('an Arabic letter is joined to the letters it touches', () => {
  const codes = new Map([['\ue000', { font: 0, code: 1 }], ['\ue001', { font: 0, code: 2 }], ['\ue002', { font: 0, code: 3 }], ['\ue003', { font: 0, code: 4 }]])
  const fonts = [{ codes: new Map([[1, { text: 'س', width: 500 }], [2, { text: 'ل', width: 500 }], [3, { text: 'ا', width: 500 }], [4, { text: 'م', width: 500 }]]) }]
  const at = (char, x) => ({ char, x, y: 100, dx: 1, dy: 0, em: 20 })
  // "سلام" from the right, then a space and "م" again, away from it.
  const sides = other.joinedSides([[at('\ue003', 100), at('\ue002', 110), at('\ue001', 120), at('\ue000', 130)]], fonts, codes)
  assert.deepEqual([...sides], [['\ue003', [false, false]], ['\ue002', [true, false]], ['\ue001', [true, true]], ['\ue000', [false, true]]])
  const apart = other.joinedSides([[at('\ue001', 100), at('\ue000', 118)]], fonts, codes)
  assert.deepEqual([...apart.values()], [[false, false], [false, false]])
})

const arabicArial = (rest, descriptor = '') => `<< /Type /Font /Subtype /TrueType /BaseFont /Arial ${descriptor} ${rest} >>`

test('a font without a descriptor is saved without one', async () => {
  const file = new Uint8Array(classic([CATALOG, PAGES, page('/F 4 0 R'), arabicArial('/Encoding << /Differences [65 /afii57415] >>')]))
  const { file: shown, undo } = other.withFonts(file, file, await other.otherFonts(file, inflate), [new Uint8Array(8)], undefined)
  assert.match(Buffer.from(shown).toString('latin1'), /\/FontDescriptor \d+ 0 R/)
  const saved = Buffer.from(other.withoutFonts(new Uint8Array(classic([CATALOG, PAGES, page('/F 4 0 R'), arabicArial('/Encoding << /Differences [65 /afii57415] >>', '/FontDescriptor 5 0 R'), DESCRIPTOR])), undo)).toString('latin1')
  assert.ok(!saved.includes('/FontDescriptor 5 0 R'), saved)
})

