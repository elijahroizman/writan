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
} finally {
  await done(browser, logs)
}
