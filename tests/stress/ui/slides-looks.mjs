// Recolored pictures, cells filled with pictures, and letters filled with a gradient look the same on the slide, in its
// thumbnail, in the picture agents get and in an exported PDF. A shape filled with a picture has it in another deck too, and
// big photos show however they're drawn, on the slide, going away and back, and in the slideshow.
import { ENGINE, check, done, launch, open, settled, start } from './harness.mjs'
import { drawnColors } from '../slides-drawn.mjs'

const { browser, page, logs } = await launch({ scale: 1 })
await start(page)
await open(page, new URL('../samples/looks.pptx', import.meta.url).pathname)
const [red, blue] = [[255, 0, 0], [0, 0, 255]]
const wanted = [
  ['the gray picture', [110, 90], [42, 42, 42]],
  ["a cell's picture", [250, 90], [200, 0, 0]],
  ["a cell's lighter picture", [350, 90], [255, 128, 128]],
  ["a shape's picture", [490, 90], [200, 0, 0]],
  ['the top of the text', [90, 185], red],
  ['the bottom of the text', [90, 230], blue],
  ["the bent letter's left", [490, 210], red],
  ["the bent letter's right", [590, 210], blue],
  ["the bent letter's outline", [442, 210], [0, 255, 0]],
  ['an emoji in the text', [110, 345], 'green'],
  ["the emoji's shadow", [167, 380], red],
]
// A thumbnail's pixels each show several of the slide's. Each font has its own green for the emoji.
const near = (got, want, where) => want === 'green' ? got[1] > 1.3 * Math.max(got[0], got[2]) : got.every((v, i) => Math.abs(v - want[i]) < (where === 'thumbnail' ? 50 : 12))
// Pictures are recolored, and letters bent, a moment after the slide shows.
const drawn = await settled(() => drawnColors(page, wanted.map((w) => w[1])), (d) => Object.entries(d).every(([where, colors]) => colors.every((c, i) => near(c, wanted[i][2], where))))
for (const [where, colors] of Object.entries(drawn)) {
  for (const [i, [what, , want]] of wanted.entries()) check(`${ENGINE}: ${what}, ${where}`, near(colors[i], want, where), JSON.stringify(colors[i]))
}

const run = (command) => page.evaluate((cmd) => window.__slides.run(cmd), command)

// Big photos, which Chromium shows on canvases of the app's (src/engine/slides/photos.ts), by where their middles are.
const photos = [['gray', 110, 90, [42, 42, 42]], ['cropped to a shape', 250, 90, [200, 0, 0]], ['filling a shape', 390, 90, [200, 0, 0]], ['over its reflection', 530, 90, [200, 0, 0]], ['in its reflection', 530, 150, [200, 0, 0]], ['tiled', 670, 90, [200, 0, 0]]]
const shown = async (surface) => {
  const picture = (await page.locator(surface).last().screenshot({ animations: 'disabled' })).toString('base64')
  return page.evaluate(async ([picture, places]) => {
    const image = new Image()
    image.src = `data:image/png;base64,${picture}`
    await image.decode()
    const canvas = document.createElement('canvas')
    canvas.width = window.__slides.width
    canvas.height = window.__slides.height
    const ctx = canvas.getContext('2d', { willReadFrequently: true })
    ctx.drawImage(image, 0, 0, canvas.width, canvas.height)
    return places.map(([, x, y]) => [...ctx.getImageData(x, y, 1, 1).data.slice(0, 3)])
  }, [picture, photos])
}
const checkPhotos = async (where, surface) => {
  const right = (c, i) => near(c, photos[i][3], where)
  const colors = await settled(() => shown(surface), (all) => all.every(right))
  for (const [i, [what]] of photos.entries()) check(`${ENGINE}: a photo ${what}, ${where}`, right(colors[i], i), JSON.stringify(colors[i]))
}
const go = (index) => run({ cmd: 'setActive', index })
await go(1)
await checkPhotos('slide', '.sc-slide .slide-surface')
await checkPhotos('thumbnail', '.slide-item:nth-child(2) .slide-thumb')
if (ENGINE === 'chromium') {
  const held = await page.locator('.sc-slide .slide-surface').evaluate((el) => [el.querySelectorAll('canvas').length, [...el.querySelectorAll('img')].filter((img) => img.naturalWidth > 1000).length])
  check('every photo is on a canvas, its reflection too', held[0] === 5 && held[1] === 0, held.join())
  await page.locator('.sc-slide .slide-surface').evaluate((el) => (window.__shown = [...el.querySelectorAll('canvas')]))
}
await go(0)
if (ENGINE === 'chromium') {
  const kept = await settled(() => page.evaluate(() => window.__shown.filter((c) => c.width).length), (n) => n === 0)
  check('their canvases are let go of once the slide is left', kept === 0, String(kept))
}
await go(1)
await checkPhotos('slide', '.sc-slide .slide-surface')
await page.locator('.view[data-active=true]').getByRole('textbox', { name: 'Slide', exact: true }).focus()
await page.keyboard.press('Shift+F5')
await page.locator('.present').waitFor()
await checkPhotos('slideshow', '.present .slide-surface')
await page.keyboard.press('Escape')
await page.locator('.present').waitFor({ state: 'detached' })
await checkPhotos('slide', '.sc-slide .slide-surface')
await go(0)
const canvas = page.locator('.view[data-active=true]').getByRole('textbox', { name: 'Slide', exact: true })
await canvas.focus()
await run({ cmd: 'selectFrames', ids: [4] })
await page.keyboard.press('ControlOrMeta+c')
await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
await canvas.waitFor()
await canvas.focus()
await page.keyboard.press('ControlOrMeta+v')
const [shape] = await page.evaluate(() => window.__slides.elements.slice(-1))
const middle = [Math.round(shape.x + shape.width / 2), Math.round(shape.y + shape.height / 2)]
const pasted = await settled(
  () => page.evaluate(async ([x, y]) => {
    const e = window.__slides
    const { draw } = await window.__loadAgentScreenTestApi()
    const slide = await draw({ width: e.width, height: e.height, items: e.paintItems(e.state.active), styles: e.styles, media: e.media }, 1)
    return [...slide.getContext('2d').getImageData(x, y, 1, 1).data.slice(0, 3)]
  }, middle),
  (color) => near(color, [200, 0, 0]),
)
check(`${ENGINE}: a shape pasted in another deck keeps its picture`, near(pasted, [200, 0, 0]), JSON.stringify([shape, pasted]))
await done(browser, logs)
