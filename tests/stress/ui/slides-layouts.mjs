// Editing layouts and masters: what's changed on them shows on the slides that use them, undoes, and is
// there when the saved file is opened again.
import { check, done, inspectorTab, launch, start } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ viewport: { width: 1400, height: 1000 } })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.waitForFunction(() => window.__slides?.slides?.length === 2)
  const run = (command) => page.evaluate((cmd) => window.__slides.run(cmd), command)
  await page.evaluate(() => window.__slides.applyTheme('Harbor'))
  await page.waitForFunction(() => window.__slides.layouts.length > 5)
  const title = (index) => page.evaluate((i) => JSON.parse(window.__slides.doc.elements(i))[0].textStyle, index)
  const layouts = () => page.evaluate(() => window.__slides.layouts.map((l) => l.name))
  const section = (title) => page.locator('.section').filter({ has: page.locator('.section-title', { hasText: new RegExp(`^${title}$`) }) })
  const shot = (name) => shots && page.screenshot({ path: `${shots}/${name}.png` })

  await run({ cmd: 'setActive', index: 1 })
  await inspectorTab(page, 'Design')
  await page.getByRole('button', { name: 'Edit slide master and layouts' }).click()
  await inspectorTab(page, 'Main')
  const strip = page.getByRole('listbox', { name: 'Layouts' })
  await strip.waitFor()
  check('the slide’s layout opens', (await strip.locator('.slide-item.active .design-name').innerText()).trim() === 'Title and Content')
  await page.waitForTimeout(300)
  await shot('layouts')

  // The title's color on the layout, as anyone would change it: click it, and pick one.
  const frame = await page.evaluate(() => window.__slides.elements.find((e) => e.placeholder === 'title'))
  await run({ cmd: 'selectFrames', ids: [Number(frame.id)] })
  await section('Text').getByPlaceholder('Text color').fill('#C00000')
  await section('Text').getByPlaceholder('Text color').press('Enter')
  check('a color on a layout reaches its slides', (await title(1)).color === '#C00000', JSON.stringify(await title(1)))
  check('and not other layouts’', (await title(0)).color !== '#C00000')
  await shot('layout-text')

  await strip.press('ArrowDown')
  check('the arrow keys go through them', (await strip.locator('.slide-item.active .design-name').innerText()).trim() === 'Title Slide')

  const before = await strip.locator('.slide-item').count()
  await strip.press('Control+d')
  check('Ctrl+D copies the layout', (await strip.locator('.slide-item').count()) === before + 1)
  await page.keyboard.press('Control+z')
  check('and undo takes it away', (await strip.locator('.slide-item').count()) === before)
  await strip.locator('.slide-item').nth(2).click()

  // The master, for all of them.
  await strip.getByRole('option').first().click()
  const master = await page.evaluate(() => window.__slides.elements.find((e) => e.placeholder === 'title'))
  await run({ cmd: 'selectFrames', ids: [Number(master.id)] })
  await section('Text').getByRole('button', { name: /^Underline/ }).click()
  check('an underline on the master reaches every slide', (await title(0)).underline && (await title(1)).underline)
  await run({ cmd: 'selectFrames', ids: [] })
  await shot('master')

  // A layout of one's own.
  await strip.getByRole('option', { name: 'Quote' }).click()
  await page.getByRole('button', { name: 'New layout' }).click()
  await section('Layout').getByLabel('Layout name').fill('Side by side')
  await section('Layout').getByLabel('Layout name').press('Enter')
  await page.getByRole('button', { name: 'Placeholder' }).click()
  await page.getByRole('menuitem', { name: 'Picture' }).click()
  await run({ cmd: 'selectFrames', ids: [] })
  await section('Layout').getByPlaceholder('Background color').fill('#E8EEF4')
  await section('Layout').getByPlaceholder('Background color').press('Enter')
  await page.waitForTimeout(200)
  await shot('new-layout')
  check('Done stays in view', await page.getByRole('button', { name: 'Done', exact: true }).evaluate((el) => el.contains(document.elementFromPoint(el.getBoundingClientRect().x + 9, el.getBoundingClientRect().y + 9))))
  const names = await layouts()
  check('a new layout goes after the one it was made from', names[names.indexOf('Quote') + 1] === 'Side by side', names.join(', '))

  await page.getByRole('button', { name: 'Done' }).click()
  check('Done goes back to the slide', (await page.evaluate(() => window.__slides.state.active)) === 1 && (await page.locator('.slide-item').count()) === 2)
  await section('Slide').locator('select').first().selectOption({ label: 'Side by side' })
  check('a slide can use it', (await page.evaluate(() => window.__slides.background(1))).color === '#e8eef4')
  await run({ cmd: 'editDesigns' })
  check('and then it can’t be deleted', await section('Layout').getByRole('button', { name: 'Slides use this layout' }).isDisabled())
  await page.getByRole('button', { name: 'Done' }).click()

  // A master of one's own, with its theme's colors and fonts, and a slide on it.
  await run({ cmd: 'editDesigns' })
  await strip.getByRole('option').first().click()
  await page.getByRole('button', { name: 'New master' }).click()
  await page.waitForFunction(() => window.__slides.designs.filter((d) => d.master).length === 2)
  await section('Master').getByLabel('Master name').fill('Mine')
  await section('Master').getByLabel('Master name').press('Enter')
  await inspectorTab(page, 'Design')
  await page.getByLabel('Accent 1', { exact: true }).fill('#c0392b')
  await page.locator('label.field', { hasText: /^Headings/ }).locator('select').selectOption('Georgia')
  await inspectorTab(page, 'Main')
  await page.waitForTimeout(200)
  await shot('new-master')
  const theme = (index) => page.evaluate((i) => window.__slides.themeAt(i ?? window.__slides.state.active), index)
  const mine = await theme()
  check('its theme changes', mine.name === 'Mine' && mine.colors.accent1 === '#C0392B' && mine.heading === 'Georgia', JSON.stringify(mine))
  check('and not the other one’s', (await theme(0)).colors.accent1 !== '#C0392B')
  await page.getByRole('button', { name: 'Done' }).click()
  await run({ cmd: 'setActive', index: 0 })
  await section('Slide').locator('select').first().selectOption({ label: 'Title Slide (Mine)' })
  check('a slide goes on its layouts', (await theme(0)).name === 'Mine')

  // Every kind of background.
  const behind = () => page.evaluate(() => window.__slides.background(0))
  const kind = section('Slide').locator('label.field', { hasText: /^Background/ }).locator('select')
  await kind.selectOption('gradient')
  check('a gradient behind a slide', (await behind()).fill?.kind === 'gradient', JSON.stringify(await behind()))
  await shot('gradient')
  await kind.selectOption('pattern')
  check('a pattern', (await behind()).fill?.kind === 'pattern' && (await behind()).fill.fore !== (await behind()).fill.back, JSON.stringify(await behind()))
  await kind.selectOption('picture')
  await section('Slide').getByRole('button', { name: 'Choose picture' }).waitFor()
  const png = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='
  await page.evaluate((b64) => window.__slides.run({ cmd: 'background', indexes: [0], fill: { kind: 'picture', media: window.__slides.doc.addPicture(Uint8Array.from(atob(b64), (c) => c.charCodeAt(0)), 'image/png') } }), png)
  check('a picture', (await behind()).fill?.kind === 'picture')
  await inspectorTab(page, 'Design')
  await section('Slide layouts').getByRole('switch', { name: 'Show the layout’s graphics' }).click()
  check('and without the master’s shapes', (await behind()).master === false)

  const again = await page.evaluate(async () => {
    const e = await window.__slides.constructor.open(window.__slides.save())
    const out = { names: e.layouts.map((l) => l.name), theme: e.themeAt(0).name, fill: e.background(0).fill?.kind, underline: JSON.parse(e.doc.elements(0))[0].textStyle.underline, background: e.background(1).color }
    e.dispose()
    return out
  })
  check('a saved file has it all', again.names.includes('Side by side (Harbor)') === false && again.names.includes('Side by side') && again.theme === 'Mine' && again.fill === 'picture' && again.background === '#e8eef4', JSON.stringify(again))
  while (await run({ cmd: 'undo' }));
  check('undo takes all of it back', !(await layouts()).includes('Side by side'))
} finally {
  await done(browser, logs)
}
