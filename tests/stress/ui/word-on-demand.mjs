// Drawing that only some Word documents need loads when such a document opens
// (src/engine/onDemand.ts), so: an ordinary document doesn't fetch it, one that needs it never
// shows without it first, and when it can't be had the document still opens, edits and saves, with
// a quiet box in the drawing's place until it can.
import JSZip from 'jszip'
import { check, done, launch, open, start } from './harness.mjs'

const FILE = /office_word_on_demand-.*\.wasm$/
const A = 'http://schemas.openxmlformats.org/drawingml/2006/main'
const R = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
const DGM = 'http://schemas.openxmlformats.org/drawingml/2006/diagram'
const types = 'application/vnd.openxmlformats-officedocument'
const drawingml = `${types}.drawingml`

/** A Word file with `body` and `parts`: [path, content type, relationship id and type, xml]. */
async function docx(body, parts = []) {
  const zip = new JSZip()
  zip.file('[Content_Types].xml', `<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="${types}.wordprocessingml.document.main+xml"/>${parts.map(([path, type]) => `<Override PartName="/word/${path}" ContentType="${type}"/>`).join('')}</Types>`)
  zip.file('_rels/.rels', `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${R}/officeDocument" Target="word/document.xml"/></Relationships>`)
  if (parts.length) zip.file('word/_rels/document.xml.rels', `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">${parts.map(([path, , [id, type]]) => `<Relationship Id="${id}" Type="${R}/${type}" Target="${path}"/>`).join('')}</Relationships>`)
  zip.file('word/document.xml', `<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="${R}" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="${A}"><w:body>${body}<w:sectPr/></w:body></w:document>`)
  for (const [path, , , xml] of parts) zip.file(`word/${path}`, xml)
  return [...(await zip.generateAsync({ type: 'uint8array' }))]
}
const para = (text) => `<w:p><w:r><w:t>${text}</w:t></w:r></w:p>`
const drawing = (data) => `<w:p><w:r><w:drawing><wp:inline><wp:extent cx="4572000" cy="1828800"/><wp:docPr id="1" name="Drawing 1"/><a:graphic>${data}</a:graphic></wp:inline></w:drawing></w:r></w:p>`

const smartart = await docx(
  para('Before') + drawing(`<a:graphicData uri="${DGM}"><dgm:relIds xmlns:dgm="${DGM}" r:dm="rId5" r:lo="" r:qs="" r:cs=""/></a:graphicData>`) + para('After'),
  [['diagrams/data1.xml', `${drawingml}.diagramData+xml`, ['rId5', 'diagramData'], `<dgm:dataModel xmlns:dgm="${DGM}" xmlns:a="${A}"><dgm:ptLst><dgm:pt modelId="0" type="doc"/><dgm:pt modelId="1"><dgm:t><a:bodyPr/><a:p><a:r><a:t>Prepare</a:t></a:r></a:p></dgm:t></dgm:pt><dgm:pt modelId="2"><dgm:t><a:bodyPr/><a:p><a:r><a:t>Deliver</a:t></a:r></a:p></dgm:t></dgm:pt></dgm:ptLst><dgm:cxnLst><dgm:cxn modelId="3" srcId="0" destId="1" srcOrd="0"/><dgm:cxn modelId="4" srcId="0" destId="2" srcOrd="1"/></dgm:cxnLst></dgm:dataModel>`]],
)
const C = 'http://schemas.openxmlformats.org/drawingml/2006/chart'
const chart = await docx(
  para('Before') + drawing(`<a:graphicData uri="${C}"><c:chart xmlns:c="${C}" r:id="rId5"/></a:graphicData>`) + para('After'),
  [['charts/chart1.xml', `${drawingml}.chart+xml`, ['rId5', 'chart'], `<c:chartSpace xmlns:c="${C}"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:ser><c:idx val="0"/><c:cat><c:strLit><c:ptCount val="1"/><c:pt idx="0"><c:v>Apples</c:v></c:pt></c:strLit></c:cat><c:val><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>3</c:v></c:pt></c:numLit></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/></c:catAx><c:valAx><c:axId val="2"/></c:valAx></c:plotArea></c:chart></c:chartSpace>`]],
)
const WPS = 'http://schemas.microsoft.com/office/word/2010/wordprocessingShape'
const box = await docx(para('Before') + drawing(`<a:graphicData uri="${WPS}"><wps:wsp xmlns:wps="${WPS}"><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="4572000" cy="1828800"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>${para('Boxed')}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData>`) + para('After'))
const star = await docx(para('Before') + drawing(`<a:graphicData uri="${WPS}"><wps:wsp xmlns:wps="${WPS}"><wps:cNvSpPr/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="4572000" cy="1828800"/></a:xfrm><a:prstGeom prst="star5"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="FFC000"/></a:solidFill></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData>`) + para('After'))
const equation = await docx(para('Before') + '<w:p><m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:f><m:num><m:r><m:t>a+b</m:t></m:r></m:num><m:den><m:r><m:t>c</m:t></m:r></m:den></m:f></m:oMath></w:p>' + para('After'))
/**
 * What each kind of document shows once its code is here, and not before, and whether a box holds
 * its place until then. An equation shows as text instead; [equation] stands for a drawn one.
 */
