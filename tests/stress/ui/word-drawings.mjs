// Text boxes, shapes and floating pictures in a Word document are selected with a click, dragged,
// sized, nudged, cut, copied, pasted and deleted, and undo takes each back.
// node tests/stress/ui/word-drawings.mjs
import JSZip from 'jszip'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, check, done, TMP } from './harness.mjs'

const px = 9525
const NS = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"'
const WORDS = 'The council met on Tuesday to look at the plans for the old harbour. '.repeat(9)
const box = (id, x, y, w, h, text) => `<w:r><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="${id}" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>${x * px}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>${y * px}</wp:posOffset></wp:positionV><wp:extent cx="${w * px}" cy="${h * px}"/><wp:wrapSquare wrapText="bothSides"/><wp:docPr id="${id}" name="Box ${id}"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="${w * px}" cy="${h * px}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="DCE6F1"/></a:solidFill><a:ln w="9525"><a:solidFill><a:srgbClr val="1F497D"/></a:solidFill></a:ln></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>${text}</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r>`
const para = (content = '') => `<w:p>${content}<w:r><w:t xml:space="preserve">${WORDS}</w:t></w:r></w:p>`
const zip = new JSZip()
zip.file('[Content_Types].xml', '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>')
zip.file('_rels/.rels', '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>')
zip.file('word/document.xml', `<w:document ${NS}><w:body>${para(box(1, 220, 20, 160, 80, 'First box'))}${para()}${para()}${para()}${para()}${para()}${para()}${para()}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/></w:sectPr></w:body></w:document>`)
mkdirSync(TMP, { recursive: true })
const file = join(TMP, 'drawings.docx')
writeFileSync(file, await zip.generateAsync({ type: 'nodebuffer' }))

// The first box again, with a gradient and a soft shadow.
const looks = `<a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="FF0000"/></a:gs><a:gs pos="100000"><a:srgbClr val="0000FF"/></a:gs></a:gsLst><a:lin ang="0"/></a:gradFill><a:effectLst><a:outerShdw blurRad="76200" dist="57150" dir="2700000"><a:srgbClr val="000000"/></a:outerShdw></a:effectLst>`
zip.file('word/document.xml', (await zip.file('word/document.xml').async('string')).replace(/<a:solidFill><a:srgbClr val="DCE6F1"\/><\/a:solidFill>/, looks))
// The same text with more of them: a pattern with soft edges, and a reflection.
const more = [[2, '<a:pattFill prst="ltUpDiag"><a:fgClr><a:srgbClr val="1F497D"/></a:fgClr><a:bgClr><a:srgbClr val="FFFFFF"/></a:bgClr></a:pattFill>', '<a:softEdge rad="63500"/>'], [3, '<a:solidFill><a:srgbClr val="4F81BD"/></a:solidFill>', '<a:innerShdw blurRad="63500" dist="38100" dir="2700000"><a:srgbClr val="000000"/></a:innerShdw><a:reflection stA="50000" endPos="40000" dir="5400000" sy="-100000" algn="bl" rotWithShape="0"/>']]
const plainFill = '<a:solidFill><a:srgbClr val="DCE6F1"/></a:solidFill>'
const effects = more.map(([id, fill, effect]) => box(id, 10 + id * 20, 200 * (id - 1), 160, 80, `Box ${id}`).replace(`Box ${id}</w:t></w:r>`, `Box ${id}</w:t></w:r><w:hyperlink w:anchor="there"><w:r><w:t>, linked</w:t></w:r></w:hyperlink>`).replace(plainFill, fill).replace('</wps:spPr>', `<a:effectLst>${effect}</a:effectLst></wps:spPr>`))
zip.file('word/document.xml', (await zip.file('word/document.xml').async('string')).replace('<w:body>', `<w:body>${effects.map((b) => `<w:p>${b}</w:p>`).join('')}`))
const colorful = join(TMP, 'drawing-looks.docx')
writeFileSync(colorful, await zip.generateAsync({ type: 'nodebuffer' }))

const { browser, page, logs } = await launch({ viewport: { width: 1400, height: 1200 } })
await start(page)
await open(page, file)
await page.locator('.docx-page').first().waitFor()
await page.getByText('First box').waitFor()

/** The selected drawing's page and box there, rounded, as the engine has it. */
const frame = () => page.evaluate(() => window.__docxEditor.overlay.drawing?.slice(0, 5).map(Math.round) ?? null)
/** A point of a page on screen. */
const point = async (n, x, y) => {
  const r = await page.locator(`.docx-page[data-page-index="${n}"]`).boundingBox()
  const zoom = r.width / (await page.evaluate((n) => window.__docxEditor.sizes[n][0], n))
  return [r.x + x * zoom, r.y + y * zoom, zoom]
}
const drag = async (from, to, during) => {
  await page.mouse.move(...from.slice(0, 2))
  await page.mouse.down()
  await page.mouse.move((from[0] + to[0]) / 2, (from[1] + to[1]) / 2, { steps: 4 })
  await page.mouse.move(to[0], to[1], { steps: 4 })
  await page.waitForTimeout(60)
  await during?.()
  await page.mouse.up()
}
const near = (a, b) => a && b && a.every((v, i) => Math.abs(v - b[i]) <= 1)

