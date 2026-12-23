// Form fields on pages turned a quarter, a half and three quarters, by the file or with Rotate: each
// lies over its place on the page, can be clicked, typed in and tabbed through, and its answer is
// drawn inside it. What's being typed reads the way the page draws it, also in a field the file turns
// back upright (/MK /R). A signature is drawn in its field too, also after it's moved, undone and redone.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { makePdf } from '../gen/comments-pdf.mjs'
import { launch, start, open, done, TMP } from './harness.mjs'

// The page's corner isn't at 0, 0, and it isn't square.
const [LEFT, BOTTOM, WIDTH, HEIGHT] = [20, 30, 500, 360]
/** A box on the page as it's shown, turned a quarter to the right with the page. */
const turned = (b, height) => ({ x: height - b.y - b.h, y: b.x, w: b.h, h: b.w })
/** How `rect` shows (points from the top left) on the page after `turns` quarter turns. */
const shown = ([l, b, r, t], turns) => {
  let box = { x: l - LEFT, y: BOTTOM + HEIGHT - t, w: r - l, h: t - b }
  for (let i = 0; i < turns; i++) box = turned(box, i % 2 ? WIDTH : HEIGHT)
  return box
}
const FIELDS = {
  // Turned back by the file, so its text is upright on the page as the file opens.
  Upright: (turns) => (turns % 2 ? [60, 80, 90, 280] : [60, 200, 260, 230]),
  // Along the page, so its text turns with it.
  Along: () => [140, 80, 340, 110],
  Tick: () => [400, 300, 424, 320],
  Sign: () => [380, 140, 480, 240],
}
const objects = ['', '', '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>']
const add = (body) => objects.push(body)
const stream = (s, dict = '') => `<< ${dict} /Length ${s.length} >>\nstream\n${s}\nendstream`
const on = add(stream('4 4 16 12 re f', '/Type /XObject /Subtype /Form /BBox [0 0 24 20]'))
const off = add(stream('', '/Type /XObject /Subtype /Form /BBox [0 0 24 20]'))
const fields = []
const pages = [0, 1, 2, 3].map((turns) => {
  const annots = Object.entries(FIELDS).map(([name, rect]) => {
    const kind = name === 'Sign' ? '/FT /Sig' : name === 'Tick' ? `/FT /Btn /V /Off /AS /Off /AP << /N << /Yes ${on} 0 R /Off ${off} 0 R >> >>` : '/FT /Tx /DA (/Helv 16 Tf 0 g)'
    const upright = name === 'Upright' && turns ? `/MK << /R ${turns * 90} >>` : ''
    return add(`<< /Type /Annot /Subtype /Widget /T (${name}${turns}) /F 4 ${kind} ${upright} /Rect [${rect(turns).join(' ')}] >>`)
  })
  fields.push(...annots)
  const frames = Object.values(FIELDS).map((rect) => {
    const [l, b, r, t] = rect(turns)
    return `${l} ${b} ${r - l} ${t - b} re S`
  })
  const contents = add(stream(`0.7 G ${frames.join(' ')}`))
  return add(`<< /Type /Page /Parent 2 0 R /MediaBox [${LEFT} ${BOTTOM} ${LEFT + WIDTH} ${BOTTOM + HEIGHT}] /Rotate ${turns * 90} /Contents ${contents} 0 R /Annots [${annots.map((n) => `${n} 0 R`).join(' ')}] >>`)
})
const list = (nums) => nums.map((n) => `${n} 0 R`).join(' ')
objects[0] = `<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [${list(fields)}] /DA (/Helv 16 Tf 0 g) /DR << /Font << /Helv 3 0 R >> >> >> >>`
objects[1] = `<< /Type /Pages /Kids [${list(pages)}] /Count ${pages.length} >>`
mkdirSync(TMP, { recursive: true })
const file = join(TMP, 'turned-fields.pdf')
writeFileSync(file, makePdf(objects), 'latin1')

const { browser, page, logs } = await launch({
  scale: 1,
  init: () => {
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } }))
    const c = Object.assign(document.createElement('canvas'), { width: 200, height: 100 })
    c.getContext('2d').fillRect(20, 20, 160, 60)
    localStorage.setItem('workspace.signatures', JSON.stringify([{ id: 's', kind: 'signature', png: c.toDataURL(), width: 200, height: 100 }]))
  },
})
const pageEl = (number) => page.locator(`.view[data-active="true"] .page[data-page-number="${number}"]`)
const field = (number, name) => pageEl(number).locator(`.form-field[aria-label="${name === 'Sign' ? 'Sign ' : ''}${name}${number - 1}"]`)
const press = (name) => page.getByRole('button', { name }).first().click()
const ANSWERS = ['Upright', 'Along', 'Tick']

/** Where a field shows on its page, in points. */
const placeOf = (number, name, turns) =>
  field(number, name).evaluate((el, width) => {
    const [p, f] = [el.closest('.page').getBoundingClientRect(), el.getBoundingClientRect()]
    const k = width / p.width
    return { x: (f.x - p.x) * k, y: (f.y - p.y) * k, w: f.width * k, h: f.height * k }
  }, turns % 2 ? HEIGHT : WIDTH)
