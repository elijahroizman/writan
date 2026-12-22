// scanFonts (src/editors/pdf/engine/fontScan.ts): which fonts from outside a PDF its text needs,
// read from its bytes before PDFium opens it.
import '../properties/ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { deflateSync, inflateSync } from 'node:zlib'

const { scanFonts } = await import('../../src/editors/pdf/engine/fontScan.ts')
const inflate = async (data, limit) => {
  const out = inflateSync(data)
  return out.length > limit ? null : new Uint8Array(out)
}
const scan = (pdf) => scanFonts(new Uint8Array(pdf), inflate)

/** A PDF with a classic cross-reference table. `objects[i]` is object i + 1; `shift` moves every offset in it. */
function classic(objects, { shift = 0, trailer = '' } = {}) {
  let out = '%PDF-1.7\n'
  const offsets = objects.map((o, i) => {
    const at = out.length
    out += `${i + 1} 0 obj\n${o}\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((o) => `${String(o + shift).padStart(10, '0')} 00000 n \n`).join('')}`
  return Buffer.from(`${out}trailer\n<< /Size ${objects.length + 1} /Root 1 0 R ${trailer} >>\nstartxref\n${xref}\n%%EOF\n`, 'latin1')
}

/**
 * A PDF 1.5 file: objects 1 and 2 in the open, the rest packed in an object stream, and a
 * cross-reference stream with a PNG Up predictor.
 */
function packed(objects, { trailer = '' } = {}) {
  const loose = objects.slice(0, 2)
  const inside = objects.slice(2)
  let head = ''
  let body = ''
  inside.forEach((o, i) => {
    head += `${i + 3} ${body.length} `
    body += `${o}\n`
  })
  const data = deflateSync(Buffer.from(head + body, 'latin1'))
  const streamNum = objects.length + 1
  const xrefNum = objects.length + 2
  let out = '%PDF-1.7\n'
  const at = []
  loose.forEach((o, i) => {
    at[i + 1] = out.length
    out += `${i + 1} 0 obj\n${o}\nendobj\n`
  })
  at[streamNum] = out.length
  out += `${streamNum} 0 obj\n<< /Type /ObjStm /N ${inside.length} /First ${head.length} /Filter /FlateDecode /Length ${data.length} >>\nstream\n${data.toString('latin1')}\nendstream\nendobj\n`
  at[xrefNum] = out.length
  const rows = []
  for (let n = 0; n <= xrefNum; n++) {
    if (n === 0) rows.push([0, 0, 0])
    else if (n >= 3 && n < streamNum) rows.push([2, streamNum, n - 3])
    else rows.push([1, at[n], 0])
  }
  // Each row: type (1 byte), offset (4 bytes), index (2 bytes), after a PNG Up filter byte.
  const raw = rows.map((r) => [r[0], (r[1] >>> 24) & 255, (r[1] >>> 16) & 255, (r[1] >>> 8) & 255, r[1] & 255, (r[2] >> 8) & 255, r[2] & 255])
  const up = raw.flatMap((row, y) => [2, ...row.map((v, x) => (v - (y ? raw[y - 1][x] : 0)) & 255)])
  const xref = deflateSync(Buffer.from(up))
  out += `${xrefNum} 0 obj\n<< /Type /XRef /Size ${xrefNum + 1} /W [1 4 2] /Root 1 0 R ${trailer} /Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 7 >> /Length ${xref.length} >>\nstream\n${xref.toString('latin1')}\nendstream\nendobj\n`
  return Buffer.from(`${out}startxref\n${at[xrefNum]}\n%%EOF\n`, 'latin1')
}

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

test('Western European letters, an embedded font and a symbol font want nothing', async () => {
  assert.deepEqual(await scan(classic([CATALOG, PAGES, page('/F 4 0 R'), arial('/eacute /Scaron /mu /Lslash'), DESCRIPTOR])), [])
  assert.deepEqual(await scan(classic([CATALOG, PAGES, page('/F 4 0 R'), arial('/afii10017'), '<< /Type /FontDescriptor /FontName /Arial /FontFile2 6 0 R >>', '<< /Length 0 >>\nstream\n\nendstream'])), [])
  assert.deepEqual(await scan(classic([CATALOG, PAGES, page('/F 4 0 R'), '<< /Type /Font /Subtype /Type1 /BaseFont /Symbol /Encoding << /Differences [65 /Alpha] >> >>'])), [])
  assert.deepEqual(await scan(classic([CATALOG, PAGES, page('/F 4 0 R'), '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>'])), [])
})

test('East Asian fonts are known by their CMap or ordering', async () => {
  const charset = async (encoding, ordering) => (await scan(classic([CATALOG, PAGES, page('/F 4 0 R'), japanese(encoding, ordering)])))[0]
  assert.deepEqual(await charset('90ms-RKSJ-H', 'Japan1'), { charset: 128 })
  assert.deepEqual(await charset('UniGB-UCS2-H', 'GB1'), { charset: 134 })
  assert.deepEqual(await charset('UniCNS-UCS2-H', 'CNS1'), { charset: 136 })
  assert.deepEqual(await charset('UniKS-UCS2-H', 'Korea1'), { charset: 129 })
  assert.deepEqual(await charset('Identity-H', 'Japan1'), { charset: 128 })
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
  assert.deepEqual(await scan(classic([acroForm, PAGES, page(''), japanese('UniGB-UCS2-H', 'GB1')])), [{ charset: 134 }])
})

test('a wrong cross-reference table, a damaged file and an encrypted one', async () => {
  // Every offset is off by 7: the objects are found by looking through the file.
  assert.deepEqual(await scan(classic([CATALOG, PAGES, page('/F 4 0 R'), arial('/afii10017'), DESCRIPTOR], { shift: 7 })), [{ charset: 0, face: 'Arial' }])
  const good = classic([CATALOG, PAGES, page('/F 4 0 R'), arial('/afii10017'), DESCRIPTOR]).toString('latin1')
  assert.deepEqual(await scan(Buffer.from(good.replace(/startxref\n\d+/, 'startxref\n3'), 'latin1')), [{ charset: 0, face: 'Arial' }])
  assert.deepEqual(await scan(Buffer.from('%PDF-1.7\nnot a PDF at all')), [])
  assert.deepEqual(await scan(Buffer.alloc(0)), [])
  // An encrypted file's object streams can't be read here; its names can.
  assert.deepEqual(await scan(packed([CATALOG, PAGES, page('/F 4 0 R'), arial('/afii10017'), DESCRIPTOR], { trailer: '/Encrypt << /Filter /Standard >>' })), [])
  assert.deepEqual(await scan(classic([CATALOG, PAGES, page('/F 4 0 R'), japanese('90ms-RKSJ-H', 'Japan1')], { trailer: '/Encrypt << /Filter /Standard >>' })), [{ charset: 128 }])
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

test('a cross-reference stream of empty rows ends', { timeout: 5000 }, async () => {
  const good = packed([CATALOG, PAGES, page('/F 4 0 R'), arial('/afii10017'), DESCRIPTOR]).toString('latin1')
  assert.deepEqual(await scan(Buffer.from(good.replace('/W [1 4 2]', '/W [0 0 0]').replace(/\/Size \d+/, '/Size 999999999999'), 'latin1')), [])
})

test('a page tree that loops ends', async () => {
  const loop = '<< /Type /Pages /Kids [2 0 R 3 0 R] /Count 1 >>'
  assert.deepEqual(await scan(classic([CATALOG, loop, page('/F 4 0 R'), arial('/afii10017'), DESCRIPTOR])), [{ charset: 0, face: 'Arial' }])
})
