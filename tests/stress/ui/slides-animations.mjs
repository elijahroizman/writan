// The slideshow plays a slide's object animations a click at a time before moving on, and going
// back undoes them. The deck is a sample with an animation timeline added here.
// node tests/stress/ui/slides-animations.mjs   (ENGINE=webkit for WebKit)
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, check, done } from './harness.mjs'

const S = resolve(import.meta.dirname, '../samples')
const ctn = (id, attrs, body) => `<p:cTn id="${id}" ${attrs}>${body}</p:cTn>`
const at = (delay) => `<p:stCondLst><p:cond delay="${delay}"/></p:stCondLst>`
let n = 2
const tgt = (spid, para) => `<p:spTgt spid="${spid}">${para == null ? '' : `<p:txEl><p:pRg st="${para}" end="${para}"/></p:txEl>`}</p:spTgt>`
const effect = (spid, cls, preset, subtype, nodeType, dur, para) =>
  `<p:par>${ctn(++n, `presetID="${preset}" presetClass="${cls}" presetSubtype="${subtype}" fill="hold" nodeType="${nodeType}"`, `${at(0)}<p:childTnLst>` +
    `<p:set><p:cBhvr>${ctn(++n, 'dur="1" fill="hold"', at(cls === 'exit' ? dur - 1 : 0))}<p:tgtEl>${tgt(spid, para)}</p:tgtEl><p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="${cls === 'exit' ? 'hidden' : 'visible'}"/></p:to></p:set>` +
    `<p:animEffect transition="${cls === 'exit' ? 'out' : 'in'}" filter="fade"><p:cBhvr>${ctn(++n, `dur="${dur}"`, '')}<p:tgtEl>${tgt(spid, para)}</p:tgtEl></p:cBhvr></p:animEffect>` +
    `</p:childTnLst>`)}</p:par>`
const group = (delay, ...effects) => `<p:par>${ctn(++n, 'fill="hold"', `${at(delay)}<p:childTnLst>${effects.join('')}</p:childTnLst>`)}</p:par>`
const click = (...groups) => `<p:par>${ctn(++n, 'fill="hold"', `${at('indefinite')}<p:childTnLst>${groups.join('')}</p:childTnLst>`)}</p:par>`
// Click 1 fades in box 2, then box 3 flies up after it; click 2 fades box 4 out; clicks 3 and 4
// build list 20 a paragraph at a time. Clicking box 6 fades box 7 in through its own trigger sequence.
const trigger =
  `<p:seq concurrent="1" nextAc="seek">${ctn(++n, 'dur="indefinite" nodeType="interactiveSeq"', `<p:stCondLst><p:cond evt="onClick" delay="0"><p:tgtEl><p:spTgt spid="30"/></p:tgtEl></p:cond></p:stCondLst><p:childTnLst>` +
    click(group(0, effect(31, 'entr', 10, 0, 'clickEffect', 350))) +
    `</p:childTnLst>`)}</p:seq>`
const timing =
  `<p:timing><p:tnLst><p:par>${ctn(1, 'dur="indefinite" restart="never" nodeType="tmRoot"', `<p:childTnLst><p:seq concurrent="1" nextAc="seek">${ctn(2, 'dur="indefinite" nodeType="mainSeq"', `<p:childTnLst>` +
    click(group(0, effect(2, 'entr', 10, 0, 'clickEffect', 400)), group(400, effect(3, 'entr', 2, 4, 'afterEffect', 300))) +
    click(group(0, effect(4, 'exit', 10, 0, 'clickEffect', 300))) +
    click(group(0, effect(20, 'entr', 10, 0, 'clickEffect', 300, 0))) +
    click(group(0, effect(20, 'entr', 10, 0, 'clickEffect', 300, 1))) +
    `</p:childTnLst>`)}</p:seq>${trigger}</p:childTnLst>`)}</p:par></p:tnLst></p:timing>`

const zip = await JSZip.loadAsync(readFileSync(`${S}/S1-pptx-evil-links.pptx`))
const slide = await zip.file('ppt/slides/slide1.xml').async('string')
const list =
  '<p:sp><p:nvSpPr><p:cNvPr id="20" name="List"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="274320" y="3200400"/><a:ext cx="5486400" cy="1371600"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>' +
  '<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>First point</a:t></a:r></a:p><a:p><a:r><a:t>Second point</a:t></a:r></a:p></p:txBody></p:sp>'
