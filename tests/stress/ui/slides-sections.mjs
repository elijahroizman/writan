// Sections in the slide list: added, named, folded, picked, dragged and removed, and there when the
// saved file is opened again.
import { check, done, launch, start } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ viewport: { width: 1400, height: 1000 } })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.waitForFunction(() => window.__slides?.slides?.length === 2)
  const run = (command) => page.evaluate((cmd) => window.__slides.run(cmd), command)
  await run({ cmd: 'duplicateSlides', indexes: [1] })
  await run({ cmd: 'duplicateSlides', indexes: [1] })
  // Each slide known by its notes.
  for (let index = 0; index < 4; index++) await run({ cmd: 'notes', index, text: String(index + 1) })
  const sections = () => page.evaluate(() => window.__slides.sections.map((s) => `${s.name} ${s.count}`).join(', '))
  const order = () => page.evaluate(() => window.__slides.slides.map((s) => s.notes).join(''))
  const heading = (name) => page.locator('.slide-section', { hasText: name })
  const slide = (n) => page.locator('.slide-item').nth(n - 1)
  const pick = (name) => page.getByRole('menuitem', { name, exact: true }).click()

  await slide(3).click({ button: 'right' })
  await pick('Add section')
  const name = page.getByRole('textbox', { name: 'Section name' })
  await name.fill('Results')
  if (shots) await page.screenshot({ path: `${shots}/sections-naming.png` })
  await name.press('Enter')
  check('a section starts at the slide, and takes its name', (await sections()) === 'Default Section 2, Results 2', await sections())
  if (shots) await page.screenshot({ path: `${shots}/sections.png` })

  await heading('Default Section').click({ button: 'right' })
  await pick('Rename section')
  await name.fill('Never')
  await name.press('Escape')
  check('Escape keeps the name', (await sections()).startsWith('Default Section'))

  await heading('Results').click()
  check('a heading picks its slides', (await page.locator('.slide-item[aria-selected=true]').count()) === 2 && (await page.evaluate(() => window.__slides.state.active)) === 2)
  await page.getByRole('button', { name: 'Hide Results' }).click()
  check('its arrow folds them away', (await page.locator('.slide-item').count()) === 2)
  await page.locator('.slide-list').press('ArrowUp')
  check('the arrow keys go on from its heading', (await page.evaluate(() => window.__slides.state.active)) === 1)
  await run({ cmd: 'setActive', index: 3 })
  await slide(4).waitFor()
  check('going to one of them shows them again', (await page.locator('.slide-item').count()) === 4)

  /** Drags from the middle of one place to a point in another. */
  const drag = async (from, to, y) => {
    const [a, b] = [await from.boundingBox(), await to.boundingBox()]
    await page.mouse.move(a.x + a.width / 2, a.y + a.height / 2)
    await page.mouse.down()
    await page.mouse.move(b.x + b.width / 2, b.y + b.height * y, { steps: 5 })
    if (shots && y > 0.5) await page.screenshot({ path: `${shots}/sections-drag.png` })
    await page.mouse.up()
  }
  await drag(slide(1), heading('Results'), 0.9)
  check('a slide dragged under a heading goes in that section', (await sections()) === 'Default Section 1, Results 3' && (await order()) === '2134', `${await sections()} ${await order()}`)
  await drag(slide(2), heading('Results'), 0.2)
  check('and above it, in the one before, in the same place', (await sections()) === 'Default Section 2, Results 2' && (await order()) === '2134', `${await sections()} ${await order()}`)
  await drag(heading('Results'), slide(1), 0.1)
  check('a dragged heading takes its slides along', (await sections()) === 'Results 2, Default Section 2' && (await order()) === '3421', `${await sections()} ${await order()}`)

  const again = await page.evaluate(async () => {
    const e = await window.__slides.constructor.open(window.__slides.save())
    const list = e.sections.map((s) => `${s.name} ${s.count}`).join(', ')
    e.dispose()
    return list
  })
  check('a saved file has them', again === 'Results 2, Default Section 2', again)

  await heading('Results').click({ button: 'right' })
  if (shots) await page.screenshot({ path: `${shots}/sections-menu.png` })
  await pick('Delete section and 2 slides')
  check('a section can go with its slides', (await sections()) === 'Default Section 2' && (await order()) === '21', `${await sections()} ${await order()}`)
  await run({ cmd: 'undo' })
  check('and undo brings both back', (await sections()) === 'Results 2, Default Section 2' && (await order()) === '3421')
  await heading('Default Section').click({ button: 'right' })
  await pick('Remove all sections')
  check('without sections it’s a plain list', (await page.locator('.slide-section').count()) === 0 && (await order()) === '3421')
} finally {
  await done(browser, logs)
}
