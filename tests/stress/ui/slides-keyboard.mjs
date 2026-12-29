// Turning slides with the keyboard in the editor, and the keys for objects, slides and the show.
import { launch, settled, start, check, done } from './harness.mjs'

const { browser, page, logs } = await launch({ tauri: false })
// How many times the page has asked for full screen without an answer yet.
await page.addInitScript(() => {
  window.__asking = 0
  const ask = Element.prototype.requestFullscreen
  Element.prototype.requestFullscreen = function (...args) {
    window.__asking++
    return ask.apply(this, args).finally(() => window.__asking--)
  }
})
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  const canvas = page.getByRole('textbox', { name: 'Slide', exact: true })
  await canvas.waitFor()
  const run = (command) => page.evaluate((cmd) => window.__slides.run(cmd), command)
  const active = () => page.evaluate(() => window.__slides.state.active)
  const press = async (key) => {
    await page.keyboard.press(key)
    return active()
  }

  // A new deck has a title slide and a content slide.
  await page.waitForFunction(() => window.__slides?.slides?.length === 2)
  await run({ cmd: 'addSlide', after: 1, layout: null })
  await run({ cmd: 'setActive', index: 0 })
  await canvas.focus()

  // Text being edited keeps the arrows for its caret.
  await run({ cmd: 'setActive', index: 0 })
  await run({ cmd: 'insertTextBox' })
  const box = (await page.evaluate(() => window.__slides.elements)).at(-1)
  await run({ cmd: 'beginEdit', id: Number(box.id), x: null, y: null })
  await canvas.focus()
  await page.keyboard.type('ab')
  check('Left arrow while editing text stays on the slide', (await press('ArrowLeft')) === 0)
  await page.keyboard.type('X')
  check('Left arrow while editing text moves the caret', (await page.evaluate((id) => window.__slides.elements.find((x) => x.id === id)?.text, box.id)) === 'aXb')
  await page.keyboard.press('Escape')
  await page.keyboard.press('Escape')
  check('after leaving the text, Right arrow turns the slide again', (await press('ArrowRight')) === 1)

  // Tab in a list: its level at the start of an item, and a tab in it.
  await page.evaluate(() => window.__slides.applyTheme('Harbor'))
  await run({ cmd: 'setActive', index: 1 })
  const list = await page.evaluate(() => window.__slides.elements.find((x) => x.text.includes('Second point')).id)
  await run({ cmd: 'selectText', id: Number(list), anchor: [[1], 0], focus: [[1], 0] })
  await canvas.focus()
  const level = () => page.evaluate(() => JSON.parse(window.__slides.doc.selectedText()).level)
  const bullets = () => page.evaluate(() => [...document.querySelectorAll('.sc-slide .slide-surface span')].map((s) => s.textContent).filter((t) => t.length === 1).join(''))
  await page.keyboard.press('Tab')
  const drawn = await settled(bullets, (b) => b === '•–•')
  check('Tab at the start of an item moves it a level in, with that level’s bullet', (await level()) === 1 && drawn === '•–•', `${await level()} ${drawn}`)
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/levels.png` })
  await page.keyboard.press('Shift+Tab')
  await page.keyboard.press('ArrowRight')
  await page.keyboard.press('Tab')
  const tabbed = await page.evaluate((id) => window.__slides.elements.find((x) => x.id === id).text, list)
  check('Shift+Tab moves it back, and Tab after a letter types a tab', (await level()) === 0 && tabbed.includes('S\tecond'), tabbed)
  await page.getByRole('button', { name: 'Increase indent' }).click()
  await page.keyboard.type('!')
  check('the inspector moves it from anywhere in it, and typing goes on', (await level()) === 1 && (await page.evaluate((id) => window.__slides.elements.find((x) => x.id === id).text, list)).includes('S\t!econd'))
  await page.keyboard.press('Escape')
  await page.keyboard.press('Escape')

  // Keys for objects.
  const count = () => page.evaluate(() => ({ slides: window.__slides.slides.length, objects: window.__slides.elements.length, types: window.__slides.elements.map((x) => x.type) }))
  await run({ cmd: 'setActive', index: 2 })
  await run({ cmd: 'insertShape', preset: 'rect' })
  await canvas.focus()
  let before = await count()

  // In the slide list, what they did is undone from there too.
  await page.getByRole('listbox', { name: 'Slides' }).focus()
  await page.keyboard.press('Control+d')
  const copied = (await count()).slides
  await page.keyboard.press('Control+z')
  check('a slide copied in the slide list is undone there', copied === before.slides + 1 && (await count()).slides === before.slides)
  await run({ cmd: 'setActive', index: 2 })

  // They leave text that's being typed alone, on the slide and in the notes.
  await run({ cmd: 'insertTextBox' })
  await canvas.focus()
  await page.keyboard.type('typed')
  before = await count()
  const show = page.locator('.present')
  for (const key of ['Control+d', 'Control+g', 'Control+Shift+G', 'Control+m', 'Control+Enter', 'Control+Shift+Enter']) await page.keyboard.press(key)
  const after = await count()
  const typed = await page.evaluate(() => window.__slides.elements.at(-1).text)
  check('while text is typed on the slide, those keys do nothing', JSON.stringify(after) === JSON.stringify(before) && typed === 'typed' && (await show.count()) === 0, JSON.stringify({ before, after, typed }))
  await page.getByRole('textbox', { name: 'Speaker notes' }).focus()
  for (const key of ['Control+d', 'Control+m', 'Control+Enter']) await page.keyboard.press(key)
  check('nor in the speaker notes', JSON.stringify(await count()) === JSON.stringify(before) && (await show.count()) === 0)

  // F5 types nothing, so it plays from there as in PowerPoint, with what was typed kept.
  await page.keyboard.type('Noted')
  for (const [key, slide] of [['F5', 1], ['Shift+F5', 3], ['Alt+F5', 3]]) {
    await page.getByRole('textbox', { name: 'Speaker notes' }).focus()
    await run({ cmd: 'setActive', index: 2 })
    await page.getByRole('textbox', { name: 'Speaker notes' }).focus()
    await page.keyboard.press(key)
    await show.waitFor()
    const place = await page.locator('.present-hud, .presenter-count').textContent()
    check(`${key} plays from the speaker notes`, place.trim().startsWith(`${slide} /`), place)
    await page.keyboard.press('Escape')
    await show.waitFor({ state: 'detached' })
  }
  check('and keeps the note', (await page.evaluate(() => window.__slides.slides[2].notes)) === 'Noted')
  await run({ cmd: 'beginEdit', id: Number((await page.evaluate(() => window.__slides.elements.at(-1))).id), x: null, y: null })
  await canvas.focus()
  await page.keyboard.press('End')
  await page.keyboard.type(' more')
  await page.keyboard.press('F5')
  await show.waitFor()
  check('F5 plays while text is typed on the slide, and keeps the text', (await page.evaluate(() => window.__slides.slides.length && JSON.parse(window.__slides.doc.elements(2)).at(-1).text)) === 'typed more')
  await page.keyboard.press('Escape')
  await show.waitFor({ state: 'detached' })

  // In a browser, Escape in full screen can reach the show only as full screen ending.
  const full = () => page.evaluate(() => !!document.fullscreenElement)
  // The shows before can still be on their way in or out, and would be taken for this one.
  await page.waitForFunction(() => !window.__asking && !document.fullscreenElement)
  await page.keyboard.press('F5')
  await show.waitFor()
  await page.waitForFunction(() => document.fullscreenElement)
  await page.evaluate(() => document.exitFullscreen())
  await show.waitFor({ state: 'detached' })
  check('leaving full screen ends the show', !(await full()))
  await page.keyboard.press('F5')
  await page.keyboard.press('Escape')
  await show.waitFor({ state: 'detached' })
  await page.waitForTimeout(500)
  check('Escape before the show fills the screen leaves nothing full screen', !(await full()))

  // Caps Lock makes N and P capitals. With Ctrl they're the app's own keys, not the show's.
  const place = async () => (await page.locator('.present-hud').textContent()).trim()[0]
  await page.keyboard.press('F5')
  await show.waitFor()
  const places = []
  for (const key of ['N', 'n', 'P', 'p']) {
    await page.keyboard.press(key)
    places.push(await place())
  }
  check('N and P turn the slides, with Caps Lock too', places.join('') === '2321', places.join(''))
  await page.keyboard.press('Escape')
  await show.waitFor({ state: 'detached' })

  // From a hidden slide, the show starts at the visible one after it, or else before it.
  for (const [hidden, slide] of [[1, 2], [2, 2]]) {
    await run({ cmd: 'toggleHidden', indexes: [hidden] })
    await run({ cmd: 'setActive', index: hidden })
    await page.keyboard.press('Shift+F5')
    await show.waitFor()
    check(`from hidden slide ${hidden + 1} of 3, the show starts at the nearest one`, (await place()) === String(slide), await place())
    await page.keyboard.press('Escape')
    await show.waitFor({ state: 'detached' })
    await run({ cmd: 'toggleHidden', indexes: [hidden] })
  }
} finally {
  await done(browser, logs)
}
