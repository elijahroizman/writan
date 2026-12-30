// Pictures dropped on a Word page, a slide, a sheet, a note's source or a PDF's page go in where
// they're dropped. On the rest of the window they open, as other files do. SHOTS=dir saves screenshots.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { makePdf } from '../gen/comments-pdf.mjs'
import { launch, start, open, check, done, TMP } from './harness.mjs'

const { browser, page, logs } = await launch({
  init: () => {
    const real = window.__TAURI_INTERNALS__.invoke
    window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => (cmd === 'list_dir' ? [] : real(cmd, args, opts))
  },
})
page.setDefaultTimeout(5000)
const view = '.view[data-active="true"]'
const picture = join(TMP, 'dropped.png')
const other = join(TMP, 'dropped.md')
writeFileSync(other, '# Notes\n')

/** Sends what Tauri does as files are dragged to a point, and dropped there unless `drop` is false. */
const drag = (paths, x, y, drop = true) =>
  page.evaluate(
    ({ paths, position, drop }) => {
      window.__fake.emit('tauri://drag-enter', { paths, position: { x: 0, y: 0 } })
      window.__fake.emit('tauri://drag-over', { position })
      if (drop) window.__fake.emit('tauri://drag-drop', { paths, position })
    },
    { paths, position: { x, y }, drop },
  )
const tabs = () => page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.map((t) => t.kind).join())
const pictures = () => page.locator(`${view} .docx-page img`).count()
/** The paragraphs' text, with ￼ for each picture. */
const text = () => page.evaluate(() => JSON.parse(window.__docxEditor.doc.paragraphs()).map((p) => p.text))
const becomes = async (read, want) => {
  for (let i = 0; i < 50; i++) {
    if (String(await read()) === String(want)) return true
    await page.waitForTimeout(100)
  }
  return false
}
const shot = async (name) => process.env.SHOTS && (await page.screenshot({ path: join(process.env.SHOTS, `${name}.png`) }))

