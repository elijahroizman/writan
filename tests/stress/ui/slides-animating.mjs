// Animating in the inspector and on the slide: adding effects, how, when and in what order they play, motion
// paths dragged and drawn, playing them, and what's saved. SHOTS=dir saves screenshots.
// node tests/stress/ui/slides-animating.mjs   (ENGINE=webkit for WebKit)
import JSZip from 'jszip'
import { launch, start, open, check, done, shot } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.waitForFunction(() => window.__slides?.slides.length === 2)
  const star = await page.evaluate(() => {
    const e = window.__slides
    e.run({ cmd: 'beginEdit', id: 2, x: null, y: null })
    e.run({ cmd: 'insertText', text: 'Plans for the spring' })
    e.run({ cmd: 'endEdit' })
    e.run({ cmd: 'insertShape', preset: 'star5' })
    return e.state.frames[0]
  })
  const view = page.locator('.view[data-active="true"]')
  const section = view.locator('section.section', { has: page.locator('.section-title', { hasText: /^Animations$/ }) })
  const rows = section.locator('.act-grid.one').first().locator('.act')
  const field = (label) => section.locator('label.field', { hasText: label })
  const choose = (label, option) => field(label).locator('select').selectOption({ label: option })
  const type = async (label, value) => {
    await field(label).locator('input').fill(value)
    await page.keyboard.press('Enter')
  }
  const select = (...ids) => page.evaluate((ids) => window.__slides.run({ cmd: 'selectFrames', ids: ids.map(Number) }), ids)
  /** Each effect in short: `4 entr 10/0 click 0+500`. */
  const list = () =>
    page.evaluate(() =>
      window.__slides.animations(0).flatMap((s) =>
        s.effects.map((e) => `${s.trigger ? `on ${s.trigger}: ` : ''}${e.frame}${e.paragraphs ? `p${e.paragraphs[0]}` : ''} ${e.class} ${e.preset}/${e.subtype} ${e.start} ${e.delayMs}+${e.durationMs}${e.repeat === 1 ? '' : ` x${e.repeat}`}`),
      ),
    )
  const is = async (name, want) => {
    const got = await list()
    check(name, JSON.stringify(got) === JSON.stringify(want), JSON.stringify(got))
  }
  const playing = view.locator('[data-animating]')
  const add = async (kind) => {
    await section.getByRole('button', { name: 'Add animation' }).click()
    await page.getByRole('menuitem', { name: kind, exact: true }).click()
  }

  const ran = page
    .waitForFunction((id) => document.querySelector(`[data-animating] .gr[data-id="${id}"]`)?.getAnimations().length, star, { timeout: 5000, polling: 'raf' })
    .then(() => true, () => false)
  await add('Entrance')
  check('a new animation plays on the slide', await ran)
  await playing.waitFor({ state: 'detached', timeout: 3000 })
  await is('and is a fade on a click', [`${star} entr 10/0 click 0+500`])
  check('the slide list marks the slide', (await view.locator('.slide-transition-mark[title="Animations"]').count()) === 1)

  await choose('Effect', 'Fly in')
  await choose('Direction', 'From left')
  await type('Lasts', '1.5')
  await type('Delay', '0.25')
  await choose('Repeat', '2 times')
  await is('its effect, direction, length, delay and repeats can be set', [`${star} entr 2/8 click 250+1500 x2`])
  await page.keyboard.press('Escape')

  await add('Emphasis')
  await choose('Effect', 'Grow or shrink')
  await type('Size', '40')
  await choose('Start', 'After previous')
  await add('Exit')
  await choose('Effect', 'Wipe')
  await is('one shape can have several', [`${star} entr 2/8 click 250+1500 x2`, `${star} emph 6/0 after 0+2000`, `${star} exit 22/4 click 0+500`])
  check('an amount is kept', await page.evaluate(() => /<p:by x="40000" y="40000"\/>/.test(window.__slides.animations(0)[0].effects[1].markup)))
  if (shots) await shot(page, `${shots}/slides-animating-list.png`)

  // Two shapes at once: the second goes with the first.
  await select(2, 3)
  await add('Entrance')
  check('of two shapes the second starts with the first', (await list()).slice(3).join() === '2 entr 10/0 click 0+500,3 entr 10/0 with 0+500', (await list()).join())
  check('rows say what each is on, and its click', /Fade, Plans for the spring/.test(await rows.nth(3).innerText()) && /3/.test(await rows.nth(3).innerText()), (await rows.allInnerTexts()).join(' | '))
  await rows.nth(4).click()
  check('picking one selects its shape', (await page.evaluate(() => window.__slides.state.frames.join())) === '3')
  await section.getByRole('button', { name: 'Play earlier' }).click()
  check('one can play earlier', (await list())[3].startsWith('3 entr'), (await list()).join())
  const [from, to] = [await rows.nth(3).boundingBox(), await rows.nth(0).boundingBox()]
  await page.mouse.move(from.x + 40, from.y + from.height / 2)
  await page.mouse.down()
  await page.mouse.move(from.x + 40, from.y - 20, { steps: 4 })
  await page.mouse.move(to.x + 40, to.y + 4, { steps: 6 })
  await page.mouse.up()
  check('and be dragged to another place', (await list())[0].startsWith('3 entr'), (await list()).join())
  await page.evaluate(() => (window.__slides.run({ cmd: 'undo' }), window.__slides.run({ cmd: 'undo' })))
  check('undo puts them back', (await list())[4].startsWith('3 entr'), (await list()).join())
  await page.evaluate(() => (window.__slides.run({ cmd: 'redo' }), window.__slides.run({ cmd: 'undo' })))

  // A click on another shape starts it.
  await rows.nth(4).click()
  await choose('Start', 'On a click on Plans for the spring')
  check('a click on a shape can start one', (await list())[4] === 'on 2: 3 entr 10/0 click 0+500', (await list()).join())
  await choose('Start', 'On click')
  check('and the slide’s own again', (await list())[4] === '3 entr 10/0 click 0+500', (await list()).join())
  await section.getByRole('button', { name: 'Remove animation' }).click()
  check('one can be removed', (await list()).length === 4)

  // A motion path: chosen, dragged by a point, reversed.
  await select(star)
  await add('Motion path')
  await playing.waitFor({ state: 'detached', timeout: 5000 })
  const pathOf = () => page.evaluate(() => window.__slides.animations(0).flatMap((s) => s.effects).findLast((e) => e.path)?.path)
  check('a new path goes a quarter of the slide to the right', (await pathOf()) === 'M 0 0 L 0.25 0', await pathOf())
  const grip = view.locator('.motion-path.picked .motion-point').last()
  const g = await grip.boundingBox()
  const slide = await view.locator('.sc-slide').first().boundingBox()
  await page.mouse.move(g.x + 4, g.y + 4)
  await page.mouse.down()
  await page.mouse.move(g.x + 4 - slide.width * 0.1, g.y + 4 + slide.height * 0.2, { steps: 5 })
  await page.mouse.up()
  const dragged = (await pathOf()).match(/-?[\d.]+/g).map(Number)
  check('its end can be dragged', Math.abs(dragged[2] - 0.15) < 0.01 && Math.abs(dragged[3] - 0.2) < 0.01, await pathOf())
  if (shots) await shot(page, `${shots}/slides-animating-path.png`)
  await choose('Effect', 'Shape')
  await playing.waitFor({ state: 'detached', timeout: 5000 })
  check('it can be a shape', (await pathOf()).endsWith('Z') && (await view.locator('.motion-path.picked .motion-handle').count()) === 8, await pathOf())

  // Changed the moment it stops playing, before React has run the effects of that render.
  await page.evaluate(() => {
    const view = document.querySelector('.view[data-active="true"]')
    let played = false
    new MutationObserver((_, seen) => {
      const playing = !!view.querySelector('[data-animating]')
      if (playing || !played) return void (played ||= playing)
      seen.disconnect()
      const effect = [...view.querySelectorAll('label.field')].find((l) => l.textContent.startsWith('Effect')).querySelector('select')
      effect.value = [...effect.options].find((o) => o.label === 'Wave').value
      effect.dispatchEvent(new Event('change', { bubbles: true }))
      window.__changedAt = effect.selectedOptions[0].label
    }).observe(view, { childList: true, subtree: true })
  })
  await section.getByRole('button', { name: 'Play this animation' }).click()
  await page.waitForFunction(() => window.__changedAt, null, { timeout: 5000 })
  await playing.waitFor()
  await playing.waitFor({ state: 'detached', timeout: 5000 })
  const shownEffect = await field('Effect').locator('select').evaluate((el) => el.selectedOptions[0].label)
  check('one changed as it stops playing stays picked', shownEffect === 'Wave' && (await list()).at(-1).startsWith(`${star} path 40/`), `${shownEffect}: ${(await list()).join()}`)

  // Drawn on the slide: two clicks, then a double-click.
  await choose('Effect', 'Custom path')
  await view.locator('.motion-paths.drawing').waitFor()
  await page.mouse.click(slide.x + slide.width * 0.7, slide.y + slide.height * 0.3)
  await page.mouse.click(slide.x + slide.width * 0.8, slide.y + slide.height * 0.7)
  await page.mouse.dblclick(slide.x + slide.width * 0.3, slide.y + slide.height * 0.8)
  await playing.waitFor({ timeout: 3000 })
  const drawn = (await pathOf()).match(/-?[\d.]+/g).map(Number)
  check('a path can be drawn', drawn.length === 8 && Math.abs(drawn[2] - 0.2) < 0.02 && Math.abs(drawn[6] + 0.2) < 0.02, await pathOf())
  await page.keyboard.press('Shift')
  await playing.waitFor({ state: 'detached', timeout: 1000 })
  check('a key stops what’s playing', true)
  check('and it’s still only one animation', (await list()).length === 5, (await list()).join())

  // Text a paragraph at a time, on the second slide.
  await page.evaluate(() => {
    const e = window.__slides
    e.run({ cmd: 'setActive', index: 1 })
    e.run({ cmd: 'selectFrames', ids: [Number(e.elements.find((el) => el.text.includes('\n')).id)] })
  })
  await add('Entrance')
  await section.getByRole('switch', { name: 'By paragraph' }).click()
  const byParagraph = () => page.evaluate(() => window.__slides.animations(1)[0].effects.map((e) => String(e.paragraphs)).join(' '))
  check('text can come in by paragraph, as one row', (await byParagraph()) === '0,0 1,1 2,2' && (await rows.count()) === 1, await byParagraph())
  await choose('Start', 'After previous')
  check('and is set as one', await page.evaluate(() => window.__slides.animations(1)[0].effects.every((e) => e.start === 'after')))

  // Saved and opened again.
  const before = await page.evaluate(() => [0, 1].map((i) => window.__slides.animations(i).map((s) => s.effects.map(({ markup, ...e }) => e))))
  const bytes = await page.evaluate(() => [...window.__slides.save()])
  const xml = await (await JSZip.loadAsync(new Uint8Array(bytes))).file('ppt/slides/slide1.xml').async('string')
  const ids = [...xml.matchAll(/<p:cTn [^>]*?\bid="(\d+)"/g)].map((m) => Number(m[1]))
  check('the file has one timing, its nodes numbered in order', xml.split('<p:timing>').length === 2 && ids.every((id, i) => id === i + 1), ids.join())
  check('with builds for the shapes', new RegExp(`<p:bldP spid="${star}" grpId="0" animBg="1"/>`).test(xml), xml.match(/<p:bldLst>.*<\/p:bldLst>/)?.[0])
  await page.evaluate((bytes) => window.__fake.files.set('/out/Animated.pptx', Object.assign(new Uint8Array(bytes), { mtime: 1 })), bytes)
  await open(page, ['/out/Animated.pptx'])
  await page.waitForFunction(() => window.__slides?.slides[0]?.animated && !window.__slides.state.dirty)
  const again = await page.evaluate(() => [0, 1].map((i) => window.__slides.animations(i).map((s) => s.effects.map(({ markup, ...e }) => e))))
  check('and opens as it was', JSON.stringify(again) === JSON.stringify(before), JSON.stringify(again).slice(0, 600))

  // In the slideshow the shape ends up where its path does.
  await page.evaluate((star) => {
    const e = window.__slides
    const effects = e.animations(0)[0].effects
    e.animate(0, { do: 'remove', on: effects.flatMap((x, i) => (x.class === 'path' ? [] : [[0, i]])) })
    e.animate(0, { do: 'set', on: [[0, 0]], start: 'after', durationMs: 300, path: 'M 0 0 L 0.2 -0.1' })
    window.__star = star
    const w = window.__workspace
    w.getEditor(w.useWorkspace.getState().activeId).actions['pptx.present-start']()
  }, star)
  await page.locator('.present .slide-surface').first().waitFor()
  await page.waitForTimeout(1200)
  const moved = await page.evaluate(() => {
    const el = [...document.querySelectorAll('.present .slide-surface')].at(-1).querySelector(`:scope > [data-id="${window.__star}"]`)
    return [new DOMMatrix(getComputedStyle(el).transform).e / window.__slides.width, new DOMMatrix(getComputedStyle(el).transform).f / window.__slides.height]
  })
  // Colors and text by letter leave the drawing as it was when they're gone back over or removed.
  await page.keyboard.press('Escape')
  await page.locator('.present').waitFor({ state: 'detached' })
  await page.evaluate(() => {
    const e = window.__slides
    e.animate(0, { do: 'remove', on: [[0, 0]] })
    const target = '<p:tgtEl><p:spTgt/></p:tgtEl>'
    const color = `<p:cTn xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" presetID="3" presetClass="emph" presetSubtype="2" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:animClr clrSpc="rgb" dir="cw"><p:cBhvr><p:cTn dur="200" fill="hold"/>${target}<p:attrNameLst><p:attrName>style.color</p:attrName></p:attrNameLst></p:cBhvr><p:to><a:srgbClr val="FF0000"/></p:to></p:animClr></p:childTnLst></p:cTn>`
    e.animate(0, { do: 'add', frame: 2, markup: color })
    const [place] = e.animate(0, { do: 'add', frame: 2, markup: color.replace('FF0000', '00FF00').replace('<p:childTnLst>', '<p:iterate type="lt"><p:tmPct val="10000"/></p:iterate><p:childTnLst>') }).places
    e.animate(0, { do: 'set', on: [place], repeat: 0 })
    const w = window.__workspace
    w.getEditor(w.useWorkspace.getState().activeId).actions['pptx.present-start']()
  })
  await page.locator('.present .slide-surface').first().waitFor()
  const title = () => page.evaluate(() => {
    const el = [...document.querySelectorAll('.present .slide-surface')].at(-1).querySelector(':scope > [data-id="2"]')
    return { html: el.outerHTML, color: getComputedStyle(el.querySelector('span')).color, letters: el.querySelectorAll('span span').length, going: el.getAnimations({ subtree: true }).filter((a) => a.playState === 'running').length }
  })
  const plain = await title()
  await page.keyboard.press('ArrowRight')
  await page.waitForTimeout(500)
  const red = await title()
  await page.keyboard.press('ArrowRight')
  await page.waitForTimeout(1500)
  const looping = await title()
  check('letters go on until the next click', red.color === 'rgb(255, 0, 0)' && looping.letters === 17 && looping.going >= 17, JSON.stringify([red.color, looping.letters, looping.going]))
  await page.keyboard.press('ArrowLeft')
  await page.keyboard.press('ArrowLeft')
  await page.waitForTimeout(200)
  check('going back leaves the drawing as it was', (await title()).html === plain.html, (await title()).html)
  await page.keyboard.press('ArrowRight')
  await page.waitForTimeout(400)
  await page.evaluate(() => window.__slides.animate(0, { do: 'remove', on: [[0, 0], [0, 1]] }))
  await page.waitForTimeout(200)
  check('and so does taking the animations away', (await title()).html === plain.html, (await title()).html)
  check('the slideshow plays a motion path, and leaves the shape at its end', Math.abs(moved[0] - 0.2) < 0.001 && Math.abs(moved[1] + 0.1) < 0.001, moved.join())
} finally {
  await done(browser, logs)
}
