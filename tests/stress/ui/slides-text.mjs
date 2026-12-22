// Text and pictures on slides as the page shows them: a double-click in turned text, a text box that
// grows while it's typed in, WordArt that's flat only while it's edited, and thumbnails that show
// small copies of big pictures. The deck is a sample with these added here.
// node tests/stress/ui/slides-text.mjs   (ENGINE=webkit for WebKit)
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import JSZip from 'jszip'
import { check, done, launch, open, start } from './harness.mjs'

const S = resolve(import.meta.dirname, '../samples')
const box = (id, y, w, h, body, text) =>
  `<p:sp><p:nvSpPr><p:cNvPr id="${id}" name="Box ${id}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="1000000" y="${y}"/><a:ext cx="${w}" cy="${h}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>` +
  `<p:txBody>${body}<a:lstStyle/><a:p><a:r><a:rPr lang="en-US" sz="1800"/><a:t>${text}</a:t></a:r></a:p></p:txBody></p:sp>`

const zip = await JSZip.loadAsync(readFileSync(`${S}/S2-pptx-css-font-names.pptx`))
const slide = 'ppt/slides/slide1.xml'
const added =
  box(50, 200000, 3000000, 369332, '<a:bodyPr wrap="square"><a:spAutoFit/></a:bodyPr>', 'Grows') +
  box(51, 1200000, 900000, 2400000, '<a:bodyPr vert="vert270"/>', 'one second three') +
  box(52, 4000000, 3000000, 900000, '<a:bodyPr wrap="none"><a:prstTxWarp prst="textWave1"><a:avLst/></a:prstTxWarp></a:bodyPr>', 'Waves')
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
  const middle = async (id, word) =>
    page.evaluate(
      ([id, word]) => {
        const text = [...document.querySelectorAll(`.sc-slide .gr[data-id="${id}"] span`)].map((s) => s.firstChild).find((t) => t.data.includes(word))
        const range = document.createRange()
        range.setStart(text, text.data.indexOf(word))
        range.setEnd(text, text.data.indexOf(word) + word.length)
        const r = range.getBoundingClientRect()
        return [r.x + r.width / 2, r.y + r.height / 2]
      },
      [id, word],
    )
  const element = (id) => page.evaluate((id) => window.__slides.elements.find((e) => e.id === id), id)
  const shapes = (root) => page.locator(`${root} .gr[data-id="52"] path.ik`).count()

  // WordArt is bent on the slide and in its thumbnail as soon as they show.
  check('WordArt opens bent', (await shapes('.sc-slide')) === 1 && (await shapes('.slide-item')) === 1)
  const art = await element('52')
  const [x, y] = await page.evaluate((e) => {
    const r = document.querySelector('.sc-slide').getBoundingClientRect()
    const k = r.width / window.__slides.width
    return [r.x + (e.x + e.width / 2) * k, r.y + (e.y + e.height / 2) * k]
  }, art)
  await page.mouse.dblclick(x, y)
  await page.keyboard.press('Control+End')
  await page.keyboard.type('!?')
  check('it’s flat while it’s edited', (await shapes('.sc-slide')) === 0 && (await element('52')).text === 'Waves!?')
  await page.keyboard.press('Escape')
  await page.locator('.sc-slide .gr[data-id="52"] path.ik').waitFor({ state: 'attached' })
  await page.locator('.slide-item .gr[data-id="52"] path.ik').waitFor({ state: 'attached' })
  check('and bent again after, with its box as it was', (await element('52')).height === art.height)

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

  // A box that fits its text.
  await page.keyboard.press('Escape')
  const before = await element('50')
  await page.mouse.dblclick(...(await middle('50', 'Grows')))
  await page.keyboard.press('Control+End')
  await page.keyboard.type(' with every line that is typed in it')
  const after = await element('50')
  check('a box that fits its text grows down', after.height > before.height * 1.5 && after.y === before.y, `${before.height} ${after.height}`)
  await page.keyboard.press('Escape')
  await page.keyboard.press('Escape')

  // Text that runs up the page.
  const word = await middle('51', 'second')
  await page.mouse.dblclick(...word)
  await page.mouse.dblclick(...word)
  const picked = await page.evaluate(() => {
    const r = document.querySelector('.sc-text-sel')?.getBoundingClientRect()
    return { text: window.__slides.doc.copyText(), x: r && r.x + r.width / 2, y: r && r.y + r.height / 2 }
  })
  check('a double-click picks the word it’s on in turned text', picked.text.trim() === 'second', picked.text)
  check('and marks it where it is', Math.hypot(picked.x - word[0], picked.y - word[1]) < 6, JSON.stringify([picked, word]))
  await page.keyboard.press('Escape')

  // A big picture.
  await page.evaluate(async () => {
    const canvas = new OffscreenCanvas(3000, 2000)
    const ctx = canvas.getContext('2d')
    ctx.fillStyle = '#336699'
    ctx.fillRect(0, 0, 3000, 2000)
    const bytes = new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer())
    const e = window.__slides
    e.doc.insertImage(bytes, 'image/png', 3000, 2000, 'Photo')
    e.refresh()
  })
  const width = (img) => img.naturalWidth
  await page.waitForFunction(() => [...document.querySelectorAll('.slide-item img')].some((i) => i.dataset.small && i.naturalWidth > 0))
  const small = await page.locator('.slide-item img[data-small]').evaluate(width)
  check('a thumbnail shows a small copy of a big picture, and the slide the picture', small <= 1024 && (await page.locator('.sc-slide img').last().evaluate(width)) === 3000, String(small))
} finally {
  await done(browser, logs)
}
