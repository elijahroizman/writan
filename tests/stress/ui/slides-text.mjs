// Text and pictures on slides as the page shows them: a double-click in turned text, a text box that
// grows while it's typed in, also in a group, WordArt that's flat only while it's edited, and big
// pictures: small copies in thumbnails, and canvases on the slide in Chromium. The deck is a sample
// with these added here.
// node tests/stress/ui/slides-text.mjs   (ENGINE=webkit for WebKit)
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import JSZip from 'jszip'
import { check, done, ENGINE, launch, open, start, typeEmojiInWebKitGTK } from './harness.mjs'

const S = resolve(import.meta.dirname, '../samples')
const box = (id, y, w, h, body, text) =>
  `<p:sp><p:nvSpPr><p:cNvPr id="${id}" name="Box ${id}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="1000000" y="${y}"/><a:ext cx="${w}" cy="${h}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>` +
  `<p:txBody>${body}<a:lstStyle/><a:p><a:r><a:rPr lang="en-US" sz="1800"/><a:t>${text}</a:t></a:r></a:p></p:txBody></p:sp>`

const zip = await JSZip.loadAsync(readFileSync(`${S}/S2-pptx-css-font-names.pptx`))
const slide = 'ppt/slides/slide1.xml'
const added =
  box(50, 200000, 3000000, 369332, '<a:bodyPr wrap="square"><a:spAutoFit/></a:bodyPr>', 'Grows') +
  box(51, 1200000, 900000, 2400000, '<a:bodyPr vert="vert270"/>', 'one second three') +
  box(52, 4000000, 3000000, 900000, '<a:bodyPr wrap="none"><a:prstTxWarp prst="textWave1"><a:avLst/></a:prstTxWarp></a:bodyPr>', 'Waves') +
  `<p:grpSp><p:nvGrpSpPr><p:cNvPr id="60" name="Group"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="5000000" y="200000"/><a:ext cx="3000000" cy="369332"/><a:chOff x="1000000" y="0"/><a:chExt cx="3000000" cy="369332"/></a:xfrm></p:grpSpPr>${box(61, 0, 3000000, 369332, '<a:bodyPr wrap="square"><a:spAutoFit/></a:bodyPr>', 'Inside')}</p:grpSp>`
zip.file(slide, (await zip.file(slide).async('string')).replace('</p:spTree>', `${added}</p:spTree>`))
const dir = resolve(import.meta.dirname, '../../../node_modules/.cache/writan-slides-text')
mkdirSync(dir, { recursive: true })
const file = `${dir}/text.pptx`
writeFileSync(file, await zip.generateAsync({ type: 'nodebuffer' }))

