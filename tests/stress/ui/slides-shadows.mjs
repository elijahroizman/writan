// Shadows fall where the file says: on the slide, in the picture agents get and in an exported PDF. A box's is drawn
// another way than a star's (`cast` in crates/office-engine/src/html.rs), and needs the page's styles to land.
import { ENGINE, check, done, launch, open, start } from './harness.mjs'

const { browser, page, logs } = await launch({ scale: 1 })
await start(page)
await open(page, new URL('../samples/shadows.pptx', import.meta.url).pathname)
const surface = page.locator('.sc-slide .slide-surface')
await surface.locator('> *').first().waitFor()

const picture = (await surface.screenshot({ animations: 'disabled' })).toString('base64')
// Each shape is 200 by 100, and its shadow 20 right and down of it: a place in the shadow alone, and one across from it.
const places = [[60, 60], [360, 60], [60, 260], [360, 260]].map(([x, y], i) => [i === 3 ? [x + 195, y + 61] : [x + 210, y + 70], [x - 10, y + 30]])
const colors = await page.evaluate(async ([picture, places]) => {
  const e = window.__slides
  const image = new Image()
  image.src = `data:image/png;base64,${picture}`
  await image.decode()
  const screen = document.createElement('canvas')
  screen.width = e.width
  screen.height = e.height
  screen.getContext('2d').drawImage(image, 0, 0, e.width, e.height)
  const { draw } = await window.__loadAgentScreenTestApi()
  const agents = await draw({ width: e.width, height: e.height, items: e.paintItems(0), styles: e.styles, media: e.media }, 1)
  const { convert, PdfEngine } = await window.__loadPdfOcrTestApi()
  const { tabs, activeId } = window.__workspace.useWorkspace.getState()
  const bytes = await convert.tabToPdf(tabs.find((t) => t.id === activeId))
  const reader = await PdfEngine.create()
  const pdf = document.createElement('canvas')
  try {
    const { pages: [first] } = await reader.call('open', [bytes.buffer, ''])
    // A PDF's points are bigger than the slide's pixels.
    const { width, height, bands } = await reader.call('render', [first.key, 96 / 72, null])
    pdf.width = width
    pdf.height = height
    const ctx = pdf.getContext('2d')
    for (const { y, height: rows, image, data } of bands) {
      if (image) ctx.drawImage(image, 0, y)
      else ctx.putImageData(new ImageData(new Uint8ClampedArray(data), width, rows), 0, y)
    }
  } finally {
    reader.destroy()
  }
  return [screen, agents, pdf].map((c) => places.map((pair) => pair.map(([x, y]) => [...c.getContext('2d').getImageData(x, y, 1, 1).data.slice(0, 3)])))
}, [picture, places])
for (const [where, shapes] of [['slide', colors[0]], ["agents' picture", colors[1]], ['PDF', colors[2]]]) {
  for (const [i, [inside, across]] of shapes.entries()) {
    const red = inside[0] > 240 && inside[1] < 60 && inside[2] < 60
    check(`${ENGINE}: the ${['rectangle', 'rounded rectangle', 'ellipse', 'star'][i]}'s shadow on the ${where}`, red && across.every((v) => v > 250), JSON.stringify([inside, across]))
  }
}
await done(browser, logs)