const [bx, by] = [96 + 220, 96 + 20]
check('nothing is selected at first', (await frame()) === null)
await page.mouse.move(...(await point(0, bx + 2, by + 40)).slice(0, 2))
await page.waitForTimeout(80)
check('the pointer says a drawing is under it', await page.locator('.docx-content-mount.over-drawing').count() === 1)
await page.mouse.click(...(await point(0, bx + 2, by + 60)).slice(0, 2))
check('a click selects the box', near(await frame(), [0, bx, by, 160, 80]), JSON.stringify(await frame()))
check('its frame has eight handles, and one to turn it', (await page.locator('.wp-drawing-frame [data-grip]').count()) === 9)

// Dragged: the box goes along with the pointer, and the text makes room where it lands.
const text = page.getByText('First box')
const before = await text.boundingBox()
const [, , zoom] = await point(0, 0, 0)
await drag(await point(0, bx + 3, by + 60), await point(0, bx + 3 - 100, by + 60 + 300), async () => {
  const now = await text.boundingBox()
  check('it moves as it’s dragged', Math.abs(now.x - before.x + 100 * zoom) < 3 && Math.abs(now.y - before.y - 300 * zoom) < 3, JSON.stringify([before, now]))
})
check('it’s where it was dropped', near(await frame(), [0, bx - 100, by + 300, 160, 80]), JSON.stringify(await frame()))
const covered = await page.evaluate(() => {
  const r = document.querySelector('.wp-drawing-frame').getBoundingClientRect()
  const words = [...document.querySelectorAll('.docx-page-content > span')].filter((s) => s.textContent.includes('council') || s.textContent.includes('harbour'))
  return words.filter((s) => { const q = s.getBoundingClientRect(); return q.left < r.right - 3 && q.right > r.left + 3 && q.top < r.bottom - 3 && q.bottom > r.top + 3 }).length
})
check('no text is under it', covered === 0, `${covered} lines`)
await page.keyboard.press('Control+z')
check('undo puts it back', near(await frame(), [0, bx, by, 160, 80]), JSON.stringify(await frame()))

// Sized by a corner and by an edge.
await drag(await point(0, bx + 160, by + 80), await point(0, bx + 200, by + 110))
check('a corner sizes it', near(await frame(), [0, bx, by, 200, 110]), JSON.stringify(await frame()))
await drag(await point(0, bx, by + 55), await point(0, bx + 50, by + 60))
check('the left edge leaves the right one', near(await frame(), [0, bx + 50, by, 150, 110]), JSON.stringify(await frame()))
await page.keyboard.press('Control+z')
await page.keyboard.press('Control+z')
check('undo gives it its size back', near(await frame(), [0, bx, by, 160, 80]), JSON.stringify(await frame()))

// Turned by the handle above it, by 15° at a time with Shift, about its middle.
const angle = () => page.evaluate(() => window.__docxEditor.overlay.drawing?.[5])
const knob = await page.locator('.wp-rotate').boundingBox()
await page.keyboard.down('Shift')
await drag([knob.x + 5, knob.y + 5], await point(0, bx + 80 + 120, by + 40 + 3))
await page.keyboard.up('Shift')
check('its handle turns it', (await angle()) === 90 && near(await frame(), [0, bx, by, 160, 80]), JSON.stringify([await angle(), await frame()]))
await page.keyboard.press('Control+z')
check('undo turns it back', (await angle()) === 0, String(await angle()))

// The arrows nudge it, copies go beside it, and cutting takes it along.
for (const key of ['ArrowRight', 'ArrowDown', 'Shift+ArrowDown']) await page.keyboard.press(key)
check('the arrows nudge it', near(await frame(), [0, bx + 1, by + 11, 160, 80]), JSON.stringify(await frame()))
await page.keyboard.press('Control+z')
await page.keyboard.press('Control+c')
await page.keyboard.press('Control+v')
await page.waitForTimeout(150)
check('a pasted copy is beside it, and selected', (await text.count()) === 2 && near(await frame(), [0, bx + 12, by + 12, 160, 80]), JSON.stringify([await text.count(), await frame()]))
await page.keyboard.press('Control+x')
await page.waitForTimeout(100)
check('cutting takes it away', (await text.count()) === 1 && (await frame()) === null)
await page.keyboard.press('Control+z')
await page.keyboard.press('Control+z')
check('undo takes both back', (await text.count()) === 1)

