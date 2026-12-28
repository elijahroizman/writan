// Fills, lines and effects: every kind from the inspector, on shapes and a slide's background, saved and opened
// again. SHOTS=folder saves pictures.
import { check, done, launch, shot, start } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ viewport: { width: 1280, height: 1000 } })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.getByRole('textbox', { name: 'Slide', exact: true }).waitFor()
  await page.waitForFunction(() => window.__slides?.slides?.length === 2)
  const run = (command) => page.evaluate((cmd) => window.__slides.run(cmd), command)
  const looks = () => page.evaluate(() => window.__slides.looks)
  const section = (name) => page.locator('.section').filter({ has: page.locator('.section-title').getByText(name, { exact: true }).or(page.locator('.section-title', { hasText: new RegExp(`^${name}$`) })) })
  const field = (name, label) => section(name).locator('.field').filter({ has: page.locator('.field-label', { hasText: label }) }).first()
  const choose = (name, label, option) => field(name, label).locator('select').selectOption({ label: option })
  const type = async (name, label, value) => {
    await field(name, label).locator('input').last().fill(String(value))
    await page.keyboard.press('Enter')
  }
  await page.evaluate(() => {
    const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect width="40" height="40" fill="#ffe"/><circle cx="20" cy="20" r="12" fill="#c33"/></svg>'
    window.__fake.files.set('/dots.svg', new TextEncoder().encode(svg))
    window.__fake.picked = ['/dots.svg']
  })

  await run({ cmd: 'insertShape', preset: 'roundRect' })
  const fill = 'Fill & line'
  await choose(fill, 'Fill', 'Gradient')
  const stops = section(fill).locator('.stop')
  check('a gradient starts with two colors', (await stops.count()) === 2)
  const bar = await section(fill).locator('.stops').boundingBox()
  await page.mouse.click(bar.x + bar.width / 2, bar.y + 4)
  await section(fill).getByPlaceholder('Color', { exact: true }).fill('#FFD43B')
  await page.keyboard.press('Enter')
  let now = await looks()
  check('a click on it adds one', now.fill.stops.length === 3 && now.fill.stops[1].join() === '50,#FFD43B', JSON.stringify(now.fill))
  const stop = await stops.nth(1).boundingBox()
  await page.mouse.move(stop.x + 9, stop.y + 9)
  await page.mouse.down()
  await page.mouse.move(stop.x + 9 + bar.width * 0.25, stop.y + 9, { steps: 3 })
  await page.mouse.up()
  now = await looks()
  check('and dragging it moves it', now.fill.stops[1][0] === 75, JSON.stringify(now.fill.stops))
  await type(fill, '∠', 45)
  await choose('Effects', 'Shadow', 'Bottom right').catch(async () => {
    await page.getByRole('button', { name: 'Effects' }).click()
    await choose('Effects', 'Shadow', 'Bottom right')
  })
  await choose('Effects', 'Reflection', 'Half, touching')
  await type('Effects', 'Glow', 8)
  now = await looks()
  check('effects add up', now.effects.shadow.angle === 45 && now.effects.shadow.color === '#00000066' && now.effects.reflection.size === 55 && now.effects.glow.size === 8, JSON.stringify(now.effects))
  if (shots) {
    await shot(page, `${shots}/fill-gradient.png`, section(fill))
    await shot(page, `${shots}/fill-effects.png`, section('Effects'))
    await shot(page, `${shots}/fill-slide.png`, '.view[data-active=true] .sc-slide')
  }
  await choose('Effects', 'Shadow', 'None')
  check('one goes away alone', !(await looks()).effects.shadow && !!(await looks()).effects.glow)

  await choose(fill, 'Fill', 'Pattern')
  check('a pattern', (await looks()).fill.kind === 'pattern')
  await choose(fill, 'Fill', 'Picture')
  await page.waitForFunction(() => window.__slides.looks.fill.kind === 'picture')
  await section(fill).getByRole('switch', { name: 'Tile' }).click()
  await type(fill, 'Opacity', 60)
  now = await looks()
  check('a picture, in tiles and partly clear', now.fill.tile?.width === 100 && now.fill.alpha === 60, JSON.stringify(now.fill))
  if (shots) await shot(page, `${shots}/fill-picture.png`, section(fill))

  // A line with a gradient, as a file can have: it says so, and changes without losing it.
  await run({ cmd: 'looks', patch: { line: { fill: { kind: 'gradient', stops: [[0, '#FF0000'], [100, '#0000FF']], angle: 0, from: 'center', turns: true } } } })
  await page.waitForTimeout(100)
  const shown = await field(fill, 'Line').locator('select').evaluate((el) => el.selectedOptions[0]?.textContent)
  check('a gradient on a line shows as one', shown === 'Gradient', shown)
  if (shots) await shot(page, `${shots}/line-gradient.png`, section(fill))
  await type(fill, 'Width', 6)
  now = await looks()
  check('and stays when its width changes', now.line.width === 6 && now.line.fill.kind === 'gradient', JSON.stringify(now.line))

  await run({ cmd: 'insertShape', preset: 'line' })
  await choose('Line', 'End', 'Stealth arrow')
  await section('Line').locator('select').filter({ hasText: 'Round dots' }).selectOption({ label: 'Dashes' })
  now = await looks()
  check('a line takes dashes and an arrowhead', now.line.end.kind === 'stealth' && now.line.dash === 'dash' && now.fill === null, JSON.stringify(now))
  if (shots) await shot(page, `${shots}/line.png`, section('Line'))

  // The theme's colors: one picked follows the theme, and shows as picked.
  await run({ cmd: 'insertShape', preset: 'rect' })
  const themeColors = (nth) => section(fill).getByRole('button', { name: 'Theme colors' }).nth(nth)
  const colorOf = async (nth) => {
    await themeColors(nth).click()
    const on = await page.getByRole('menuitem').filter({ has: page.locator('.swatch.on') }).evaluateAll((all) => all.map((b) => b.title))
    await page.keyboard.press('Escape')
    return on.join()
  }
  await themeColors(0).click()
  if (shots) await page.screenshot({ path: `${shots}/theme-colors.png` })
  await page.getByRole('menuitem', { name: 'Accent 2, 40% lighter' }).click()
  const picked = (await looks()).fill.hex
  check('a theme color is picked by its shade', picked.endsWith('@accent2+40') && (await colorOf(0)) === 'Accent 2, 40% lighter', `${picked} ${await colorOf(0)}`)
  await type(fill, 'Opacity', 50)
  await run({ cmd: 'themeColor', index: 0, slot: 'accent2', hex: '#336699' })
  check('and follows the theme, as clear as it was made', (await looks()).fill.hex === '#75A3D180@accent2+40', (await looks()).fill.hex)
  await run({ cmd: 'undo' })
  await run({ cmd: 'undo' })
  await run({ cmd: 'undo' })
  check('undo takes it all back', (await looks()).fill.hex.endsWith('@accent1'), (await looks()).fill.hex)
  await section(fill).getByPlaceholder('Fill color').fill('#123456')
  await page.keyboard.press('Enter')
  check('a plain color isn’t the theme’s', (await looks()).fill.hex === '#123456' && (await colorOf(0)) === '', (await looks()).fill.hex)

  await run({ cmd: 'selectFrames', ids: [] })
  await choose('Slide', 'Background', 'Gradient')
  await section('Slide').locator('select').filter({ hasText: 'Radial' }).selectOption({ label: 'Radial' })
  const background = () => page.evaluate(() => window.__slides.background(0).fill)
  check('a background takes the same fills', (await background()).path === 'circle', JSON.stringify(await background()))
  if (shots) await shot(page, `${shots}/background.png`, section('Slide'))

  // Saved and opened again, it's all there.
  const [before, after] = await page.evaluate(async () => {
    const e = window.__slides
    const all = (e) => e.elements.filter((x) => x.preset && !x.placeholder).map((x) => (e.run({ cmd: 'selectFrames', ids: [Number(x.id)] }), { ...e.looks, fill: { ...e.looks.fill, media: null } }))
    const back = await e.constructor.open(e.doc.save())
    const out = [all(e), all(back)].map((x) => JSON.stringify(x))
    back.dispose()
    return out
  })
  check('it’s the same once saved and opened again', before === after && before.length > 200, `${before}\n${after}`)
} finally {
  await done(browser, logs)
}
