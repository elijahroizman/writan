// A PDF whose page has every kind of comment, and a reader of the marks in what Writan saves of it.
import '../../properties/ts-loader.mjs'
import assert from 'node:assert/strict'

const { decodeString, entries, parse, scanDict, get } = await import('../../../src/editors/pdf/engine/relink.ts')

// ── A page with every kind of comment

export const mark = (type, rect, body) => `<< /Type /Annot /Subtype /${type} /Rect [${rect.join(' ')}] /P 3 0 R ${body} >>`
const RICH = '/RC (<?xml version="1.0"?><body xmlns="http://www.w3.org/1999/xhtml"><p>Is this <b>right</b>?</p></body>)'
/** By object number, from 5. Most have no /NM, as in files from many apps. */
const MARKS = {
  5: mark('Text', [500, 700, 520, 720], `/F 28 /T (Ada) /Contents (Is this right?\\rPlease check.) /M (D:20260301100000+02'00') ${RICH} /Popup 6 0 R /C [1 0.8 0]`),
  6: mark('Popup', [612, 600, 792, 720], '/F 28 /Parent 5 0 R /Open false'),
  7: mark('Text', [500, 700, 520, 720], '/F 28 /T (Grace) /Contents (Yes, checked.) /IRT 5 0 R /RT /R'),
  8: mark('Text', [500, 700, 520, 720], '/F 28 /T (Ada) /Contents (Thanks!) /IRT 7 0 R'),
  9: mark('Text', [500, 700, 520, 720], '/F 30 /T (Ada) /Contents (Accepted set by Ada) /IRT 7 0 R /State (Accepted) /StateModel (Review)'),
  10: mark('Highlight', [72, 700, 272, 720], '/F 4 /NM (hl) /T (Ada) /Contents (Shorten this) /C [1 1 0] /QuadPoints [72 720 272 720 72 700 272 700] /Popup 11 0 R'),
  11: mark('Popup', [612, 500, 792, 620], '/Parent 10 0 R'),
  12: mark('Text', [72, 700, 92, 720], '/F 28 /T (Grace) /Contents (How much?) /IRT 10 0 R'),
  13: mark('Text', [100, 600, 120, 620], '/F 156 /T (Ada) /Contents (Locked in place)'),
  14: mark('Text', [200, 600, 220, 620], '/F 540 /T (Ada) /Contents (Locked words)'),
  15: mark('Text', [300, 600, 320, 620], '/F 92 /T (Ada) /Contents (Only to read)'),
  16: mark('Text', [400, 600, 420, 620], '/F 28 /T (Ada) /Contents (Leave me)'),
  // Nobody can change this one in Writan, and showing it mustn't either.
  18: mark('Redact', [100, 300, 200, 320], '/F 4 /Contents (Hide this) /IC [0 0 0]'),
  17: mark('Text', [500, 60, 520, 80], '/F 28 /T (Ada) /Contents (At the bottom)'),
}
export const nums = Object.keys(MARKS).map(Number)
const DIRECT = mark('Text', [500, 400, 520, 420], '/F 28 /T (Ada) /Contents (In the list \\(itself\\))')
const objects = [
  '<< /Type /Catalog /Pages 2 0 R >>',
  '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
  `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Annots [${nums.map((n) => `${n} 0 R`).join(' ')} ${DIRECT}] >>`,
  '<< /Length 21 >>\nstream\n0 0 1 rg 9 9 9 9 re f\nendstream',
  ...Object.values(MARKS),
]
/** A file with these objects, numbered from 1, the catalog first, as Latin-1 text. */
export function makePdf(objects) {
  let pdf = '%PDF-1.7\n'
  const at = objects.map((o, i) => {
    const from = pdf.length
    pdf += `${i + 1} 0 obj\n${o}\nendobj\n`
    return from
  })
  const xref = pdf.length
  return `${pdf}xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${at.map((n) => `${String(n).padStart(10, '0')} 00000 n \n`).join('')}trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
}
/** The file, as Latin-1 text. */
export const commentsPdf = makePdf(objects)

// ── Reading what was saved

/** A dictionary by key, its strings decoded, and its spacing and numbers evened out. */
const plain = (d) =>
  Object.fromEntries(
    [...entries(d)].map(([key, [, from, to]]) => {
      const text = d.text.slice(from, to).trim()
      return [key, /^(\(|<(?!<))/.test(text) ? decodeString(text) : text.replace(/\s+/g, ' ').replace(/ ?([[\]<>/()]) ?/g, '$1').replace(/\d*\.\d+/g, (n) => Number(Number(n).toFixed(4)))]
    }),
  )
/** The marks on a page, by object number. */
export function marksIn(bytes, index = 0) {
  const p = parse(bytes)
  const page = p.dictOf(p.pages()[index])
  const refs = p.listOf(get(page, 'Annots')).filter((n) => p.dictOf(n))
  return new Map(refs.map((n) => [n, plain(p.dictOf(n))]))
}
export const ORIGINAL = marksIn(Uint8Array.from(Buffer.from(commentsPdf, 'latin1')))
/** The one kept in the list, which PDFium makes an object. */
export const IN_LIST = plain(scanDict(Buffer.from(DIRECT, 'latin1'), 0, DIRECT.length))
/** Every mark but the ones in `touched` is as it was in the file. */
export function untouched(marks, touched, listed = true) {
  if (listed) assert.deepEqual([...marks.values()].find((m) => m.Contents === IN_LIST.Contents), IN_LIST)
  for (const n of nums) if (!touched.includes(n)) assert.deepEqual(marks.get(n), ORIGINAL.get(n), `mark ${n} changed`)
}