const KINDS = [['SmartArt', smartart, 'Prepare', true], ['a chart', chart, 'Apples', true], ['a text box', box, 'Boxed', true], ['an equation', equation, '[equation]', false]]
const plain = await docx(para('Only text.'))

const init = () => {
  /** The first page's text, and whether an equation is drawn on it. */
  window.__page = () => {
    const page = document.querySelector('.view[data-active="true"] .docx-page-content')
    return page ? page.textContent + (page.querySelector('path.ik') ? '[equation]' : '') : ''
  }
  localStorage.setItem('workspace.recents', JSON.stringify([{ path: '/notes/Ideas.md', kind: 'md', openedAt: Date.now() }]))
}
const put = (page, files) => page.evaluate((files) => {
  for (const [path, bytes] of files) window.__fake.files.set(path, Object.assign(new Uint8Array(bytes), { mtime: 1 }))
}, files)
const text = (page) => page.evaluate(() => window.__page())
const boxes = (page) => page.locator('.view[data-active="true"] .docx-page-content path[stroke-dasharray]').count()
const shows = (page, word, timeout = 15000) => page.waitForFunction((word) => window.__page().includes(word), word, { timeout })
const saved = async (page) => {
  const bytes = await page.evaluate(async () => [...(await window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId).getBytes())])
  return JSZip.loadAsync(Uint8Array.from(bytes))
}
/** Whether a save has every part of the original, and as many drawings and equations. */
const keeps = async (zip, original) => {
  const was = await JSZip.loadAsync(Uint8Array.from(original))
  const count = async (z) => (await z.file('word/document.xml').async('string')).match(/<w:drawing>|<m:oMath[ >]/g)?.length
  return Object.keys(was.files).filter((f) => !was.files[f].dir).every((f) => zip.file(f)) && (await count(was)) === (await count(zip))
}
/** Every different text the first page had, from the first that had any. */
const watch = (page) => page.evaluate(() => {
  window.__shown = []
  new MutationObserver(() => {
    const text = window.__page()
    if (text && window.__shown.at(-1) !== text) window.__shown.push(text)
  }).observe(document.body, { childList: true, subtree: true, characterData: true })
})

// 1. Only a document that needs it fetches it, once, and never shows without it.
{
  const { browser, page, logs } = await launch({ init })
  try {
    const fetched = []
    page.on('request', (r) => FILE.test(r.url()) && fetched.push(r.url()))
    await start(page)
    await put(page, [['/docs/plain.docx', plain], ...KINDS.map(([name, bytes]) => [`/docs/${name}.docx`, bytes])])
    await open(page, '/docs/plain.docx')
    await shows(page, 'Only text.')
    await page.waitForTimeout(500)
    check('a document of text does not fetch it', fetched.length === 0, fetched.join(', '))
    await watch(page)
    for (const [name, , word] of KINDS) {
      await open(page, `/docs/${name}.docx`)
      await shows(page, word)
      const shown = await page.evaluate(() => window.__shown.splice(0).filter((t) => t.includes('Before')))
      check(`${name} shows whole from the first paint`, shown.length > 0 && shown.every((t) => t.includes(word)), JSON.stringify(shown))
    }
    check('it is fetched once', fetched.length === 1, fetched.join(', '))
    // The outlines of preset shapes come with the code: a star has ten corners, and anything not in the table is a rectangle.
    await put(page, [['/docs/star.docx', star]])
    await open(page, '/docs/star.docx')
    await shows(page, 'After')
    const outlines = await page.evaluate(() => [...document.querySelectorAll('.view[data-active="true"] .docx-page-content svg path')].map((p) => p.getAttribute('d')))
    check('a preset shape has its own outline', outlines.some((d) => d.match(/[ML]/g)?.length === 10), outlines.join(' | '))
  } finally {
    await done(browser, logs)
  }
}

