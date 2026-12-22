// A double-click selects the whole word under it, wherever in the word it lands and however little
// the hand moves before the button comes up; dragging on from it adds whole words.
// node tests/stress/ui/word-double-click.mjs
import { resolve } from 'node:path'
import { launch, start, open, check, done } from './harness.mjs'

const { browser, page, logs } = await launch()
await start(page)
await open(page, resolve(import.meta.dirname, '../samples/tracked-contract.docx'))
await page.locator('.docx-page').first().waitFor()

/** The first paragraph's plain words of five letters or more that share a line, as character ranges. */
const words = await page.evaluate(() => {
  const doc = window.__docxEditor
  doc.run({ cmd: 'select', anchor: [[1], 0], focus: [[1], 60] })
  const { text } = doc.run({ cmd: 'copy' })
  return [...text.matchAll(/[A-Za-z]{5,}/g)].map((m) => ({ word: m[0], start: m.index, end: m.index + m[0].length }))
})
const selected = () => page.evaluate(() => window.__docxEditor.run({ cmd: 'copy' }).text)
/** The middle of the characters `from` to `to`, on screen. */
const middle = async (from, to) => {
  const [n, x, y, w, h] = await page.evaluate(([from, to]) => {
    window.__docxEditor.run({ cmd: 'select', anchor: [[1], from], focus: [[1], to] })
    return window.__docxEditor.overlay.rects[0]
  }, [from, to])
  const box = await page.locator('.docx-page').nth(n).boundingBox()
  const zoom = box.width / (await page.evaluate((n) => window.__docxEditor.sizes[n][0], n))
  return { left: box.x + x * zoom, x: box.x + (x + w / 2) * zoom, y: box.y + (y + h / 2) * zoom, w: w * zoom }
}
/** Double-clicks at a point, moving `by` pixels before letting go the second time. */
async function doubleClick({ x, y }, by = 0) {
  await page.waitForTimeout(600)
  await page.mouse.move(x, y)
  await page.mouse.down()
  await page.mouse.up()
  await page.mouse.down({ clickCount: 2 })
  if (by) await page.mouse.move(x + by, y)
  await page.mouse.up({ clickCount: 2 })
}

check('found words to click', words.length >= 2, JSON.stringify(words))
for (const { word, start: from, end } of words.slice(0, 2)) {
  for (const [where, a, b] of [['first', from, from + 1], ['last', end - 1, end]]) {
    const letter = await middle(a, b)
    for (const [side, share] of [['left', 0.25], ['right', 0.75]]) {
      for (const by of [0, 1, -1]) {
        await doubleClick({ x: letter.left + letter.w * share, y: letter.y }, by)
        const got = await selected()
        check(`double-clicking the ${side} of “${word}”’s ${where} letter, moving ${by} px`, got === word, JSON.stringify(got))
      }
    }
  }
}
await done(browser, logs)