const { browser, page, logs } = await launch({ viewport: { width: 1500, height: 1000 } })
try {
  await start(page)
  await open(page, file)
  await page.locator('.sc-slide .gr[data-id="52"]').waitFor()
  const element = (id) => page.evaluate((id) => window.__slides.elements.find((e) => e.id === id), id)

  // Exported before the slide with the new letters is drawn again.
  const exported = await page.evaluate(async () => {
    const w = window.__workspace
    window.__slides.run({ cmd: 'find', query: 'Waves' })
    window.__slides.run({ cmd: 'replaceAll', text: 'Ripples' })
    const { pages } = await w.getEditor(w.useWorkspace.getState().activeId).slidesPdfSnapshot()
    const kinds = (items) => items.flatMap((i) => (i.t === 'group' ? kinds(i.items) : [i.ink ? 'letters' : i.t]))
    return kinds(pages[0].filter((i) => i.id === '52'))
  })
  check('a PDF has changed WordArt bent too', exported.includes('letters') && !exported.includes('text'), exported.join())

  // Its new letters come while other text is edited.
  const bent = await page.evaluate(async () => {
    const e = window.__slides
    const wait = (ms) => new Promise((r) => setTimeout(r, ms))
    e.run({ cmd: 'beginEdit', id: 52, x: null, y: null })
    e.run({ cmd: 'insertText', text: 'Other letters' })
    await wait(50)
    e.run({ cmd: 'beginEdit', id: 50, x: null, y: null })
    for (let i = 0; i < 60 && !document.querySelector('.sc-slide .gr[data-id="52"] path.ik'); i++) await wait(50)
    e.run({ cmd: 'endEdit' })
    await wait(300)
    return !!document.querySelector('.sc-slide .gr[data-id="52"] path.ik')
  })
  check('WordArt is bent again though other text was edited meanwhile', bent)

  // The same in a group, whose own box follows.
  const group = await element('60')
  await page.evaluate(() => window.__slides.run({ cmd: 'replaceText', id: 61, anchor: [[0], 6], focus: [[0], 6], text: ' words that take several lines'.repeat(3) }))
  const grown = await element('60')
  check('a box in a group grows, and the group with it', grown.height > group.height * 1.5 && grown.y === group.y, `${group.height} ${grown.height}`)
  const undone = await page.evaluate(() => (window.__slides.run({ cmd: 'undo' }), window.__slides.elements.find((e) => e.id === '60').height))
  check('and one undo takes both back', undone === group.height, `${undone}`)

  // An emoji on Linux, where WebKitGTK ends a composition that it never started.
  await page.evaluate(() => window.__slides.run({ cmd: 'beginEdit', id: 50, x: null, y: null }))
  await page.locator('.sc-input').focus()
  await typeEmojiInWebKitGTK(page, '😀')
  const typed = (await element('50')).text
  check('an emoji typed on Linux goes in once', typed.split('😀').length === 2, typed)
  await page.keyboard.insertText('❤️')
  await page.keyboard.press('Backspace')
  const kept = (await element('50')).text
  check('Backspace takes a whole emoji', kept === typed, kept)

  // Formatting from the inspector: letters raised, highlighted, spacing and columns.
  await page.evaluate(() => {
    const e = window.__slides
    e.run({ cmd: 'selectFrames', ids: [50] })
    e.run({ cmd: 'beginEdit', id: 50, x: null, y: null })
    e.run({ cmd: 'selectText', id: 50, anchor: [[0], 0], focus: [[0], 1] })
  })
  const look = () => page.evaluate(() => JSON.parse(window.__slides.doc.selectedText()))
  const section = (name) => page.locator('.section').filter({ has: page.locator('.section-title', { hasText: new RegExp(`^${name}$`) }) }).first()
  const button = (name) => section('Text').getByRole('button', { name, exact: true })
  await section('Spacing and columns').getByRole('button', { name: 'Superscript', exact: true }).click()
  check('selected letters are raised', (await look()).script === 'super', JSON.stringify(await look()))
  await section('Spacing and columns').getByRole('button', { name: 'Superscript', exact: true }).click()
  await section('Spacing and columns').getByRole('button', { name: 'Subscript', exact: true }).click()
  await button('Highlight').click()
  await button('Highlight: Yellow').click()
  let now = await look()
  check('or lowered, and highlighted', now.script === 'sub' && now.highlight === '#FFFF00', JSON.stringify(now))
  const spacing = section('Spacing and columns')
  await spacing.locator('select').selectOption('1.5')
  const type = async (label, value) => {
    await spacing.locator('.field').filter({ hasText: label }).locator('input').fill(String(value))
    await page.keyboard.press('Enter')
  }
  await type('After', 6)
  await type('Columns', 2)
  await type('Gap', 12)
  now = await look()
  check('spacing and columns', now.lineSpacing === 1.5 && now.spaceAfter === 6 && now.columns === 2 && now.columnGap === 12, JSON.stringify(now))
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/text-format.png` })
  const xml = await page.evaluate(async () => {
    const back = await window.__slides.constructor.open(window.__slides.save())
    back.run({ cmd: 'selectFrames', ids: [50] })
    const look = JSON.parse(back.doc.selectedText())
    back.dispose()
    return look
  })
  check('and it’s there once saved and opened again', xml.columns === 2 && xml.lineSpacing === 1.5 && xml.script === 'sub', JSON.stringify(xml))
  await page.evaluate(() => window.__slides.run({ cmd: 'endEdit' }))

  // A big picture, with more than one color so that it can be told from nothing.
  await page.evaluate(async () => {
    const canvas = new OffscreenCanvas(3000, 2000)
    const ctx = canvas.getContext('2d')
    ctx.fillStyle = '#336699'
    ctx.fillRect(0, 0, 3000, 2000)
    ctx.fillStyle = '#ffcc00'
    ctx.fillRect(0, 0, 1500, 2000)
    const bytes = new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer())
    const e = window.__slides
    e.doc.insertImage(bytes, 'image/png', 3000, 2000, 'Photo')
    e.refresh()
  })
  if (ENGINE === 'webkit') {
    check('and the slide the picture', (await page.locator('.sc-slide img').last().evaluate((img) => img.naturalWidth)) === 3000)
  } else {
    // Closing the deck lets go of everything.
    const left = await page.evaluate(async () => {
      const { photos, small } = window.__slides
      const w = window.__workspace.useWorkspace.getState()
      window.__slides.run({ cmd: 'markSaved' })
      await w.closeTab(w.activeId)
      for (let i = 0; i < 40 && photos.copies.size; i++) await new Promise((r) => setTimeout(r, 50))
      return [photos.copies.size, photos.jobs.size, small.copies.size]
    })
    check('closing the deck frees its photos', left.every((n) => n === 0), left.join())
  }
} finally {
  await done(browser, logs)
}
