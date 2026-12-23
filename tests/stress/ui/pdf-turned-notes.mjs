// Text boxes and sticky notes on pages turned a quarter, a half and three quarters: the box that
// selects one lies over its drawing, and it stays that way when it's moved, resized, undone and
// redone. A text box added on a turned page keeps reading upright, one the file has along the page
// keeps running along it, and a note that stays upright (NoRotate) moves only as far as it's dragged.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { makePdf, mark } from '../gen/comments-pdf.mjs'
import { launch, start, open, done, settled, TMP } from './harness.mjs'

// The page's corner isn't at 0, 0, and it isn't square.
const [LEFT, BOTTOM, WIDTH, HEIGHT] = [20, 30, 500, 360]
const NOTE = [120, 300, 140, 320]
const ALONG = [240, 100, 400, 124]
/** Where a point of the page shows (from the top left) after `turns` quarter turns. */
const shownPoint = (x, y, turns) => {
  const [l, b] = [x - LEFT, y - BOTTOM]
  return [[l, HEIGHT - b], [b, l], [WIDTH - l, b], [HEIGHT - b, WIDTH - l]][turns]
}
const stream = (s, dict) => `<< ${dict} /Length ${s.length} >>\nstream\n${s}\nendstream`
const objects = ['<< /Type /Catalog /Pages 2 0 R >>', '', '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>']
const add = (body) => objects.push(body)
const icon = add(stream('0 0 20 20 re f', '/Type /XObject /Subtype /Form /BBox [0 0 20 20]'))
const words = add(stream('BT /F1 14 Tf 2 7 Td (Along the page) Tj ET', '/Type /XObject /Subtype /Form /BBox [0 0 160 24] /Resources << /Font << /F1 3 0 R >> >>'))
const pages = [0, 1, 2, 3].map((turns) => {
  const annots = [
    add(mark('Text', NOTE, `/F 28 /C [0 0 0] /Contents (A note) /AP << /N ${icon} 0 R >>`)),
    add(mark('FreeText', ALONG, `/F 4 /Contents (Along the page) /DA (/Helv 14 Tf 0 g) /AP << /N ${words} 0 R >>`)),
  ]
  return add(`<< /Type /Page /Parent 2 0 R /MediaBox [${LEFT} ${BOTTOM} ${LEFT + WIDTH} ${BOTTOM + HEIGHT}] /Rotate ${turns * 90} /Annots [${annots.map((n) => `${n} 0 R`).join(' ')}] >>`)
})
objects[1] = `<< /Type /Pages /Kids [${pages.map((n) => `${n} 0 R`).join(' ')}] /Count ${pages.length} >>`
mkdirSync(TMP, { recursive: true })
const file = join(TMP, 'turned-notes.pdf')
writeFileSync(file, makePdf(objects), 'latin1')

const { browser, page, logs } = await launch({
  scale: 1,
  init: () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } })),
})
const pageEl = (number) => page.locator(`.view[data-active="true"] .page[data-page-number="${number}"]`)
const press = (name) => page.getByRole('button', { name }).first().click()
const close = (a, b, by) => 'xywh'.split('').every((k) => Math.abs(a[k] - b[k]) <= by)

/** Every mark's box on a page, and what's drawn in and near each, in points. */
const look = (number, turns) =>
  pageEl(number).evaluate((el, width) => {
    const on = el.getBoundingClientRect()
    const k = width / on.width
    const c = el.querySelector('canvas.page-base')
    const px = c.width / width
    const data = c.getContext('2d', { willReadFrequently: true }).getImageData(0, 0, c.width, c.height).data
    return [...el.querySelectorAll('.annot-hit, .annot-selection')].map((m) => {
      const r = m.getBoundingClientRect()
      const box = { x: (r.x - on.x) * k, y: (r.y - on.y) * k, w: r.width * k, h: r.height * k }
      let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity]
      for (let y = Math.max(0, Math.floor((box.y - 15) * px)); y < Math.min(c.height, (box.y + box.h + 15) * px); y++) {
        for (let x = Math.max(0, Math.floor((box.x - 15) * px)); x < Math.min(c.width, (box.x + box.w + 15) * px); x++) {
          if (data[(y * c.width + x) * 4] > 128) continue
          ;[x0, y0, x1, y1] = [Math.min(x0, x), Math.min(y0, y), Math.max(x1, x + 1), Math.max(y1, y + 1)]
        }
      }
      return { name: m.getAttribute('aria-label') ?? '', selected: m.matches('.annot-selection'), box, ink: { x: x0 / px, y: y0 / px, w: (x1 - x0) / px, h: (y1 - y0) / px } }
    })
  }, turns % 2 ? HEIGHT : WIDTH)