const lies = async (number, name, box, turns, why) => {
  const at = await placeOf(number, name, turns)
  for (const side of 'xywh') assert.ok(Math.abs(at[side] - box[side]) < 1, `${name} on page ${number} ${why}: ${JSON.stringify(at)}, not ${JSON.stringify(box)}`)
}
/** Dark pixels on the page's drawing: in each of `boxes`, and anywhere. */
const ink = (number, boxes, turns) =>
  pageEl(number).evaluate((el, [boxes, width]) => {
    const c = el.querySelector('canvas.page-base')
    const k = c.width / width
    const d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data
    const inside = boxes.map(() => 0)
    let all = 0
    for (let i = 0; i < d.length; i += 4) {
      if (d[i] > 110 || d[i + 1] > 110 || d[i + 2] > 110) continue
      all++
      const [x, y] = [((i / 4) % c.width) / k, Math.floor(i / 4 / c.width) / k]
      boxes.forEach((b, n) => x >= b.x - 1 && x <= b.x + b.w + 1 && y >= b.y - 1 && y <= b.y + b.h + 1 && inside[n]++)
    }
    return { inside, all }
  }, [boxes, turns % 2 ? HEIGHT : WIDTH])
/** What these fields hold is drawn, and only inside them. */
const drawn = async (number, names, turns, fileTurns, why) => {
  let seen
  for (let tries = 0; tries < 60; tries++) {
    seen = await ink(number, names.map((name) => shown(FIELDS[name](fileTurns), turns)), turns)
    if (seen.inside.every((n) => n > 20) && seen.inside.reduce((n, s) => n + s, 0) === seen.all) return
    await page.waitForTimeout(100)
  }
  assert.fail(`${names} on page ${number} ${why}: ${JSON.stringify(seen)}`)
}
/** The way a field's typed text runs: quarter turns to the right from upright. */
const runs = (number, name) =>
  field(number, name).evaluate((el) => (Number.parseInt(getComputedStyle(el).rotate) || 0) / 90)

try {
  await start(page)
  await open(page, file)
  for (const fileTurns of [0, 1, 2, 3]) {
    const number = fileTurns + 1
    await pageEl(number).scrollIntoViewIfNeeded()
    await field(number, 'Tick').waitFor()
    for (const name of Object.keys(FIELDS)) await lies(number, name, shown(FIELDS[name](fileTurns), fileTurns), fileTurns, 'as the file opens')
    assert.deepEqual([await runs(number, 'Upright'), await runs(number, 'Along')], [0, fileTurns], `the way text runs on page ${number}`)

    // Click where the page shows the field, type, and tab to the next one.
    const box = shown(FIELDS.Upright(fileTurns), fileTurns)
    const on = await pageEl(number).boundingBox()
    const k = on.width / (fileTurns % 2 ? HEIGHT : WIDTH)
    await page.mouse.click(on.x + (box.x + box.w / 2) * k, on.y + (box.y + box.h / 2) * k)
    await page.keyboard.type('Hello there')
    await page.keyboard.press('Tab')
    await page.keyboard.type('Sideways')
    await page.keyboard.press('Tab')
    await page.keyboard.press('Space')
    await drawn(number, ANSWERS, fileTurns, fileTurns, 'once answered')
    await field(number, 'Sign').click()
    await drawn(number, [...ANSWERS, 'Sign'], fileTurns, fileTurns, 'once signed')
    await field(number, 'Sign').waitFor({ state: 'detached' })
    // Moved a little, inside its field.
    const mark = await pageEl(number).locator('.annot-selection').boundingBox()
    await page.mouse.move(mark.x + mark.width / 2, mark.y + mark.height / 2)
    await page.mouse.down()
    await page.mouse.move(mark.x + mark.width / 2, mark.y + mark.height / 2 + 8, { steps: 3 })
    await page.mouse.up()
    await page.waitForFunction(([n, y]) => Math.abs(document.querySelector(`.view[data-active="true"] .page[data-page-number="${n}"] .annot-selection`)?.getBoundingClientRect().y - y) < 2, [number, mark.y + 8])
    await drawn(number, [...ANSWERS, 'Sign'], fileTurns, fileTurns, 'with its signature moved')
    await press(/^Undo/)
    await press(/^Undo/)
    await field(number, 'Sign').waitFor()
    await drawn(number, ANSWERS, fileTurns, fileTurns, 'with its signature undone')
    await press(/^Redo/)
    await drawn(number, [...ANSWERS, 'Sign'], fileTurns, fileTurns, 'with its signature redone')
    assert.deepEqual([await field(number, 'Upright').inputValue(), await field(number, 'Along').inputValue()], ['Hello there', 'Sideways'])

    // Turned in Writan, all of it turns along.
    const turns = (fileTurns + 1) % 4
    await page.getByRole('button', { name: 'Rotate right', exact: true }).click()
    await page.waitForFunction(([n, tall]) => {
      const r = document.querySelector(`.view[data-active="true"] .page[data-page-number="${n}"]`)?.getBoundingClientRect()
      return r && r.height > r.width === tall
    }, [number, turns % 2 === 1])
    await drawn(number, [...ANSWERS, 'Sign'], turns, fileTurns, 'once turned')
    for (const name of ANSWERS) await lies(number, name, shown(FIELDS[name](fileTurns), turns), turns, 'once turned')
    assert.deepEqual([await runs(number, 'Upright'), await runs(number, 'Along')], [1, turns], `the way text runs on page ${number} once turned`)
    await field(number, 'Along').fill('Turned')
    await field(number, 'Tick').click()
    await drawn(number, ['Upright', 'Along', 'Sign'], turns, fileTurns, 'answered once turned')
  }
  console.log('Fields on turned pages lie, take answers and show them where the page has them.')
} finally {
  await done(browser, logs)
}