// Dropped on the next page, and deleted there.
await page.mouse.click(...(await point(0, bx + 2, by + 60)).slice(0, 2))
await page.evaluate(() => {
  let el = document.querySelector('.docx-content-mount')
  while (el.scrollHeight <= el.clientHeight + 5) el = el.parentElement
  el.scrollTop = 500
})
await page.waitForTimeout(200)
await page.evaluate(() => window.__docxEditor.run({ cmd: 'placeDrawing', page: 0, x: 200, y: 850, w: 160, h: 80 }))
await drag(await point(0, 203, 910), await point(1, 153, 200))
check('it can be dropped on another page', near(await frame(), [1, 150, 140, 160, 80]), JSON.stringify(await frame()))
await page.keyboard.press('Delete')
check('Delete removes it', (await text.count()) === 0 && (await frame()) === null)
await page.keyboard.press('Control+z')
check('undo brings it back, selected', (await text.count()) === 1 && near(await frame(), [1, 150, 140, 160, 80]), JSON.stringify(await frame()))
await page.keyboard.press('Escape')
check('Escape goes back to the text', (await frame()) === null && (await page.locator('.wp-caret').count()) === 1)
await page.keyboard.press('Control+a')
await page.keyboard.press('Delete')
check('deleting all the text leaves the box', (await text.count()) === 1)

// The text inside: a click in it, typing, selecting with the mouse, and back out.
await page.evaluate(() => window.__docxEditor.run({ cmd: 'undo' }))
const first = page.locator('.docx-page-content span', { hasText: 'First box' })
const word = async () => { const r = await first.boundingBox(); return [r.x, r.y + r.height / 2, r.width] }
await first.scrollIntoViewIfNeeded()
let [wx, wy, ww] = await word()
await page.mouse.click(wx + ww + 2, wy)
check('a click in the text puts the caret there', (await page.evaluate(() => window.__docxEditor.state.textBox)) && (await page.locator('.wp-caret').count()) === 1 && (await page.locator('.wp-drawing-frame.editing').count()) === 1)
await page.keyboard.type(' here')
check('typing goes in the box', (await page.getByText('First box here').count()) === 1)
const caret = await page.locator('.wp-caret').boundingBox()
const typed = await page.locator('.docx-page-content span', { hasText: 'First box here' }).boundingBox()
check('the caret is after what was typed', Math.abs(caret.x - typed.x - typed.width) < 4, JSON.stringify([caret, typed]))
;[wx, wy] = [typed.x, typed.y + typed.height / 2]
await drag([wx + 1, wy], [wx + typed.width + 3, wy])
check('dragging selects its text', (await page.evaluate(() => window.__docxEditor.run({ cmd: 'copy' }).text)) === 'First box here')
await page.keyboard.press('Control+b')
await page.keyboard.type('New')
check('typing over it replaces it', (await page.getByText('First box').count()) === 0 && (await page.getByText('New', { exact: true }).count()) === 1)
await page.keyboard.press('Escape')
check('Escape selects the box', (await frame()) !== null)
await page.keyboard.press('Enter')
await page.keyboard.type('est')
check('Enter goes back into its text', (await page.getByText('Newest').count()) === 1)
await page.evaluate(() => { let el = document.querySelector('.docx-content-mount'); while (el.scrollHeight <= el.clientHeight + 5) el = el.parentElement; el.scrollTop = 0 })
await page.waitForTimeout(150)
await page.mouse.click(...(await point(0, 200, 700)).slice(0, 2))
check('a click in the page’s text leaves the box', !(await page.evaluate(() => window.__docxEditor.state.textBox)))

// Gradients and shadows, on the page and in an exported PDF, where they're pictures.
await open(page, colorful)
await page.locator('.view[data-active="true"] .docx-page').first().waitFor()
await page.locator('.view[data-active="true"]').getByText('First box').waitFor()
const drawn = await page.locator('.view[data-active="true"] .docx-page-content').first().innerHTML()
check('a gradient shows through the shape', /clip-path:path\([^)]*\)[^>]*><div class="rc"[^>]*linear-gradient\(90deg,#ff0000 0%,#0000ff 100%\)/.test(drawn))
check('its shadow is blurred', /filter:blur\([\d.]+px\);transform-origin:0 0;transform:matrix\(/.test(drawn))
const masks = await page.locator('.view[data-active="true"] .docx-page-content .gr').evaluateAll((all) => all.map((e) => getComputedStyle(e).webkitMaskImage).filter((m) => m && m !== 'none'))
check('a link in a box can be opened, and not in its reflection', (await page.locator('.view[data-active="true"] .docx-page-content .ln[data-link="#there"]').count()) === 2)
check('a pattern, soft edges and a reflection show through masks', masks.filter((m) => m.startsWith('url(')).length === 2 && masks.some((m) => m.startsWith('linear-gradient(')), JSON.stringify(masks.map((m) => m.slice(0, 40))))
await page.evaluate(() => {
  window.__fake.savePath = '/fake/drawings.pdf'
  window.__fake.emit('menu', 'export-pdf')
})
await page.waitForFunction(() => window.__fake.files.has('/fake/drawings.pdf'), null, { timeout: 60000 })
const pictures = await page.evaluate(() => new TextDecoder('latin1').decode(new Uint8Array(window.__fake.files.get('/fake/drawings.pdf'))).match(/\/Subtype\s*\/Image/g)?.length ?? 0)
check('the exported PDF has them all', pictures >= 5, `${pictures} pictures`)
await done(browser, logs)