/** Waits for one mark to lie at `box`, drawn inside it, its text `runs` across or down. PDFium draws a moved note its own way, a little smaller. */
const lies = async (number, turns, box, runs, why) => {
  const good = ({ box: at, ink }) =>
    close(at, box, 1) && ink.x > at.x - 1.5 && ink.y > at.y - 1.5 && ink.x + ink.w < at.x + at.w + 1.5 && ink.y + ink.h < at.y + at.h + 1.5 &&
    (runs === 'across' ? ink.w > 4 * ink.h : runs === 'down' ? ink.h > 4 * ink.w : close(ink, at, 4))
  const seen = await settled(() => look(number, turns), (marks) => marks.filter(good).length === 1)
  assert.equal(seen.filter(good).length, 1, `page ${number}, ${why}: nothing drawn right at ${JSON.stringify(box)}, but ${JSON.stringify(seen)}`)
}
/** Drags from a point of the page to another, in points. */
const drag = async (number, turns, [x, y], [dx, dy]) => {
  const on = await pageEl(number).boundingBox()
  const k = on.width / (turns % 2 ? HEIGHT : WIDTH)
  await page.mouse.move(on.x + x * k, on.y + y * k)
  await page.mouse.down()
  await page.mouse.move(on.x + (x + dx) * k, on.y + (y + dy) * k, { steps: 4 })
  await page.mouse.up()
}
const middle = (b) => [b.x + b.w / 2, b.y + b.h / 2]
const moved = (b, [dx, dy]) => ({ ...b, x: b.x + dx, y: b.y + dy })
/** Selects the mark at `box`, moves it, and undoes and redoes that. */
const move = async (number, turns, box, by, runs, what) => {
  await lies(number, turns, box, runs, `${what} at first`)
  await drag(number, turns, middle(box), [0, 0])
  await pageEl(number).locator('.annot-selection').waitFor()
  await drag(number, turns, middle(box), by)
  await lies(number, turns, moved(box, by), runs, `${what} moved`)
  await press(/^Undo/)
  await lies(number, turns, box, runs, `${what} with its move undone`)
  await press(/^Redo/)
  await lies(number, turns, moved(box, by), runs, `${what} with its move redone`)
}

try {
  await start(page)
  await open(page, file)
  for (const turns of [0, 1, 2, 3]) {
    const number = turns + 1
    await pageEl(number).scrollIntoViewIfNeeded()
    await pageEl(number).locator('.annot-hit').first().waitFor()

    // The note hangs from where its top left corner shows.
    const [nx, ny] = shownPoint(NOTE[0], NOTE[3], turns)
    await move(number, turns, { x: nx, y: ny, w: 20, h: 20 }, [30, 25], null, 'the note')

    const corners = [shownPoint(ALONG[0], ALONG[1], turns), shownPoint(ALONG[2], ALONG[3], turns)]
    const [xs, ys] = [0, 1].map((i) => corners.map((c) => c[i]).sort((a, b) => a - b))
    await move(number, turns, { x: xs[0], y: ys[0], w: xs[1] - xs[0], h: ys[1] - ys[0] }, [-12, 18], turns % 2 ? 'down' : 'across', 'the text along the page')

    // A new one, away from both.
    await page.getByRole('button', { name: 'Text', exact: true }).click()
    const layer = await pageEl(number).locator('.tool-layer.text').boundingBox()
    const k = layer.width / (turns % 2 ? HEIGHT : WIDTH)
    await page.mouse.click(layer.x + 95 * k, layer.y + 160 * k)
    await page.locator('.text-draft').click()
    await page.keyboard.insertText('Reads upright')
    const before = await look(number, turns)
    await page.getByRole('button', { name: 'Select', exact: true }).click()
    await page.locator('.text-draft').waitFor({ state: 'detached' })
    const marks = await settled(() => look(number, turns), (m) => m.length > before.length)
    const { box } = marks.at(-1)
    await move(number, turns, box, [24, 16], 'across', 'the new text')
    const now = moved(box, [24, 16])
    await drag(number, turns, [now.x + now.w, now.y + now.h], [40, 10])
    await lies(number, turns, { ...now, w: now.w + 40, h: now.h + 10 }, 'across', 'the new text resized')
    for (let i = 0; i < 3; i++) await press(/^Undo/)
    await settled(() => look(number, turns), (m) => m.length === before.length)
    await press(/^Redo/)
    await lies(number, turns, box, 'across', 'the new text undone and redone')
  }
  console.log('Text boxes and notes on turned pages lie where they’re drawn, and stay so when moved.')
} finally {
  await done(browser, logs)
}
