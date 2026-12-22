// The layout check's sidebar block: it lists each problem in the samples built by
// tests/stress/gen/layout-check-samples.py, selects one when it's clicked, and its button fixes
// it. SHOTS=dir saves screenshots of the block.
import { writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { check, done, launch, open, start } from './harness.mjs'

const samples = resolve(import.meta.dirname, '../samples')
const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ viewport: { width: 1400, height: 1000 } })

const block = () => page.locator('.view[data-active=true] section').filter({ has: page.locator('.section-title', { hasText: /^Check$/ }) })
const items = () => block().locator('.check-item')
const texts = () => items().allInnerTexts()

/** Whether `found` has a problem matching `re` (or hasn't, with `expected` false). */
function lists(name, found, re, expected = true) {
  const ok = found.some((t) => re.test(t)) === expected
  check(name, ok, ok ? '' : found.join('\n'))
}

async function checkLayout() {
  const b = block()
  await b.scrollIntoViewIfNeeded()
  await b.getByRole('button', { name: 'Check layout' }).click()
  await b.locator('.check-list, .ed-empty').first().waitFor()
}

try {
  await start(page)

  // A presentation: each kind of problem the check finds in a deck.
  await open(page, `${samples}/L1-layout-check.pptx`)
  await page.waitForFunction(() => window.__slides?.slides.length === 4)
  await checkLayout()
  const deck = await texts()
  lists('lists text past its box', deck, /Slide 2[\s\S]*runs \d+ px past the bottom/)
  lists('lists the title that moves', deck, /Slide 3[\s\S]*title is 14 px lower/)
  lists('lists shapes nearly lined up', deck, /Slide 4[\s\S]*3 pixels (left|right) of lining up its left edge/)
  lists('lists hard-to-read text', deck, /Slide 4[\s\S]*hard to read on its background/)
  lists('lists a font this computer lacks', deck, /Writan Missing Sans isn’t on this computer/)
  lists('lists a font the rest of the deck doesn’t use', deck, /is in Liberation Serif, and the rest of the presentation uses/)
  if (shots) await block().screenshot({ path: `${shots}/check-pptx.png` })

  // view_document's screenshot: the slide on screen, cropped from the webview's own picture.
  const seen = await page.evaluate(async () => {
    const { viewOnScreen } = await window.__loadAgentScreenTestApi()
    const tab = window.__workspace.useWorkspace.getState().activeId
    const shown = window.__slides.state.active
    const on = await viewOnScreen(tab, 'pptx', window.__slides, { slide: shown + 1 }, window.__slides)
    const off = await viewOnScreen(tab, 'pptx', window.__slides, { slide: ((shown + 1) % 4) + 1 }, window.__slides)
    return { text: on?.text, data: on?.pictures?.[0]?.data ?? '', off, snapshots: window.__fake.snapshots ?? 0 }
  })
  if (shots && seen.data) writeFileSync(`${shots}/view-document.jpg`, Buffer.from(seen.data, 'base64'))
  check('view_document takes a screenshot of the slide on screen', /A screenshot of Writan’s window/.test(seen.text ?? '') && seen.data.length > 1000 && seen.snapshots >= 1, JSON.stringify({ text: seen.text, snapshots: seen.snapshots }))
  check('a slide that isn’t on screen is left to the drawing', seen.off === null)

  // The shapes' id tags leave the text readable, and stay on the picture.
  const tags = await page.evaluate(async () => {
    const { placeTags, textBoxes } = await window.__loadAgentScreenTestApi()
    const e = window.__slides
    const ctx = document.createElement('canvas').getContext('2d')
    const over = (a, b) => Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x) > 0.5 && Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y) > 0.5
    return e.slides.map((_, i) => {
      const marks = JSON.parse(e.doc.elements(i)).map((el) => ({ label: el.id, x: el.x, y: el.y, w: el.width, h: el.height }))
      const text = textBoxes(ctx, e.paintItems(i), e.styles)
      const placed = placeTags(marks, marks.map(() => ({ w: 20, h: 19 })), text, { x: 0, y: 0, w: e.width, h: e.height })
      return {
        text: text.length,
        tags: placed.length,
        covered: placed.filter((t) => text.some((b) => over(t, b))).length,
        off: placed.filter((t) => t.x < 0 || t.y < 0 || t.x + t.w > e.width || t.y + t.h > e.height).length,
        stacked: placed.filter((t, k) => placed.some((o, j) => j < k && over(t, o))).length,
      }
    })
  })
  check('no id tag covers text, another tag, or leaves the slide', tags.every((t) => t.text && t.tags && !t.covered && !t.off && !t.stacked), JSON.stringify(tags))

  // Clicking a problem shows it: its slide, with its shape picked.
  await items().filter({ hasText: /title is 14 px lower/ }).locator('.check-text').click()
  const picked = await page.evaluate(() => ({ active: window.__slides.state.active, frames: window.__slides.state.frames }))
  check('clicking a problem goes to its slide and picks its shape', picked.active === 2 && picked.frames.length === 1, JSON.stringify(picked))

  // Its button fixes it, and the list follows.
  const before = await items().count()
  await items().filter({ hasText: /title is 14 px lower/ }).locator('.check-fix').click()
  await page.waitForFunction((n) => document.querySelectorAll('.view[data-active=true] .check-item').length === n - 1, before)
  check('fixing the moved title lines it up', !(await texts()).some((t) => /title is 14 px lower/.test(t)))
  await items().filter({ hasText: /runs \d+ px past the bottom/ }).locator('.check-fix').click()
  await page.waitForFunction(() => ![...document.querySelectorAll('.view[data-active=true] .check-item')].some((el) => /past the bottom/.test(el.textContent)))
  check('fixing the overflow makes the text fit', true)
  await page.evaluate(() => window.__slides.run({ cmd: 'undo' }))
  await page.waitForFunction(() => [...document.querySelectorAll('.view[data-active=true] .check-item')].some((el) => /past the bottom/.test(el.textContent)))
  check('undo takes a fix back in one step, and the list follows', true)

  // A deck on a theme whose layouts draw panels beside and behind the text.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.waitForFunction(() => window.__slides?.slides.length === 2)
  const wrong = []
  for (const theme of ['Grove', 'Harbor', 'Summit', 'Meridian', 'Graphite', 'Dune', 'Copper', 'Gallery', 'Standard']) {
    await page.evaluate(async (name) => {
      const e = window.__slides
      await e.applyTheme(name)
      e.run({ cmd: 'deleteSlides', indexes: e.slides.map((_, i) => i).slice(1) })
      for (const l of e.layouts) {
        e.run({ cmd: 'addSlide', after: e.slides.length - 1, layout: l.path })
        for (const el of e.elements.filter((x) => x.placeholder)) {
          e.run({ cmd: 'beginEdit', id: Number(el.id), x: null, y: null })
          e.run({ cmd: 'insertText', text: 'Some words' })
          e.run({ cmd: 'endEdit' })
        }
      }
    }, theme)
    if (!(await block().locator('.check-list, .ed-empty').count())) await checkLayout()
    await page.waitForTimeout(600)
    wrong.push(...(await texts()).filter((t) => /hard to read|title is|lining up/.test(t)).map((t) => `${theme}: ${t}`))
  }
  check('nothing is wrong with the themes’ own layouts', wrong.length === 0, wrong.join('\n'))

  // Text the person made hard to read is still listed, and its fix makes it easier.
  const contrastOf = () => page.evaluate(() => window.__slides.elements.find((x) => x.placeholder === 'body')?.textStyle.color)
  await page.evaluate(async () => {
    const e = window.__slides
    await e.applyTheme('Grove')
    e.run({ cmd: 'setActive', index: e.slides.findIndex((s) => s.layoutName === 'Title and Content') })
    const body = e.elements.find((x) => x.placeholder === 'body')
    e.run({ cmd: 'selectFrames', ids: [Number(body.id)] })
    e.run({ cmd: 'textStyle', patch: { color: '#e8efe9' } })
  })
  const pale = items().filter({ hasText: /hard to read/ })
  await pale.waitFor()
  check('pale text on the light panel gets black, not white', /Make the text black/.test(await pale.innerText()), await pale.innerText())
  await pale.locator('.check-fix').click()
  await pale.waitFor({ state: 'detached' })
  check('and the fix makes it easy to read', (await contrastOf()) === '#000000', await contrastOf())

  // With a thin dark strip behind part of it, black would read worse there: listed, without a fix.
  await page.evaluate(() => {
    const e = window.__slides
    const body = e.elements.find((x) => x.placeholder === 'body')
    e.run({ cmd: 'textStyle', patch: { color: '#e8efe9' } })
    const id = Number(e.run({ cmd: 'insertShape', preset: 'rect' }))
    e.run({ cmd: 'line', hex: null, width: 0 })
    e.run({ cmd: 'fill', hex: '101010' })
    e.run({ cmd: 'setBox', id, x: body.x + 41, y: body.y, w: 3, h: body.height, rot: 0 })
    e.run({ cmd: 'restack', how: 'back' })
  })
  await pale.waitFor()
  check('no fix that lowers the contrast of any of the text', (await pale.locator('.check-fix').count()) === 0, await pale.innerText())

  // An agent's fix_problem, on text in a dark box that's both too long and hard to read. The two
  // fixes depend on each other: the color reads only once the text is in its box.
  const agentFix = (options) =>
    page.evaluate(async ({ behind, problem }) => {
      const e = window.__slides
      const { runCheckTool } = await window.__loadAgentCheckTestApi()
      e.run({ cmd: 'addSlide', after: e.slides.length - 1, layout: null })
      e.run({ cmd: 'selectFrames', ids: e.elements.map((x) => Number(x.id)) })
      e.run({ cmd: 'delete' })
      const id = Number(e.run({ cmd: 'insertShape', preset: 'rect' }))
      e.run({ cmd: 'fill', hex: behind ? null : '1E1E1E' })
      e.run({ cmd: 'setBox', id, x: 100, y: 420, w: 500, h: 90, rot: 0 })
      e.run({ cmd: 'beginEdit', id, x: null, y: null })
      e.run({ cmd: 'insertText', text: behind ? 'Across light and dark' : 'First point\nSecond point\nThird point\nFourth point\nFifth point' })
      e.run({ cmd: 'endEdit' })
      e.run({ cmd: 'textStyle', patch: { color: behind ? '#444444' : '#333333', fontSize: 20 } })
      if (behind) {
        for (const [x, w, hex] of [[100, 250, '000000'], [350, 250, 'ffffff']]) {
          const half = Number(e.run({ cmd: 'insertShape', preset: 'rect' }))
          e.run({ cmd: 'fill', hex })
          e.run({ cmd: 'line', hex: null, width: 0 })
          e.run({ cmd: 'setBox', id: half, x, y: 420, w, h: 90, rot: 0 })
          e.run({ cmd: 'restack', how: 'back' })
        }
      }
      const contrast = `contrast:${e.slides.length}:${id}`
      const found = runCheckTool('check_document', 'pptx', e, {}).text
      let answer
      try {
        const r = runCheckTool('fix_problem', 'pptx', e, { problem: problem === 'all' ? 'all' : contrast })
        answer = r.text + r.after()
      } catch (err) {
        answer = `ERROR ${err.message}`
      }
      return { found: found.includes(contrast), left: runCheckTool('check_document', 'pptx', e, {}).text.includes(contrast), color: e.elements.find((x) => Number(x.id) === id).textStyle.color, answer }
    }, options)
  const both = await agentFix({ problem: 'all' })
  check('fix_problem fixes text that’s too long and hard to read', both.found && !both.left && both.color === '#ffffff', JSON.stringify(both))
  const split = await agentFix({ behind: true })
  check('with no color that reads everywhere, it says why and changes nothing', split.found && split.color === '#444444' && /ERROR .*Neither black nor white is easy to read on everything behind it/.test(split.answer), JSON.stringify(split))

  // A Word document.
  await open(page, `${samples}/L1-layout-check.docx`)
  await page.locator('.view[data-active=true] .docx-page').first().waitFor()
  await checkLayout()
  const word = await texts()
  lists('Word: lists the empty heading', word, /Heading 2 heading is empty/)
  lists('Word: lists the paragraph in another font', word, /is in Courier New, and the rest of the Normal text/)
  lists('Word: lists the paragraph in another size', word, /is in 15 pt/)
  if (shots) await block().screenshot({ path: `${shots}/check-docx.png` })
  await items().filter({ hasText: /heading is empty/ }).getByRole('button', { name: 'Delete it' }).click()
  await page.waitForFunction(() => ![...document.querySelectorAll('.view[data-active=true] .check-item')].some((el) => /heading is empty/.test(el.textContent)))
  check('Word: deleting the empty heading clears it', true)
  await items().filter({ hasText: /is in Courier New/ }).getByRole('button', { name: 'Match the rest' }).click()
  await page.waitForFunction(() => ![...document.querySelectorAll('.view[data-active=true] .check-item')].some((el) => /Courier New/.test(el.textContent)))
  check('Word: matching the rest gives the paragraph its style’s font, and the problem goes', true)

  // view_document gives the whole page: a screenshot only when all of it is on screen.
  const pageShot = () => page.evaluate(async () => {
    const { viewOnScreen } = await window.__loadAgentScreenTestApi()
    const shot = await viewOnScreen(window.__workspace.useWorkspace.getState().activeId, 'docx', window.__docxEditor, { page: 1 }, window.__docxEditor)
    return shot?.text ?? null
  })
  const pageBox = await page.locator('.view[data-active=true] .docx-page').first().boundingBox()
  const tall = await pageShot()
  check('Word: a page taller than the window is left to the drawing', pageBox.height > 1000 && tall === null, `${pageBox.height} ${tall}`)
  await page.setViewportSize({ width: 1400, height: 1400 })
  await page.locator('.view[data-active=true] .docx-viewport').evaluate((el) => (el.scrollTop = 0))
  await page.waitForTimeout(300)
  const whole = await pageShot()
  check('Word: a page all on screen is a screenshot', /Page 1 of \d+, .*A screenshot/.test(whole ?? ''), String(whole))
  await page.setViewportSize({ width: 1400, height: 1000 })

  // A workbook.
  await open(page, `${samples}/L1-layout-check.xlsx`)
  await page.waitForFunction(() => !!window.__sheets)
  await checkLayout()
  const book = await texts()
  lists('Excel: lists the number stored as text', book, /Sales!B3[\s\S]*1,350 is stored as text/)
  lists('Excel: leaves an ID with a leading zero alone', book, /00042/, false)
  lists('Excel: lists the broken reference', book, /Sales!B5[\s\S]*#REF!/)
  if (shots) await block().screenshot({ path: `${shots}/check-xlsx.png` })
  await items().filter({ hasText: /1,350/ }).getByRole('button', { name: 'Make it a number' }).click()
  await page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 2, 1)).input === '1350')
  const sum = await page.evaluate(() => JSON.parse(window.__sheets.doc.cell(0, 3, 1)).display)
  check('Excel: making it a number puts it in the sum', sum === '2550', sum)
  // A chart on top of the numbers.
  await page.evaluate(() => {
    const e = window.__sheets
    const n = e.run({ cmd: 'addChart', sheet: 0, range: { r0: 0, c0: 0, r1: 3, c1: 1 }, kind: 'column' })
    e.run({ cmd: 'moveChart', sheet: 0, index: n, x: 70, y: 10, w: 300, h: 200 })
  })
  const covers = items().filter({ hasText: /covers [A-Z]+\d+.*something in/ })
  await covers.first().waitFor()
  lists('Excel: lists a chart that covers filled cells', await texts(), /Sales!B1[\s\S]*covers B1:/)
  await covers.first().getByRole('button', { name: 'Move it beside them' }).click()
  await page.waitForFunction(() => ![...document.querySelectorAll('.view[data-active=true] .check-item')].some((el) => /covers/.test(el.textContent)))
  check('Excel: moving it beside them clears it', true)

  // A new presentation keeps its titles in plain text boxes: one that doesn't match the others.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument?.('pptx'))
  await page.waitForFunction(() => window.__slides?.slides.length === 2 && window.__slides.layouts.length === 1)
  await page.evaluate(() => {
    const e = window.__slides
    for (let i = 0; i < 3; i++) e.run({ cmd: 'duplicateSlides', indexes: [1] })
    e.run({ cmd: 'setActive', index: 3 })
    e.run({ cmd: 'selectFrames', ids: [2] })
    e.run({ cmd: 'setBox', id: 2, x: 102, y: 58, w: 1075, h: 96, rot: 0 })
    // Smaller than the text under it, but still the box named Title.
    e.run({ cmd: 'textStyle', patch: { fontFamily: 'Calibri', fontSize: 18, bold: false } })
  })
  await checkLayout()
  const plain = await texts()
  lists('lists a plain title that doesn’t match the others', plain, /Slide 4[\s\S]*title is Calibri 18 pt, and the other slides’ titles are .* 34 pt bold[\s\S]*16 px further right/)
  lists('and leaves the title slide alone', plain, /Slide 1[\s\S]*title is/, false)
  await items().filter({ hasText: /title is Calibri/ }).getByRole('button', { name: 'Match the others' }).click()
  await page.waitForFunction(() => ![...document.querySelectorAll('.view[data-active=true] .check-item')].some((el) => /title is Calibri/.test(el.textContent)))
  const matched = await page.evaluate(() => [2, 3].map((i) => { const { x, y, width, height, textStyle } = JSON.parse(window.__slides.doc.elements(i)).find((el) => el.id === '2'); return JSON.stringify({ x, y, width, height, textStyle }) }))
  check('matching the others gives it their place and look', matched[0] === matched[1], matched.join(' '))
} finally {
  await done(browser, logs)
}
