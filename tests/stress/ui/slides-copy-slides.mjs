// Slides copied and cut in the slide list, and pasted in the same presentation and another one, with the
// keyboard and from the menu.
import { check, done, launch, start } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ viewport: { width: 1400, height: 1000 } })
try {
  await start(page)
  /** Opens a new presentation in a tab of its own, and keeps its engine as `name`. */
  const open = async (name, theme) => {
    const before = await page.evaluate(() => (window.__was = window.__slides) && true)
    await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
    await page.waitForFunction((before) => window.__slides?.slides?.length === 2 && (!before || window.__slides !== window.__was), before)
    return page.evaluate(
      async ({ name, theme }) => {
        window[name] = window.__slides
        if (theme) await window[name].applyTheme(theme)
        return window.__workspace.useWorkspace.getState().activeId
      },
      { name, theme },
    )
  }
  const show = (id) => page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), id)
  const run = (deck, command) => page.evaluate(({ deck, command }) => window[deck].run(command), { deck, command })
  const notes = (deck) => page.evaluate((deck) => window[deck].slides.map((s) => s.notes).join(' '), deck)
  const layouts = (deck) => page.evaluate((deck) => window[deck].slides.map((s) => s.layoutName).join(', '), deck)
  const slide = (n) => page.locator('.slide-item:visible').nth(n - 1)
  const picked = () => page.locator('.slide-item[aria-selected=true]:visible').count()
  const key = (k) => page.keyboard.press(`ControlOrMeta+${k}`)
  const menu = async (n, name) => {
    await slide(n).click({ button: 'right' })
    if (shots) await page.screenshot({ path: `${shots}/copy-slides-menu.png` })
    await page.getByRole('menuitem', { name }).click()
  }

  const a = await open('deckA', 'Harbor')
  for (const [index, text] of ['a1', 'a2'].entries()) await run('deckA', { cmd: 'notes', index, text })
  const b = await open('deckB', 'Graphite')
  for (const [index, text] of ['b1', 'b2'].entries()) await run('deckB', { cmd: 'notes', index, text })

  await show(a)
  await slide(1).click()
  await slide(2).click({ modifiers: ['Shift'] })
  await key('c')
  await show(b)
  await slide(1).click()
  await key('v')
  await page.waitForFunction(() => window.deckB.slides.length === 4)
  check('two copied slides go after the one picked in another presentation', (await notes('deckB')) === 'b1 a1 a2 b2', await notes('deckB'))
  check('on the layouts with the same names there', (await layouts('deckB')) === 'Title Slide, Title Slide, Title and Content, Title and Content', await layouts('deckB'))
  check('and are the ones picked now', (await picked()) === 2 && (await page.evaluate(() => window.deckB.state.active)) === 1)
  if (shots) await page.screenshot({ path: `${shots}/copy-slides-pasted.png` })
  await key('z')
  check('one undo takes them back', (await notes('deckB')) === 'b1 b2', await notes('deckB'))

  // Also with the slide itself in focus, but not in the middle of its text.
  const canvas = page.getByRole('textbox', { name: 'Slide', exact: true }).and(page.locator(':visible'))
  await run('deckB', { cmd: 'setActive', index: 1 })
  await canvas.focus()
  await key('v')
  await page.waitForFunction(() => window.deckB.slides.length === 4)
  check('a paste on the slide does the same', (await notes('deckB')) === 'b1 b2 a1 a2', await notes('deckB'))
  await key('z')
  const box = await run('deckB', { cmd: 'insertTextBox' })
  await run('deckB', { cmd: 'beginEdit', id: Number(box), x: null, y: null })
  await canvas.focus()
  await key('v')
  const typed = await page.evaluate((id) => window.deckB.elements.find((e) => e.id === id).text, box)
  check('and in text, their words go in', (await page.evaluate(() => window.deckB.slides.length)) === 2 && typed.length > 3, typed)
  await run('deckB', { cmd: 'endEdit' })

  await menu(1, 'Cut')
  check('Cut in the menu takes the slide out', (await notes('deckB')) === 'b2', await notes('deckB'))
  await menu(1, 'Paste')
  await page.waitForFunction(() => window.deckB.slides.length === 2)
  check('and Paste puts it after the one clicked', (await notes('deckB')) === 'b2 b1', await notes('deckB'))
  await menu(2, 'Copy')
  await show(a)
  await menu(1, 'Paste')
  await page.waitForFunction(() => window.deckA.slides.length === 3)
  check('from the menu, slides go to another presentation too, after the last of the ones picked', (await notes('deckA')) === 'a1 a2 b1', await notes('deckA'))

  // More than the clipboard takes: kept while its presentation is open.
  await page.evaluate(() => {
    const bytes = new Uint8Array(17 << 20)
    for (let i = 0; i < bytes.length; i += 65536) crypto.getRandomValues(bytes.subarray(i, i + 65536))
    window.deckB.run({ cmd: 'setActive', index: 0 })
    window.deckB.doc.insertImage(bytes, 'image/png', 100, 100, 'Big')
    window.deckB.refresh()
  })
  await show(b)
  await slide(1).click()
  await key('c')
  await show(a)
  await slide(3).click()
  await key('v')
  await page.waitForFunction(() => window.deckA.slides.length === 4, null, { timeout: 60_000 })
  check('a slide too big for the clipboard is pasted while its presentation is open', (await notes('deckA')) === 'a1 a2 b1 b2', await notes('deckA'))
  await page.evaluate((id) => {
    window.__workspace.useWorkspace.getState().markDirty(id, false)
    void window.__workspace.useWorkspace.getState().closeTab(id)
  }, b)
  await page.waitForFunction(() => window.deckB.disposed)
  await slide(1).click()
  await key('v')
  await page.getByText('Couldn’t paste the slides').waitFor()
  check('and after that, the paste says why it can’t', (await notes('deckA')) === 'a1 a2 b1 b2')

  // Cut ones are nowhere else, so they stay.
  const c = await open('deckC', 'Dune')
  await page.evaluate(() => {
    const bytes = new Uint8Array(17 << 20)
    for (let i = 0; i < bytes.length; i += 65536) crypto.getRandomValues(bytes.subarray(i, i + 65536))
    window.deckC.doc.insertImage(bytes, 'image/png', 100, 100, 'Big')
    window.deckC.run({ cmd: 'notes', index: 0, text: 'c1' })
  })
  await page.getByRole('button', { name: 'OK' }).click()
  await slide(1).click()
  await key('x')
  await page.waitForFunction(() => window.deckC.slides.length === 1)
  await page.evaluate((id) => {
    window.__workspace.useWorkspace.getState().markDirty(id, false)
    void window.__workspace.useWorkspace.getState().closeTab(id)
  }, c)
  await page.waitForFunction(() => window.deckC.disposed)
  await show(a)
  await slide(1).click()
  await key('v')
  await page.waitForFunction(() => window.deckA.slides.length === 5, null, { timeout: 60_000 })
  check('but cut slides are pasted after that too', (await notes('deckA')) === 'a1 c1 a2 b1 b2', await notes('deckA'))
} finally {
  await done(browser, logs)
}