const shape = (id, name, x, y, cx, cy, color, text) =>
  `<p:sp><p:nvSpPr><p:cNvPr id="${id}" name="${name}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="${x}" y="${y}"/><a:ext cx="${cx}" cy="${cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="${color}"/></a:solidFill></p:spPr>` +
  `<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>${text}</a:t></a:r></a:p></p:txBody></p:sp>`
const triggerBox = shape(30, 'Trigger', 7315200, 4389120, 1371600, 548640, '4472C4', 'Trigger')
const triggeredBox = shape(31, 'Triggered', 3657600, 1828800, 1828800, 914400, '70AD47', 'Triggered')
zip.file('ppt/slides/slide1.xml', slide.replace('</p:spTree>', `${list}${triggerBox}${triggeredBox}</p:spTree>`).replace('</p:sld>', `${timing}</p:sld>`))
mkdirSync('/tmp/writan-stress', { recursive: true })
const deck = '/tmp/writan-stress/slides-animations.pptx'
writeFileSync(deck, await zip.generateAsync({ type: 'nodebuffer' }))

const { browser, page, logs } = await launch()
try {
  await start(page)
  await open(page, deck)
  await page.waitForFunction(() => window.__slides, null, { timeout: 20000 })
  await page.waitForTimeout(1500)
  await page.evaluate(() => { const w = window.__workspace; w.getEditor(w.useWorkspace.getState().activeId).actions['pptx.present-start']() })
  await page.locator('.present .slide-surface').first().waitFor()
  await page.waitForTimeout(300)
  // Which of boxes 2-5 show, and whether any is still animating.
  const shown = () =>
    page.evaluate(() => {
      const surface = [...document.querySelectorAll('.present .slide-surface')].at(-1)
      const box = (id) => surface.querySelector(`:scope > [data-id="${id}"]`)
      return {
        shown: [2, 3, 4, 5].filter((id) => box(id) && getComputedStyle(box(id)).visibility !== 'hidden'),
        animating: [2, 3, 4, 5].some((id) => box(id)?.getAnimations().length),
      }
    })
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b)

  let s = await shown()
  check('frames that enter later are hidden when the slide comes up', same(s.shown, [4, 5]), JSON.stringify(s))
  const triggerState = () =>
    page.evaluate(() => {
      const surface = [...document.querySelectorAll('.present .slide-surface')].at(-1)
      const box = (id) => surface.querySelector(`:scope > [data-id="${id}"]`)
      return {
        shown: [30, 31].filter((id) => box(id) && getComputedStyle(box(id)).visibility !== 'hidden'),
        animating: [30, 31].some((id) => box(id)?.getAnimations().length),
      }
    })
  let t = await triggerState()
  check('a shape-triggered entrance starts hidden without taking a slideshow click', same(t.shown, [30]), JSON.stringify(t))
  await page.evaluate(() => {
    const surface = [...document.querySelectorAll('.present .slide-surface')].at(-1)
    surface.innerHTML = surface.innerHTML
  })
  await page.waitForTimeout(100)
  t = await triggerState()
  check('redrawing the slide keeps the triggered target hidden', same(t.shown, [30]), JSON.stringify(t))
  const triggerPoint = await page.evaluate(() => {
    const r = [...document.querySelectorAll('.present .slide-surface')].at(-1).querySelector(':scope > [data-id="30"]').getBoundingClientRect()
    return { x: r.x + r.width / 2, y: r.y + r.height / 2 }
  })
  await page.mouse.click(triggerPoint.x, triggerPoint.y)
  await page.waitForTimeout(120)
  t = await triggerState()
  check('clicking the trigger shape plays its own animation', t.animating && same(t.shown, [30, 31]), JSON.stringify(t))
  await page.waitForTimeout(500)
  t = await triggerState()
  check('the triggered animation holds its final state', same(t.shown, [30, 31]) && !t.animating, JSON.stringify(t))
  // Box 2 has a link, but while it's hidden a click on it plays the next step instead.
  const hiddenBox = await page.evaluate(() => {
    const r = [...document.querySelectorAll('.present .slide-surface')].at(-1).querySelector(':scope > [data-id="2"]').getBoundingClientRect()
    return { x: r.x + r.width / 2, y: r.y + r.height / 2 }
  })
  await page.mouse.click(hiddenBox.x, hiddenBox.y)
  await page.waitForTimeout(150)
  s = await shown()
  check('a click starts the first step and plays it', s.animating && s.shown.includes(2), JSON.stringify(s))
  check('a hidden frame\'s link does not take the click', (await page.evaluate(() => window.__fake.opened)).length === 0)
  await page.waitForTimeout(1200)
  s = await shown()
  check('the effect set to follow the clicked one plays after it', same(s.shown, [2, 3, 4, 5]) && !s.animating, JSON.stringify(s))
  // Reordering the current slide must not replay its completed animation step.
  await page.evaluate(() => {
    const e = window.__slides
    e.run({ cmd: 'addSlide', after: 0, layout: null })
    e.run({ cmd: 'moveSlide', from: 0, to: 1 })
  })
  await page.waitForTimeout(100)
  s = await shown()
  check('reordering the current slide does not replay its completed animation step', same(s.shown, [2, 3, 4, 5]) && !s.animating, JSON.stringify(s))
  await page.evaluate(() => {
    const e = window.__slides
    e.run({ cmd: 'moveSlide', from: 1, to: 0 })
    e.run({ cmd: 'deleteSlides', indexes: [1] })
  })
  await page.keyboard.press('ArrowRight')
  await page.waitForTimeout(900)
  s = await shown()
  check('the next click plays the exit', same(s.shown, [2, 3, 5]) && !s.animating, JSON.stringify(s))
  await page.keyboard.press('ArrowLeft')
  await page.waitForTimeout(200)
  s = await shown()
  check('going back undoes the last step', same(s.shown, [2, 3, 4, 5]), JSON.stringify(s))
  await page.keyboard.press('ArrowLeft')
  await page.waitForTimeout(200)
  s = await shown()
  check('going back again returns to the slide as it came up', same(s.shown, [4, 5]), JSON.stringify(s))
  // Which paragraphs of list 20 show.
  const points = () =>
    page.evaluate(() => {
      const list = [...document.querySelectorAll('.present .slide-surface')].at(-1).querySelector(':scope > [data-id="20"]')
      return [0, 1].filter((p) => getComputedStyle(list.querySelector(`[data-id="p${p}"]`)).visibility !== 'hidden')
    })
  check('a list built a paragraph at a time starts with none of them', same(await points(), []), JSON.stringify(await points()))
  for (let i = 0; i < 3; i++) {
    await page.keyboard.press('ArrowRight')
    await page.waitForTimeout(1300)
  }
  check('the click after the exit shows only the first paragraph', same(await points(), [0]), JSON.stringify(await points()))
  await page.keyboard.press('ArrowRight')
  await page.waitForTimeout(600)
  check('the next click shows the second paragraph', same(await points(), [0, 1]), JSON.stringify(await points()))
  await page.keyboard.press('ArrowLeft')
  await page.waitForTimeout(200)
  check('going back hides the second paragraph again', same(await points(), [0]), JSON.stringify(await points()))
  check('the slideshow is still running', (await page.locator('.present').count()) === 1)

  // Presenter view on a second screen: the presenter sees the same steps as the audience.
  await page.keyboard.press('Escape')
  await page.locator('.present').waitFor({ state: 'detached' })
  await page.evaluate(() => window.__slides.run({ cmd: 'setActive', index: 0 }))
  await page.getByRole('textbox', { name: 'Slide', exact: true }).focus()
  const opened = page.context().waitForEvent('page')
  await page.keyboard.press('Alt+F5')
  const audience = await opened
  const boxes = (where, slide) => where.evaluate((sel) => { const surface = [...document.querySelectorAll(sel)].at(-1); return [2, 3, 4, 5].filter((id) => getComputedStyle(surface.querySelector(`:scope > [data-id="${id}"]`)).visibility !== 'hidden') }, slide)
  await audience.locator('.present .slide-surface').first().waitFor({ state: 'attached' })
  await page.locator('.presenter-current .slide-surface').waitFor()
  await audience.waitForFunction(() => document.querySelector('.audience').style.visibility !== 'hidden')
  check('presenter view hides what enters later too', same(await boxes(audience, '.present .slide-surface'), [4, 5]) && same(await boxes(page, '.presenter-current .slide-surface'), [4, 5]))
  check('and counts the clicks left', /after 4 more clicks/.test(await page.locator('.presenter-side h2').first().textContent()), await page.locator('.presenter-side h2').first().textContent())
  await page.keyboard.press('ArrowRight')
  await page.waitForTimeout(1300)
  check('a click’s animation plays for the audience, and shows done for the presenter', same(await boxes(audience, '.present .slide-surface'), [2, 3, 4, 5]) && same(await boxes(page, '.presenter-current .slide-surface'), [2, 3, 4, 5]))
} finally {
  await done(browser, logs)
}
