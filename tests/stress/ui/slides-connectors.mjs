// Lines attached to shapes: dragging an end onto a shape, moving, resizing and turning the shape, and letting go.
// SHOTS=folder saves pictures. node tests/stress/ui/slides-connectors.mjs   (ENGINE=webkit for WebKit)
import { check, done, launch, shot, start } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ viewport: { width: 1280, height: 860 } })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.getByRole('textbox', { name: 'Slide', exact: true }).waitFor()
  await page.waitForFunction(() => window.__slides?.slides?.length === 2)
  const run = (command) => page.evaluate((cmd) => window.__slides.run(cmd), command)
  const element = (id) => page.evaluate((id) => window.__slides.elements.find((el) => el.id === id), id)
  await run({ cmd: 'setActive', index: 1 })
  await run({ cmd: 'selectFrames', ids: [1, 2, 3] })
  await run({ cmd: 'delete' })
  const add = async (preset, x, y, w, h) => {
    const id = await run({ cmd: 'insertShape', preset })
    await run({ cmd: 'setBox', id: Number(id), x, y, w, h, rot: 0 })
    return String(id)
  }
  const a = await add('rect', 100, 100, 200, 120)
  const b = await add('ellipse', 700, 400, 200, 120)
  const line = await add('bentConnector3', 400, 100, 200, 100)
  await run({ cmd: 'selectFrames', ids: [Number(line)] })
  const slide = await page.locator('.view[data-active=true] .sc-slide').boundingBox()
  const px = slide.width / (await page.evaluate(() => window.__slides.width))
  const at = (x, y) => [slide.x + x * px, slide.y + y * px]
  /** Drags from one place on the slide to another, and calls `held` before letting go. */
  const drag = async (from, to, held) => {
    await page.mouse.move(...at(...from))
    await page.mouse.down()
    await page.mouse.move(...at((from[0] + to[0]) / 2, (from[1] + to[1]) / 2), { steps: 3 })
    await page.mouse.move(...at(...to), { steps: 3 })
    await page.waitForTimeout(50)
    await held?.()
    await page.mouse.up()
  }
  /** Where a line's ends are, for one that isn't turned. */
  const ends = async () => {
    const el = await element(line)
    const [l, r, t, m] = [el.x, el.x + el.width, el.y, el.y + el.height]
    return [[el.flipHorizontal ? r : l, el.flipVertical ? m : t], [el.flipHorizontal ? l : r, el.flipVertical ? t : m]].map((p) => p.map(Math.round)).join(' ')
  }

  /** Whether the ends are there, but for what a mouse can't hit exactly. */
  const ending = async (want) => (await ends()).split(/[ ,]/).every((v, i) => Math.abs(v - want.split(/[ ,]/)[i]) <= 3)

  check('a line has a handle at each end and no others', (await page.locator('.sc-handle.end').count()) === 2 && (await page.locator('[data-handle]').count()) === 0)
  await drag([400, 100], [304, 164], async () => {
    check('a shape shows where a line attaches', (await page.locator('.sc-site').count()) === 4 && (await page.locator('.sc-site.on').count()) === 1)
    if (shots) await shot(page, `${shots}/attaching.png`, '.view[data-active=true] .sc-viewport')
  })
  await drag([600, 200], [697, 463])
  check('both ends are attached where they were dropped', (await element(line)).attached?.join() === `${a},${b}` && (await ending('300,160 700,460')), `${await ends()} ${JSON.stringify(await element(line))}`)

  await drag([800, 460], [900, 260], async () => {
    check('a line shows where it goes while a shape is dragged', (await page.locator(`[data-line="${line}"] path`).count()) === 1)
    if (shots) await shot(page, `${shots}/following.png`, '.view[data-active=true] .sc-viewport')
  })
  check('it follows the shape', (await ending('300,160 800,260')), await ends())
  check('and shows on the slide again', (await page.locator(`.slide-surface [data-id="${line}"]`).first().evaluate((el) => getComputedStyle(el).visibility)) === 'visible')
  await page.keyboard.press('ControlOrMeta+z')
  check('one undo takes back both', (await ending('300,160 700,460')) && (await element(b)).x === 700, await ends())
  await run({ cmd: 'setBox', id: Number(a), x: 100, y: 100, w: 300, h: 200, rot: 0 })
  check('it follows a shape that’s resized', (await ending('400,200 700,460')), await ends())

  await run({ cmd: 'selectFrames', ids: [Number(line)] })
  await drag([700, 460], [600, 620])
  check('an end dragged away lets go', (await element(line)).attached?.join() === `${a},` && (await ending('400,200 600,620')), `${await ends()} ${JSON.stringify((await element(line)).attached)}`)
  const back = await page.evaluate(async () => {
    const e = window.__slides
    const saved = await e.constructor.open(e.doc.save())
    saved.run({ cmd: 'setActive', index: 1 })
    const all = saved.elements.map((el) => el.attached)
    saved.dispose()
    return all
  })
  check('it’s still attached once saved and opened again', back.some((x) => x?.[0] === a && !x[1]), JSON.stringify(back))
} finally {
  await done(browser, logs)
}
