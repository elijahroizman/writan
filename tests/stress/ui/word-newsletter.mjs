// A newsletter in two columns never has text under its boxes, however it's typed in: one across both columns, one
// over the section above, one at the top of a page a table goes on on, and two in the other column than their paragraph.
// PDF=… and SHOT=… save the exported PDF and pictures of the pages, to look at.
// node tests/stress/ui/word-newsletter.mjs
import JSZip from 'jszip'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, check, done, TMP } from './harness.mjs'

const px = 9525
const NS = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"'
const text = (n) => 'The council met on Tuesday to look at the plans for the old harbour. '.repeat(n)
const run = (t) => `<w:r><w:t xml:space="preserve">${t}</w:t></w:r>`
const para = (n, box = '') => `<w:p><w:pPr><w:spacing w:after="120"/></w:pPr>${box}${run(text(n))}</w:p>`
let id = 0
const box = ([across, x], [down, y], w, h, wrap) => {
  id++
  return `<w:r><w:drawing><wp:anchor distT="85725" distB="85725" distL="85725" distR="85725" simplePos="0" relativeHeight="${id}" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="${across}"><wp:posOffset>${x * px}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="${down}"><wp:posOffset>${y * px}</wp:posOffset></wp:positionV><wp:extent cx="${w * px}" cy="${h * px}"/>${wrap}<wp:docPr id="${id}" name="Box ${id}"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="${w * px}" cy="${h * px}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="FFE699"/></a:solidFill></wps:spPr><wps:txbx><w:txbxContent><w:p>${run(`Box ${id}`)}</w:p></w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r>`
}
const beside = '<wp:wrapSquare wrapText="bothSides"/>'
const below = '<wp:wrapTopAndBottom/>'
const section = (columns) => `<w:sectPr><w:type w:val="continuous"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1080" w:right="1080" w:bottom="1080" w:left="1080" w:header="500" w:footer="500"/><w:cols w:num="${columns}" w:space="500"/></w:sectPr>`
const ends = (columns) => `<w:p><w:pPr>${section(columns)}</w:pPr></w:p>`
const row = (a, b, head = '') => `<w:tr><w:trPr>${head}</w:trPr>${[a, b].map((t) => `<w:tc><w:tcPr><w:tcW w:w="2300" w:type="dxa"/></w:tcPr><w:p>${run(t)}</w:p></w:tc>`).join('')}</w:tr>`
const rows = Array.from({ length: 26 }, (_, i) => row(`Day ${i + 1}`, 'The library opens an hour later on Fridays'))
const table = `<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2300"/><w:gridCol w:w="2300"/></w:tblGrid>${row('Date', 'What is on', '<w:tblHeader/>')}${rows.join('')}</w:tbl>`
const body = [
  para(3), ends(1),
  para(7), para(6, box(['page', 300], ['page', 330], 220, 150, beside)), para(9), ends(2),
  para(5, box(['page', 380], ['paragraph', -40], 160, 110, beside)), ends(1),
  para(8), para(7, box(['column', 340], ['paragraph', -180], 200, 130, beside)), table,
  para(5, box(['margin', 0], ['margin', 0], 260, 110, below)), para(8), para(6, box(['column', -120], ['paragraph', 240], 170, 100, beside)), para(9), para(12), para(9),
  section(2),
]
const zip = new JSZip()
zip.file('[Content_Types].xml', '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>')
zip.file('_rels/.rels', '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>')
zip.file('word/document.xml', `<w:document ${NS}><w:body>${body.join('')}</w:body></w:document>`)
mkdirSync(TMP, { recursive: true })
const file = join(TMP, 'newsletter.docx')
writeFileSync(file, await zip.generateAsync({ type: 'nodebuffer' }))

const { browser, page, logs } = await launch({ viewport: { width: 1400, height: 1200 } })
await start(page)
await open(page, file)
await page.locator('.docx-page').first().waitFor()
await page.getByText('Box 1', { exact: true }).waitFor()

/** Each page's text and boxes as they're drawn: [x, y, width, text] and [x, y, width, height]. */
const drawn = () => page.evaluate(() => {
  const { doc, sizes } = window.__docxEditor
  return sizes.map((_, n) => {
    const { items } = JSON.parse(doc.paintStandalone(n))
    const boxed = (i) => i.t === 'group' && JSON.stringify(i.items).includes('"Box ')
    return {
      texts: items.filter((i) => i.t === 'text' && i.text.trim()).map((i) => [i.x, i.y, i.w, i.text]),
      boxes: items.filter(boxed).map((i) => [i.x, i.y, i.w, i.h]),
    }
  })
})
const under = (pages, slack = 0) => pages.flatMap(({ texts, boxes }, n) => texts.filter(([x, y, w, t]) => boxes.some(([bx, by, bw, bh]) => x < bx + bw - slack && x + w * (t.trimEnd().length / t.length) > bx + slack && y - 8 < by + bh - slack && y > by + slack)).map((t) => [n + 1, ...t]))
const pages = await drawn()
check('its five boxes are on the pages, and the table goes on under one', pages.flatMap((p) => p.boxes).length === 5 && pages.flatMap((p) => p.texts).filter((t) => t[3] === 'Date').length > 1, JSON.stringify(pages.map((p) => p.boxes)))
check('no text is under a box', under(pages, 1).length === 0, JSON.stringify(under(pages, 1).slice(0, 5)))

// Typing at the top moves everything along, and it still holds.
await page.locator('.docx-page').first().click({ position: { x: 200, y: 90 } })
await page.keyboard.type('More news from the harbour, which takes a few lines more. '.repeat(6))
await page.waitForTimeout(300)
check('nor after typing', under(await drawn(), 1).length === 0, JSON.stringify(under(await drawn(), 1).slice(0, 5)))

await page.evaluate(() => {
  window.__fake.savePath = '/fake/newsletter.pdf'
  window.__fake.emit('menu', 'export-pdf')
})
await page.waitForFunction(() => window.__fake.files.has('/fake/newsletter.pdf'), null, { timeout: 60000 })
const size = await page.evaluate(() => window.__fake.files.get('/fake/newsletter.pdf').length)
check('it exports to a PDF', size > 1000, `${size} bytes`)
if (process.env.PDF) writeFileSync(process.env.PDF, Buffer.from(await page.evaluate(() => Array.from(window.__fake.files.get('/fake/newsletter.pdf')))))
if (process.env.SHOT) for (let i = 0; i < pages.length; i++) await page.locator(`.docx-page[data-page-index="${i}"]`).screenshot({ path: `${process.env.SHOT}-${i + 1}.png` })

await done(browser, logs)
