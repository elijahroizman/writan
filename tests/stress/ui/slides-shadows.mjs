// Shadows fall where the file says: on the slide, in its thumbnail, in the picture agents get and in an exported PDF. A
// box's is drawn another way than a star's (`cast` in crates/office-engine/src/html.rs), and needs the page's styles to land.
import { ENGINE, check, done, launch, open, start } from './harness.mjs'
import { drawnColors } from '../slides-drawn.mjs'

const { browser, page, logs } = await launch({ scale: 1 })
await start(page)
await open(page, new URL('../samples/shadows.pptx', import.meta.url).pathname)
// Each shape is 200 by 100, and its shadow 20 right and down of it: a place in the shadow alone, and one across from it.
const places = [[60, 60], [360, 60], [60, 260], [360, 260]].flatMap(([x, y], i) => [i === 3 ? [x + 195, y + 61] : [x + 210, y + 70], [x - 10, y + 30]])
for (const [where, colors] of Object.entries(await drawnColors(page, places))) {
  // A thumbnail's pixels are too big to look between the points of a star.
  for (const [i, shape] of ['rectangle', 'rounded rectangle', 'ellipse', 'star'].slice(0, where === 'thumbnail' ? 3 : 4).entries()) {
    const [inside, across] = colors.slice(i * 2, i * 2 + 2)
    const blurred = where === 'thumbnail' ? 40 : 0
    const red = inside[0] > 240 - blurred && inside[1] < 60 + blurred && inside[2] < 60 + blurred
    check(`${ENGINE}: the ${shape}'s shadow, ${where}`, red && across.every((v) => v > 250), JSON.stringify([inside, across]))
  }
}
await done(browser, logs)