try {
  await start(page)
  const png = await page.evaluate(() => {
    const c = document.createElement('canvas')
    c.width = 160
    c.height = 80
    const ctx = c.getContext('2d')
    ctx.fillStyle = '#2f7de1'
    ctx.fillRect(0, 0, 160, 80)
    return c.toDataURL('image/png').split(',')[1]
  })
  writeFileSync(picture, Buffer.from(png, 'base64'))
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
  await page.waitForSelector(`${view} [data-engine-input]`, { state: 'attached' })
  await page.evaluate(() => window.__docxEditor.run({ cmd: 'insertText', text: 'First line\nSecond line\nThird line' }))
  await page.evaluate(() => window.__docxEditor.run({ cmd: 'selectAll' }))
  const line = await page.locator(`${view} .docx-page`).getByText('Second line').boundingBox()

  await drag([picture], line.x + 1, line.y + line.height / 2, false)
  check('over the pages it says the picture goes in', (await page.locator('.drop-label').textContent()) === 'Drop to add here')
  check('and the page is outlined', await page.locator(`${view} .docx-page[data-drop-into]`).isVisible())
  await shot('drop-into')
  await drag([other], line.x + 1, line.y + line.height / 2, false)
  check('a file that’s no picture says it opens', (await page.locator('.drop-label').textContent()) === 'Drop to open')

  await drag([picture], line.x + 1, line.y + line.height / 2)
  check('the picture goes in where it was dropped, and replaces nothing', await becomes(text, ['First line', '￼Second line', 'Third line']), JSON.stringify(await text()))
  check('and it doesn’t open', (await tabs()) === 'docx', await tabs())
  check('what showed while dragging is gone', !(await page.locator('.drop-label, [data-drop-into]').count()))
  await shot('dropped')

  await becomes(pictures, 1)
  const img = await page.locator(`${view} .docx-page img`).first().boundingBox()
  await drag([picture, picture], img.x + img.width / 2, img.y + img.height / 2)
  check('dropped on a picture, more go beside it', await becomes(text, ['First line', '￼￼￼Second line', 'Third line']), JSON.stringify(await text()))

  // Reading a big one takes a while, and people go on meanwhile.
  await page.evaluate(() => {
    const real = window.__TAURI_INTERNALS__.invoke
    window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
      if (cmd === 'read_file') await new Promise((resolve) => (window.__letRead = resolve))
      return real(cmd, args, opts)
    }
    window.__realInvoke = real
  })
  const third = await page.locator(`${view} .docx-page`).getByText('Third line').boundingBox()
  await drag([picture], third.x + 1, third.y + third.height / 2)
  await page.waitForFunction(() => window.__letRead)
  await page.evaluate(() => {
    window.__docxEditor.run({ cmd: 'select', anchor: [[0], 0], focus: [[0], 10] })
    window.__TAURI_INTERNALS__.invoke = window.__realInvoke
    window.__letRead()
  })
  check('what’s selected while it’s read stays', await becomes(text, ['First line', '￼￼￼Second line', '￼Third line']), JSON.stringify(await text()))

  await page.evaluate(async () => {
    const e = window.__docxEditor
    await e.loadCommands()
    e.run({ cmd: 'select', anchor: [[0], 10], focus: [[0], 10] })
    e.run({ cmd: 'insertNote', kind: 'footnote' })
    e.run({ cmd: 'insertText', text: 'My note' })
    e.run({ cmd: 'exitHeaderFooter' })
  })
  const body = String(await text())
  const noteText = page.locator(`${view} .docx-page`).getByText('My note')
  await noteText.scrollIntoViewIfNeeded()
  const note = await noteText.boundingBox()
  await drag([picture], note.x + note.width - 2, note.y + note.height / 2)
  check('dropped on a footnote, it goes in the note', (await becomes(pictures, 5)) && String(await text()) === body && (await page.evaluate(() => window.__docxEditor.state.note)) !== null, JSON.stringify(await text()))

  await drag([picture], 700, 15, false)
  check('over the tabs it says the picture opens', (await page.locator('.drop-label').textContent()) === 'Drop to open')
  await shot('drop-to-open')
  await drag([picture], 700, 15)
  check('dropped on the tabs, it opens', await becomes(tabs, 'docx,image'), await tabs())

  await page.evaluate(() => {
    const ws = window.__workspace.useWorkspace.getState()
    ws.activate(ws.tabs[0].id)
  })
  await drag([picture, other], line.x + 1, line.y + line.height / 2)
  check('pictures with another file among them open', await becomes(tabs, 'docx,image,md'), await tabs())

  const newOne = async (kind) => {
    await page.evaluate((k) => window.__workspace.useWorkspace.getState().newDocument(k), kind)
    await page.waitForSelector(`${view} [data-engine-input], ${view} .sg-input`, { state: 'attached' })
  }
  const before = await tabs()
  const near = (a, b, by = 2) => Math.abs(a - b) <= by

  await newOne('pptx')
  const images = () => page.evaluate(() => window.__slides.elements.filter((e) => e.type === 'image').map((e) => [e.x + e.width / 2, e.y + e.height / 2]))
  const slide = await page.locator(`${view} .deck-stage .slide-surface`).first().boundingBox()
  const [deckW, deckH] = await page.evaluate(() => [window.__slides.width, window.__slides.height])
  await drag([picture], slide.x + slide.width * 0.25, slide.y + slide.height * 0.75)
  check('PowerPoint: it goes on the slide', await becomes(async () => (await images()).length, 1))
  const [[midX, midY]] = await images()
  check('with its middle where it was dropped', near(midX, deckW * 0.25) && near(midY, deckH * 0.75), `${midX}, ${midY}`)
  await shot('slide')
  await page.evaluate(() => window.__slides.run({ cmd: 'undo' }))
  check('and one undo takes it out', !(await images()).length)

  await newOne('xlsx')
  const cell = await page.evaluate(() => {
    const e = window.__sheets
    const r = document.querySelector('.view[data-active="true"] .sg-scroller').getBoundingClientRect()
    return { left: r.left, top: r.top, sheet: e.state.sheet }
  })
  await drag([picture], cell.left + 300, cell.top + 200)
  const onSheet = () => page.evaluate(() => window.__sheets.picturesOf(window.__sheets.state.sheet).length)
  check('Excel: it goes on the sheet', await becomes(onSheet, 1))
  const shape = page.locator(`${view} .sg-shape.can, ${view} .sg-picture.can`).first()
  await shape.waitFor()
  const put = await shape.boundingBox()
  check('with its corner where it was dropped', near(put.x, cell.left + 300) && near(put.y, cell.top + 200), JSON.stringify(put))
  await shot('sheet')

  const notePath = join(TMP, 'drop-note.md')
  writeFileSync(notePath, '# Note\n\nBefore\n\nAfter\n')
  await open(page, notePath)
  await page.locator(`${view} .md-split`).waitFor()
  await page.evaluate(() => window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId).viewMode('split'))
  const after = await page.locator(`${view} .md-source .cm-line`, { hasText: 'After' }).boundingBox()
  await drag([picture], after.x + 1, after.y + after.height / 2)
  const source = () => page.locator(`${view} .md-source .cm-content`).innerText()
  const linked = () => source().then((t) => /Before\n+!\[\]\([^)]*\.png\)After/.test(t))
  check('Markdown: it’s linked where it was dropped', await becomes(linked, true), await source())
  check('and saved near the note', await page.evaluate(() => window.__fake.writes.some((w) => /pasted-.*\.png$/.test(w.path))))

  const pdf = join(TMP, 'drop.pdf')
  writeFileSync(pdf, makePdf(['<< /Type /Catalog /Pages 2 0 R >>', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>']), 'latin1')
  await open(page, pdf)
  const sheet = page.locator(`${view} .page[data-page-number="1"]`)
  await sheet.waitFor()
  const paper = await sheet.boundingBox()
  await drag([picture], paper.x + 200, paper.y + 150)
  const mark = page.locator(`${view} .annot-selection`)
  await mark.waitFor()
  const stamp = await mark.boundingBox()
  check('PDF: it goes on the page, with its middle where it was dropped', near(stamp.x + stamp.width / 2, paper.x + 200, 4) && near(stamp.y + stamp.height / 2, paper.y + 150, 4), JSON.stringify(stamp))
  await shot('pdf')
  check('none of them opened', (await tabs()) === `${before},pptx,xlsx,md,pdf`, await tabs())
} catch (err) {
  check('run finished', false, String(err?.stack ?? err))
} finally {
  await done(browser, logs)
}
