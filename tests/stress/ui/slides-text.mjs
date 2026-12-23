// Text and pictures on slides as the page shows them: a double-click in turned text, a text box that
// grows while it's typed in, also in a group, WordArt that's flat only while it's edited, and big
// pictures: small copies in thumbnails, and canvases on the slide in Chromium. The deck is a sample
// with these added here.
// node tests/stress/ui/slides-text.mjs   (ENGINE=webkit for WebKit)
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import JSZip from 'jszip'
import { check, done, ENGINE, launch, open, start } from './harness.mjs'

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
  // Holding the second click: a hand that isn't still keeps the word, and a drag goes on by words.
  const copied = () => page.evaluate(() => window.__slides.doc.copyText().trim())
  const settle = () => page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))))
  const next = await middle('51', 'three')
  await page.mouse.move(...word)
  await page.mouse.down({ clickCount: 1 })
  await page.mouse.up({ clickCount: 1 })
  await page.mouse.down({ clickCount: 2 })
  await page.mouse.move(word[0] + 1, word[1] + 1)
  await settle()
  const still = await copied()
  await page.mouse.move(...next, { steps: 4 })
  await settle()
  const dragged = await copied()
  await page.mouse.up({ clickCount: 2 })
  check('a double-click whose hand shakes keeps the word, and a drag from it takes whole words', still === 'second' && dragged === 'second three' && (await copied()) === dragged, JSON.stringify([still, dragged]))
  await page.keyboard.press('Escape')

  // The same in a group, whose own box follows.
  const group = await element('60')
  await page.evaluate(() => window.__slides.run({ cmd: 'replaceText', id: 61, anchor: [[0], 6], focus: [[0], 6], text: ' words that take several lines'.repeat(3) }))
  const grown = await element('60')
  check('a box in a group grows, and the group with it', grown.height > group.height * 1.5 && grown.y === group.y, `${group.height} ${grown.height}`)
  const undone = await page.evaluate(() => (window.__slides.run({ cmd: 'undo' }), window.__slides.elements.find((e) => e.id === '60').height))
  check('and one undo takes both back', undone === group.height, `${undone}`)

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
  const width = (img) => img.naturalWidth
  await page.waitForFunction(() => [...document.querySelectorAll('.slide-item img')].some((i) => i.dataset.small && i.naturalWidth > 0))
  const small = await page.locator('.slide-item img[data-small]').evaluate(width)
  check('a thumbnail shows a small copy of a big picture', small <= 1024, String(small))
  if (ENGINE === 'webkit') {
    check('and the slide the picture', (await page.locator('.sc-slide img').last().evaluate(width)) === 3000)
  } else {
    // At least as many pixels as the screen has for it, and the same photo.
    const photo = page.locator('.sc-slide canvas[data-photo]')
    await photo.waitFor()
    const shown = () =>
      photo.evaluate((c) => {
        const at = (x) => [...c.getContext('2d').getImageData(c.width * x, c.height / 2, 1, 1).data].join()
        return { width: c.width, needs: c.getBoundingClientRect().width * devicePixelRatio, left: at(0.25), right: at(0.75) }
      })
    const first = await shown()
    check('the slide shows it on a canvas, as sharp as the screen', first.width >= first.needs - 1 && first.width < 3000, JSON.stringify(first))
    check('with the picture’s colors', first.left === '255,204,0,255' && first.right === '51,102,153,255', `${first.left} ${first.right}`)
    // Typing draws the slide again: the picture is there in the same frame.
    const kept = await page.evaluate(() => {
      const e = window.__slides
      e.run({ cmd: 'replaceText', id: 50, anchor: [[0], 0], focus: [[0], 0], text: 'x' })
      return new Promise((r) => requestAnimationFrame(() => r(document.querySelectorAll('.sc-slide canvas[data-photo]').length)))
    })
    check('and has it at once when the slide is drawn again', kept === 1, String(kept))
    // Zoomed in until the picture needs all of its pixels.
    const deck = page.locator('.sc-viewport')
    const area = await deck.boundingBox()
    await page.mouse.move(area.x + area.width / 2, area.y + area.height / 2)
    await page.keyboard.down('Control')
    for (let i = 0; i < 12; i++) await page.mouse.wheel(0, -120)
    await page.keyboard.up('Control')
    await page.waitForFunction(() => {
      const c = document.querySelector('.sc-slide canvas[data-photo]')
      return c && c.width >= Math.min(3000, Math.floor(c.getBoundingClientRect().width * devicePixelRatio) - 1)
    })
    const zoomed = await shown()
    check('zoomed in, it gets sharper', zoomed.needs > first.needs && zoomed.width > first.width, JSON.stringify([first, zoomed]))
    // At an angle it stays an `<img>`, which Chromium draws sharper.
    await page.evaluate(() => {
      const e = window.__slides
      const el = e.elements.findLast((x) => x.type === 'image')
      e.run({ cmd: 'setBox', id: Number(el.id), x: el.x, y: el.y, w: el.width, h: el.height, rot: 12 })
    })
    await page.waitForFunction(() => !document.querySelector('.sc-slide canvas[data-photo]') && document.querySelector('.sc-slide .gr[style*="rotate(12deg)"] img')?.naturalWidth === 3000)
    check('turned, it’s the picture itself', true)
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
