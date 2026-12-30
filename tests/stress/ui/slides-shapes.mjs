// Shapes: the gallery, the yellow handles that change one, making one into another, and action buttons
// in a slideshow. SHOTS=folder saves pictures.
import { check, done, inspectorTab, launch, shot, start } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ viewport: { width: 1280, height: 860 } })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.getByRole('textbox', { name: 'Slide', exact: true }).waitFor()
  await page.waitForFunction(() => window.__slides?.slides?.length === 2)
  const run = (command) => page.evaluate((cmd) => window.__slides.run(cmd), command)
  const last = () => page.evaluate(() => window.__slides.elements.at(-1))
  const insert = async (name) => {
    await run({ cmd: 'selectFrames', ids: [] })
    await inspectorTab(page, 'Edit')
    await page.getByRole('button', { name: 'Shape', exact: true }).click()
    await page.getByRole('menuitem', { name, exact: true }).click()
    return last()
  }

  await page.getByRole('button', { name: 'Shape', exact: true }).click()
  const menu = page.getByRole('menu')
  await menu.waitFor()
  check('the gallery has all of Office’s shapes', (await menu.getByRole('menuitem').count()) === 168, `${await menu.getByRole('menuitem').count()}`)
  check('each has a picture', (await menu.locator('.menu-item').evaluateAll((items) => items.filter((i) => !i.querySelector('path')?.getAttribute('d')).length)) === 0)
  if (shots) await shot(page, `${shots}/gallery.png`)
  await page.keyboard.press('Escape')

  const star = await insert('8-point star')
  check('a new star is as wide as it’s high', star.preset === 'star8' && star.width === star.height, JSON.stringify(star))
  await run({ cmd: 'delete' })

  // The head of an arrow, dragged by its handle.
  const arrow = await insert('Right arrow')
  const handles = page.locator('.sc-handle.adjust')
  check('an arrow has two handles', (await handles.count()) === 2)
  const head = await handles.nth(1).boundingBox()
  const at = [head.x + head.width / 2, head.y + head.height / 2]
  await page.mouse.move(...at)
  await page.mouse.down()
  await page.mouse.move(at[0] - 40, at[1], { steps: 4 })
  await page.locator('.sc-adjusts path').waitFor()
  if (shots) await shot(page, `${shots}/adjusting.png`, '.view[data-active=true] .sc-viewport')
  await page.mouse.up()
  const longer = await last()
  const px = await page.evaluate(() => document.querySelector('.view[data-active=true] .sc-slide').getBoundingClientRect().width / window.__slides.width)
  // An arrow's `adj2` is its head's length, in 100,000ths of its shorter side.
  const grown = (((longer.adjust?.find(([name]) => name === 'adj2')?.[1] ?? 0) - 50_000) / 100_000) * arrow.height * px
  check('dragging one makes the head longer', Math.abs(grown - 40) < 2, `${grown}`)
  check('and nothing else', longer.x === arrow.x && longer.width === arrow.width)
  await page.keyboard.press('ControlOrMeta+z')
  check('undo takes it back', !(await last()).adjust)

  await page.getByRole('button', { name: 'Change shape' }).click()
  await page.getByRole('menuitem', { name: 'Heart', exact: true }).click()
  const heart = await last()
  check('a shape can become another', heart.preset === 'heart' && heart.id === arrow.id && heart.width === arrow.width)

  // An action button in a slideshow: anywhere else on the second slide, a click ends the show.
  await run({ cmd: 'setActive', index: 1 })
  await insert('Beginning')
  await inspectorTab(page, 'Document')
  await page.getByRole('button', { name: 'Play from this slide' }).click()
  const place = page.locator('.present-hud')
  await place.filter({ hasText: '2 / 2' }).waitFor()
  const stage = await page.locator('.present').boundingBox()
  await page.mouse.click(stage.x + stage.width / 2, stage.y + stage.height / 2)
  await place.filter({ hasText: '1 / 2' }).waitFor()
  check('an action button goes where it says', true)
  await page.keyboard.press('Escape')

  // Another one, to a certain slide.
  await run({ cmd: 'setActive', index: 0 })
  await run({ cmd: 'addSlide', after: 1 })
  await run({ cmd: 'setActive', index: 0 })
  await insert('Blank')
  await page.locator('.field').filter({ hasText: 'On click' }).locator('select').selectOption({ label: 'Slide 3' })
  check('a click can go to a certain slide', /^slide:/.test((await last()).jump ?? ''), JSON.stringify((await last()).jump))
  await inspectorTab(page, 'Document')
  await page.getByRole('button', { name: 'Play from this slide' }).click()
  await place.filter({ hasText: '1 / 3' }).waitFor()
  await page.mouse.click(stage.x + stage.width / 2, stage.y + stage.height / 2)
  await place.filter({ hasText: '3 / 3' }).waitFor()
  check('and does in the slideshow', true)
} finally {
  await done(browser, logs)
}