// With no document open for a while the engine starts afresh, without its second file.
{
  const { browser, page, logs } = await launch({ init })
  try {
    // Before the page loads: this clock can't cancel a timer it didn't start.
    await page.clock.install()
    await start(page)
    const [name, bytes, word] = KINDS[0]
    await put(page, [['/docs/again.docx', bytes]])
    await open(page, '/docs/again.docx')
    await shows(page, word)
    const had = await page.evaluate(() => {
      window.__module = window.__docxEditor.module
      const ws = window.__workspace.useWorkspace.getState()
      for (const tab of [...ws.tabs]) ws.closeTab(tab.id)
      return window.__module.hasOnDemand()
    })
    await page.waitForFunction(() => !window.__docxEditor && !document.querySelector('.docx-page-content'))
    await page.clock.runFor(35_000)
    const has = await page.evaluate(() => window.__module.hasOnDemand())
    check('an engine nothing uses is dropped with its second file', had && !has, `${had} ${has}`)
    await watch(page)
    await open(page, '/docs/again.docx')
    await shows(page, word)
    const shown = await page.evaluate(() => window.__shown.filter((t) => t.includes('Before')))
    check(`and the next document with ${name} has it again, from the first paint`, shown.length > 0 && shown.every((t) => t.includes(word)), JSON.stringify(shown))
  } finally {
    await done(browser, logs)
  }
}

// 2. It can't be had (offline, or a deploy that replaced it): the document opens, edits and saves.
//    Exporting says so rather than leave a hole. Once it can be had, it draws and nothing is lost.
for (const [name, bytes, word, held] of KINDS) {
  const { browser, page, logs } = await launch({ init })
  try {
    let blocked = true
    await page.route(FILE, (route) => (blocked ? route.abort('failed') : route.continue()))
    await start(page)
    await put(page, [['/docs/late.docx', bytes], ['/docs/plain.docx', plain]])
    await open(page, '/docs/late.docx')
    await shows(page, 'After')
    check(`${name}: ${held ? 'a box holds its place' : 'text stands in for it'} while it can't be had`, (await boxes(page)) > 0 === held && !(await text(page)).includes(word), await text(page))
    await page.evaluate(() => {
      const e = window.__docxEditor
      e.run({ cmd: 'select', anchor: [[0], 0], focus: [[0], 0] })
      e.run({ cmd: 'insertText', text: 'Typed meanwhile. ' })
      e.run({ cmd: 'enter' })
      e.run({ cmd: 'undo' })
    })
    await shows(page, 'Typed meanwhile.')
    const early = await saved(page)
    check(`${name}: a save meanwhile has the edit and the drawing`, (await early.file('word/document.xml').async('string')).includes('Typed meanwhile.') && (await keeps(early, bytes)))
    const pdf = () => page.evaluate(async () => {
      const { convert } = await window.__loadPdfOcrTestApi()
      const s = window.__workspace.useWorkspace.getState()
      return convert.tabToPdf(s.tabs.find((t) => t.id === s.activeId)).then((b) => b.length, (e) => String(e))
    })
    const refused = await pdf()
    check(`${name}: exporting fails rather than leave it out`, /couldn’t be drawn/.test(refused), String(refused))
    blocked = false
    await page.evaluate(() => window.dispatchEvent(new Event('online')))
    await shows(page, word)
    check(`${name}: it draws once it can be had, and the edit is still there`, (await boxes(page)) === 0 && (await text(page)).includes('Typed meanwhile.'), await text(page))
    const exported = await pdf()
    check(`${name}: and then it exports`, typeof exported === 'number', String(exported))
  } finally {
    await done(browser, logs.filter((l) => l.startsWith('[pageerror]') || !/Failed to load resource|Failed to fetch|ERR_FAILED|\[engine\]|on.demand/i.test(l)))
  }
}

// 3. A file from another build is refused: its code would misread the memory of this one.
{
  const { browser, page, logs } = await launch({ init })
  try {
    await page.route(FILE, async (route) => {
      const res = await route.fetch()
      const body = Buffer.from(await res.body())
      // The build's hash is the last thing in the file.
      body[body.length - 1] ^= 1
      await route.fulfill({ response: res, body })
    })
    await start(page)
    const [name, bytes, word] = KINDS[0]
    await put(page, [['/docs/other.docx', bytes]])
    await open(page, '/docs/other.docx')
    await shows(page, 'After')
    check(`${name}: a file from another build is not used`, !(await text(page)).includes(word) && logs.some((l) => l.includes('different builds')), logs.join('\n'))
    await page.evaluate(() => window.__docxEditor.run({ cmd: 'insertText', text: 'Still editable. ' }))
    await shows(page, 'Still editable.')
  } finally {
    // The app keeps asking for the file: a request can still be waiting for its answer here.
    await page.unrouteAll({ behavior: 'ignoreErrors' })
    await done(browser, logs.filter((l) => !/different builds/.test(l)))
  }
}
