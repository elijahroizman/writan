// What a Word document draws outside its text's own letters: shadows and glows, table borders and page
// borders made of pictures. They show on the page, and go into the PDF and to the printer with it.
import JSZip from 'jszip'
import { check, done, launch, open, start } from './harness.mjs'

const types = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml'
const W14 = 'http://schemas.microsoft.com/office/word/2010/wordml'
const side = (el, attrs) => ['top', 'left', 'bottom', 'right'].map((s) => `<w:${s} ${attrs}/>`).join('').replace(/^|$/g, (_, at) => (at ? `</w:${el}>` : `<w:${el}>`))
/** A Word file with a table and a line of text, whose letters have `rpr`, on a page with `borders`. */
async function docx(rpr, borders) {
  const zip = new JSZip()
  zip.file('[Content_Types].xml', `<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="${types}"/></Types>`)
  zip.file('_rels/.rels', '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>')
  zip.file('word/document.xml', `<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:w14="${W14}"><w:body><w:p><w:r><w:rPr><w:sz w:val="72"/>${rpr}</w:rPr><w:t>Shadowed</w:t></w:r></w:p><w:tbl><w:tblPr>${side('tblBorders', 'w:val="single" w:sz="12" w:color="12AB34"')}</w:tblPr><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/><w:sectPr>${borders}</w:sectPr></w:body></w:document>`)
  return [...(await zip.generateAsync({ type: 'uint8array' }))]
}
const shadow = '<w14:shadow w14:blurRad="50800" w14:dist="76200" w14:dir="2700000"><w14:srgbClr w14:val="CC0000"/></w14:shadow>'
const files = [
  ['/docs/looks.docx', await docx(shadow, side('pgBorders', 'w:val="hearts" w:sz="20" w:space="10"'))],
  ['/docs/plain.docx', await docx('', '')],
]

const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate((files) => {
    window.print = () => {}
    for (const [path, bytes] of files) window.__fake.files.set(path, Object.assign(new Uint8Array(bytes), { mtime: 1 }))
  }, files)
  /** What's drawn in `root` in these colors, and the shadow of its text. */
  const looks = (root) => page.waitForFunction((root) => {
    const el = document.querySelector(root)
    const text = [...(el?.querySelectorAll('text, tspan, span') ?? [])].find((t) => t.textContent === 'Shadowed')
    if (!text) return null
    const seen = (n) => n.getClientRects().length > 0 && getComputedStyle(n).visibility === 'visible'
    const line = (n) => ['Top', 'Left'].some((s) => getComputedStyle(n)[`border${s}Color`] === 'rgb(18, 171, 52)' && parseFloat(getComputedStyle(n)[`border${s}Width`]) > 0)
    return {
      shadow: getComputedStyle(text).textShadow,
      table: [...el.querySelectorAll('.ln-h, .ln-v')].filter((n) => seen(n) && line(n)).length,
      hearts: [...el.querySelectorAll('path[fill="#dd2233"]')].filter(seen).length,
    }
  }, root, { timeout: 15000 }).then((h) => h.jsonValue())

  const pdfs = []
  for (const [path] of files) {
    await open(page, path)
    const shown = await looks('.view[data-active="true"] .docx-page-content')
    await page.evaluate(() => window.__fake.emit('menu', 'print'))
    await page.emulateMedia({ media: 'print' })
    const printed = await looks('#print-root')
    await page.emulateMedia({ media: 'screen' })
    const plain = path.includes('plain')
    for (const [where, l] of [['on the page', shown], ['in print', printed]]) {
      check(`${path} ${where}: its table's borders`, l.table === 4, JSON.stringify(l))
      check(`${path} ${where}: ${plain ? 'no' : 'its'} shadow and page border`, plain ? l.shadow === 'none' && !l.hearts : l.shadow.includes('rgb(204, 0, 0)') && l.hearts === 1, JSON.stringify(l))
    }
    await page.evaluate(() => { window.__fake.savePath = '/docs/out.pdf'; window.__fake.files.delete('/docs/out.pdf'); window.__fake.emit('menu', 'export-pdf') })
    await page.waitForFunction(() => window.__fake.files.has('/docs/out.pdf'), null, { timeout: 60000 })
    pdfs.push(await page.evaluate(() => (new TextDecoder('latin1').decode(window.__fake.files.get('/docs/out.pdf')).match(/\/Subtype\s*\/Image/g) ?? []).length))
  }
  check('the PDF has the shadow, as a picture under the text', pdfs[0] > 0 && pdfs[1] === 0, JSON.stringify(pdfs))
} finally {
  await done(browser, logs)
}
