// Objects on a slide: clicking text that runs past its box, a new shape's text, a picture's typed
// size, lining up with the slide, and right-clicks where Writan has no menu.
import { check, done, launch, start } from './harness.mjs'

const { browser, page, logs } = await launch({ viewport: { width: 1280, height: 860 } })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  const canvas = page.getByRole('textbox', { name: 'Slide', exact: true })
  await canvas.waitFor()
  await page.waitForFunction(() => window.__slides?.slides?.length === 2)
  const run = (command) => page.evaluate((cmd) => window.__slides.run(cmd), command)
  const elements = () => page.evaluate(() => window.__slides.elements)
  const last = async () => (await elements()).at(-1)
  const editing = () => page.evaluate(() => window.__slides.state.editing)
  /** A point on the slide, on the screen. */
  const at = async (x, y) => {
    const box = await page.locator('.view[data-active=true] .sc-slide').boundingBox()
    const width = await page.evaluate(() => window.__slides.width)
    return [box.x + (x * box.width) / width, box.y + (y * box.width) / width]
  }

  // Text past its box, over the slide's content box.
  await run({ cmd: 'setActive', index: 1 })
  const content = (await elements())[1]
  await run({ cmd: 'insertTextBox' })
  await run({ cmd: 'insertText', text: 'one\ntwo\nthree\nfour\nfive\nsix' })
  const box = await last()
  const past = await at(box.x + 20, box.y + box.height + 60)
  await page.mouse.click(...past)
  await page.keyboard.type('Z')
  check('a click on text past its box keeps typing in it', (await editing()) === box.id && (await last()).text.includes('Z'), (await last()).text)
  await page.keyboard.press('Escape')
  await run({ cmd: 'selectFrames', ids: [] })
  await page.mouse.dblclick(...past)
  check('a double-click there edits it', (await editing()) === box.id)
  check('the box underneath keeps its text', (await elements())[1].text === content.text)
  await run({ cmd: 'endEdit' })

  // A new shape's text, on a theme with a dark accent.
  await page.evaluate(() => window.__slides.applyTheme('Grove'))
  await run({ cmd: 'addSlide', after: 1, layout: null })
  await run({ cmd: 'insertShape', preset: 'roundRect' })
  await canvas.focus()
  await page.keyboard.type('Label')
  const shape = await last()
  check('a new shape has white text in its middle', shape.textStyle.color === '#ffffff' && shape.textStyle.align === 'center', JSON.stringify(shape.textStyle))
  const drawn = await page.evaluate(() => {
    const spans = [...document.querySelectorAll('.view[data-active=true] .sc-slide .slide-surface span')]
    return getComputedStyle(spans.find((s) => s.textContent === 'Label')).color
  })
  check('and draws it white', drawn === 'rgb(255, 255, 255)', drawn)
  await run({ cmd: 'endEdit' })
  if (process.env.SHOTS) await page.locator('.view[data-active=true] .sc-slide').screenshot({ path: `${process.env.SHOTS}/shape.png` })

  // One object lines up with the slide.
  const size = await page.evaluate(() => ({ w: window.__slides.width, h: window.__slides.height }))
  await run({ cmd: 'setBox', id: Number(shape.id), x: 5, y: 5, w: 200, h: 100, rot: 0 })
  await page.getByRole('button', { name: 'Center across the slide' }).click()
  await page.getByRole('button', { name: 'Align to the slide’s bottom' }).click()
  const placed = await last()
  check('one object lines up with the slide', Math.abs(placed.x + 100 - size.w / 2) < 1 && Math.abs(placed.y + 100 - size.h) < 1, `${placed.x}, ${placed.y}`)
  await run({ cmd: 'duplicate' })
  const two = (await elements()).slice(-2)
  await run({ cmd: 'selectFrames', ids: two.map((x) => Number(x.id)) })
  await page.getByRole('radio', { name: 'Line the objects up with the slide' }).click()
  await page.getByRole('button', { name: 'Align to the slide’s right' }).click()
  check('several objects line up with the slide', (await elements()).slice(-2).every((x) => Math.abs(x.x + x.width - size.w) < 1))

  // A picture keeps its proportions when its width or height is typed.
  await page.evaluate(async () => {
    const c = document.createElement('canvas')
    c.width = 300
    c.height = 100
    c.getContext('2d').fillRect(0, 0, 300, 100)
    const blob = await new Promise((r) => c.toBlob(r))
    window.__slides.doc.insertImage(new Uint8Array(await blob.arrayBuffer()), 'image/png', 300, 100, 'wide')
    window.__slides.refresh()
  })
  const type = async (label, value) => {
    const field = page.locator('.view[data-active=true] label.field').filter({ has: page.locator('.field-label', { hasText: new RegExp(`^${label}$`) }) }).last().locator('input')
    await field.fill(String(value))
    await field.press('Enter')
    const { width, height } = await last()
    return [Math.round(width), Math.round(height)].join()
  }
  check('typing a picture’s width keeps its proportions', (await type('W', 150)) === '150,50')
  check('typing its height does too', (await type('H', 100)) === '300,100')
  await run({ cmd: 'selectFrames', ids: [Number(shape.id)] })
  check('a shape’s width changes alone', (await page.evaluate((id) => window.__slides.elements.find((x) => x.id === id), shape.id)).height === 100)

  // Right-clicks. The web view's menu, whose Refresh reloads the app, shows unless the page stops it.
  const webMenu = (selector) =>
    page.evaluate((s) => {
      const el = document.querySelector(s)
      const r = el.getBoundingClientRect()
      const e = new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: r.left + 2, clientY: r.top + 2 })
      el.dispatchEvent(e)
      return !e.defaultPrevented
    }, selector)
  for (const s of ['.canvas-bar', '.notes-head', '.titlebar', '.slide-list', '.view[data-active=true] .sc-viewport']) check(`no web view menu on ${s}`, !(await webMenu(s)))
  check('text fields keep it, for paste and spelling', await webMenu('textarea[aria-label="Speaker notes"]'))
  await page.locator('.slide-item').first().click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Duplicate slide' }).waitFor()
  check('Writan’s own menus still open', true)
} finally {
  await done(browser, logs)
}
