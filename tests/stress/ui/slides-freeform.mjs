// Freeforms: drawing a curve, a freeform and a scribble, and editing the points of shapes and lines.
// SHOTS=folder saves pictures. node tests/stress/ui/slides-freeform.mjs   (ENGINE=webkit for WebKit)
import JSZip from 'jszip'
import { check, done, launch, shot, start } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ viewport: { width: 1280, height: 860 } })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.getByRole('textbox', { name: 'Slide', exact: true }).waitFor()
  await page.waitForFunction(() => window.__slides?.slides?.length === 2)
  const run = (command) => page.evaluate((cmd) => window.__slides.run(cmd), command)
  await run({ cmd: 'setActive', index: 1 })
  await run({ cmd: 'selectFrames', ids: [1, 2, 3] })
  await run({ cmd: 'delete' })
  const count = () => page.evaluate(() => window.__slides.elements.length)
  const last = () => page.evaluate(() => window.__slides.elements.at(-1))
  /** The last shape's lines, with their points where they are on the slide. */
  const lines = () =>
    page.evaluate(() => {
      const e = window.__slides
      const { shape, box } = e.shapePoints(e.elements.at(-1).id)
      const on = ([x, y]) => [x + box.x, y + box.y].map(Math.round)
      return shape.flatMap((f) => f.lines).map((l) => ({ closed: l.closed, curves: l.legs.map((leg) => !!leg.curve), points: [l.from, ...l.legs.map((leg) => leg.to)].map(on) }))
    })
  const slide = await page.locator('.view[data-active=true] .sc-slide').boundingBox()
  const px = slide.width / (await page.evaluate(() => window.__slides.width))
  const to = (x, y) => page.mouse.move(slide.x + x * px, slide.y + y * px)
  const click = async (x, y) => {
    await to(x, y)
    await page.mouse.down()
    await page.mouse.up()
  }
  const near = (a, b, off = 3) => a.length === b.length && a.every((p, i) => Math.hypot(p[0] - b[i][0], p[1] - b[i][1]) <= off)
  const tool = async (name) => {
    await page.getByRole('button', { name: 'Shape', exact: true }).click()
    await page.getByRole('menuitem', { name, exact: true }).click()
    await page.locator('.path-marks.drawing').waitFor()
  }

  await tool('Curve')
  for (const p of [[100, 300], [300, 150], [500, 400], [550, 500]]) await click(...p)
  await page.keyboard.press('Backspace')
  await to(700, 250)
  if (shots) await shot(page, `${shots}/drawing.png`, '.view[data-active=true] .sc-viewport')
  await click(700, 250)
  await page.keyboard.press('Enter')
  let [line] = await lines()
  check('a curve goes through the points clicked, but the one taken back', near(line.points, [[100, 300], [300, 150], [500, 400], [700, 250]]) && line.curves.every(Boolean) && !line.closed, JSON.stringify(line))
  check('it’s open, so it has no fill, and is selected', (await last()).shapeStyle.fillMode === 'none' && (await page.evaluate(() => window.__slides.state.frames.length)) === 1)

  await tool('Freeform')
  for (const p of [[800, 200], [1000, 150], [1150, 300], [900, 450], [803, 203]]) await click(...p)
  ;[line] = await lines()
  check('a freeform closes where it started', line.closed && near(line.points, [[800, 200], [1000, 150], [1150, 300], [900, 450], [800, 200]]) && (await last()).shapeStyle.fillMode === 'solid', JSON.stringify(line))
  const drawn = await count()

  await tool('Scribble')
  await to(100, 600)
  await page.mouse.down()
  for (let i = 1; i <= 100; i++) await to(100 + i * 4, 600 + 50 * Math.sin(i / 8))
  await page.mouse.up()
  ;[line] = await lines()
  const wave = await last()
  check('a scribble is a few curves near where it was drawn', (await count()) === drawn + 1 && line.points.length < 25 && line.curves.some(Boolean) && Math.abs(wave.height - 100) < 4 && Math.abs(wave.width - 400) < 2, JSON.stringify([line.points.length, wave.height]))

  await tool('Freeform')
  await click(200, 200)
  await click(300, 200)
  await page.keyboard.press('Escape')
  check('Escape draws nothing', (await count()) === drawn + 1 && !(await page.locator('.path-marks').count()))

  // A square's points.
  await run({ cmd: 'delete' })
  await run({ cmd: 'insertShape', preset: 'rect', square: true })
  const { id, x, y, width } = await last()
  await run({ cmd: 'setBox', id: Number(id), x, y, w: width, h: width, rot: 0 })
  await page.getByRole('button', { name: 'Edit points' }).click()
  const points = page.locator('.path-point')
  check('a square has four points', (await points.count()) === 4)
  const right = x + width
  const bottom = y + width
  await to(right, y)
  await page.mouse.down()
  await page.mouse.move(slide.x + (right + 80) * px, slide.y + (y - 40) * px, { steps: 4 })
  await page.mouse.up()
  ;[line] = await lines()
  check('dragging one moves it and no other', near(line.points, [[x, y], [right + 80, y - 40], [right, bottom], [x, bottom], [x, y]]), JSON.stringify([x, y, width, line]))
  const from = [(x + right) / 2, bottom]
  await to(...from)
  await page.mouse.down()
  await page.mouse.move(slide.x + from[0] * px, slide.y + (bottom + 60) * px, { steps: 4 })
  await page.mouse.up()
  check('dragging the outline adds one', (await points.count()) === 5)
  if (shots) await shot(page, `${shots}/points.png`, '.view[data-active=true] .sc-viewport')
  await to(from[0], bottom + 60)
  await page.mouse.click(slide.x + from[0] * px, slide.y + (bottom + 60) * px, { button: 'right' })
  if (shots) await shot(page, `${shots}/menu.png`)
  await page.getByRole('menuitem', { name: 'Smooth point' }).click()
  ;[line] = await lines()
  check('it can be made smooth, and editing goes on', line.curves.filter(Boolean).length === 2 && (await points.count()) === 5, JSON.stringify(line))
  // Its handles are opposite each other, and stay so.
  const handle = await page.locator('.path-handle').first().boundingBox()
  await page.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2)
  await page.mouse.down()
  await page.mouse.move(handle.x + 10, handle.y + 40, { steps: 4 })
  await page.mouse.up()
  const middle = (b) => [b.x + b.width / 2, b.y + b.height / 2]
  const [one, other] = [middle(await page.locator('.path-handle').first().boundingBox()), middle(await page.locator('.path-handle').last().boundingBox())]
  const at = middle(await page.locator('.path-point.on').boundingBox())
  check('dragging a smooth point’s handle turns the other one too', near([[one[0] + other[0], one[1] + other[1]]], [[at[0] * 2, at[1] * 2]]), JSON.stringify([one, at, other]))
  if (shots) await shot(page, `${shots}/smooth.png`, '.view[data-active=true] .sc-viewport')
  await page.keyboard.press('Delete')
  check('Delete takes away the point, not the shape', (await points.count()) === 4 && (await last()).id === id)
  await page.keyboard.press('Escape')
  check('Escape ends it, with the shape still selected', !(await points.count()) && (await page.evaluate(() => window.__slides.state.frames[0])) === id)

  // A line, turned into a curve.
  await run({ cmd: 'insertShape', preset: 'line' })
  const straight = await last()
  await page.mouse.click(slide.x + (straight.x + straight.width / 2) * px, slide.y + straight.y * px, { button: 'right' })
  await page.getByRole('menuitem', { name: 'Edit points' }).click()
  await page.mouse.click(slide.x + (straight.x + straight.width / 2) * px, slide.y + straight.y * px, { button: 'right' })
  await page.getByRole('menuitem', { name: 'Curved segment' }).click()
  await to(straight.x + straight.width / 3, straight.y)
  await page.mouse.down()
  await page.mouse.move(slide.x + (straight.x + straight.width / 3) * px, slide.y + (straight.y - 90) * px, { steps: 4 })
  await page.mouse.up()
  const curved = await last()
  check('a line can be bent', curved.type === 'shape' && curved.height > 30, JSON.stringify(curved))

  const saved = await JSZip.loadAsync(await page.evaluate(() => Array.from(window.__slides.save())))
  const xml = (await Promise.all(saved.file(/^ppt\/slides\/slide\d+\.xml$/).map((f) => f.async('string')))).join('')
  check('all five are saved as PowerPoint’s own freeforms', (xml.match(/<a:custGeom[ >]/g) ?? []).length === 5 && !xml.includes('<p:cxnSp>'), JSON.stringify([xml.match(/<a:custGeom[ >]/g)?.length, xml.match(/<a:prstGeom[^>]*>/g), xml.includes('cxnSp')]))
  await run({ cmd: 'undo' })
  check('undo straightens the line again', (await last()).height < 1, JSON.stringify(await last()))
} finally {
  await done(browser, logs)
}
