// Frozen rows and columns stay in view, and clicking, dragging, typing and the keyboard work in
// them and across their edges.
import { join } from 'node:path'
import { launch, start, check, done, TMP } from './harness.mjs'

const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.getByRole('textbox', { name: 'Cells', exact: true }).waitFor()
  await page.evaluate(() => {
    const e = window.__sheets
    const rows = Array.from({ length: 120 }, (_, r) => Array.from({ length: 30 }, (_, c) => (r === 0 ? `Head ${c}` : `r${r}c${c}`)).join('\t'))
    e.run({ cmd: 'paste', sheet: 0, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: rows.join('\n') })
  })
  const view = page.locator('.view[data-active="true"]')
  const scroller = view.locator('.sg-scroller')
  const frames = () => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
  const scrollTo = async (left, top) => {
    await scroller.evaluate((el, [l, t]) => { el.scrollLeft = l; el.scrollTop = t }, [left, top])
    await frames()
  }
  const scrolled = () => scroller.evaluate((el) => [el.scrollLeft, el.scrollTop])
  const range = () => page.evaluate(() => { const r = window.__sheets.range; return [r.r0, r.c0, r.r1, r.c1].join() })
  const frozen = () => page.evaluate(() => window.__sheets.geometryOf(0).info.frozen.join())
  const select = (r, c) => page.evaluate(([r, c]) => window.__sheets.run({ cmd: 'select', sheet: 0, anchor: [r, c], focus: [r, c] }), [r, c])
  /** The middle of a cell in the window: `dx`, `dy` from the headings' corner. */
  const box = await scroller.boundingBox()
  const at = (dx, dy) => [box.x + 46 + dx, box.y + 22 + dy]
  /** What the topmost painted cell under a point says. */
  const textAt = async (dx, dy) => page.evaluate(([x, y]) => {
    const pane = document.elementFromPoint(x, y)?.closest('.sg-pane, .sg-body')
    const spans = [...(pane?.querySelectorAll('.sg-cells .gr.clip') ?? [])]
    return spans.find((s) => { const b = s.getBoundingClientRect(); return x >= b.left && x < b.right && y >= b.top && y < b.bottom })?.textContent ?? null
  }, at(dx, dy))

  // From the inspector: rows above and columns left of the selected cell.
  await select(1, 1)
  await view.getByRole('button', { name: 'Freeze panes', exact: true }).click()
  await page.getByRole('menuitem', { name: 'Freeze panes at B2' }).click()
  check('freezes above and left of the selected cell', (await frozen()) === '1,1')
  await scrollTo(640, 1000)
  check('the header row stays in view', (await textAt(200, 10))?.startsWith('Head'), await textAt(200, 10))
  check('the first column stays in view', /^r5\dc0$/.test(await textAt(20, 60)), await textAt(20, 60))
  check('the corner cell stays in view', (await textAt(20, 10)) === 'Head 0')
  const heads = await view.locator('.sg-colhead').evaluateAll((els) => els.filter((e) => document.elementFromPoint(e.getBoundingClientRect().x + 5, e.getBoundingClientRect().y + 5) === e).map((e) => e.textContent))
  check('the column letters keep A and scroll the rest', heads.includes('A') && !heads.includes('B'), heads.join())
  await page.screenshot({ path: join(TMP, 'sheets-freeze.png') })

  // The pointer.
  await page.mouse.click(...at(200, 10))
  let got = (await range()).split(',')
  check('a click on the frozen row picks its cell', got[0] === '0' && Number(got[1]) > 5, got.join())
  check('and does not scroll the rest', (await scrolled()).join() === '640,1000')
  await page.keyboard.type('Total')
  check('typing in a frozen cell keeps the view', (await scrolled()).join() === '640,1000', (await scrolled()).join())
  await page.keyboard.press('Enter')
  check('typing in a frozen cell lands in it', await page.evaluate(([, c]) => window.__sheets.doc.cell(0, 0, Number(c)).includes('"Total"'), got))
  await scrollTo(640, 1000)
  await page.mouse.click(...at(200, 30))
  const first = await page.evaluate(() => window.__sheets.state.focus)
  check('the row under the frozen one is a scrolled row', first[0] >= 50, first.join())
  // Dragging up from the rest scrolls it before it gets to the frozen row.
  await page.mouse.move(...at(200, 70))
  await page.mouse.down()
  for (let i = 0; i < 6; i++) {
    await page.mouse.move(...at(200 + (i % 2), 10))
    await frames()
  }
  await page.mouse.up()
  got = (await range()).split(',').map(Number)
  check('dragging up onto the frozen row scrolls the rows under it', got[0] > 40 && got[0] < 50, got.join())

  // The keyboard: a cell scrolled to stops clear of the frozen part.
  await scrollTo(640, 1000)
  await select(60, 12)
  await view.locator('.sg-input').focus()
  for (let i = 0; i < 25; i++) await page.keyboard.press('ArrowUp')
  await frames()
  const cur = await view.locator('.sg-body > .sg-cur').boundingBox()
  check('the cell moved to is not hidden by the frozen row', cur.y >= box.y + 22 + 20 - 2, `${cur.y - box.y}`)

  // Enter in the frozen row goes on to a cell in view.
  await scrollTo(0, 1000)
  await page.mouse.click(...at(200, 10))
  await page.keyboard.type('Head')
  await page.keyboard.press('Enter')
  await frames()
  const next = await view.locator('.sg-body > .sg-cur').boundingBox()
  check('Enter from a frozen cell shows the next one', next.y >= box.y + 22 + 18 && (await scrolled())[1] === 0, `${next.y - box.y} ${await scrolled()}`)

  // A chart dragged onto the frozen row lands there, not on the rows hidden behind it.
  await page.evaluate(() => {
    const e = window.__sheets
    e.run({ cmd: 'input', sheet: 0, row: 60, col: 3, text: '5' })
    const index = e.run({ cmd: 'addChart', sheet: 0, range: { r0: 60, c0: 3, r1: 61, c1: 3 }, kind: 'column' })
    e.run({ cmd: 'moveChart', sheet: 0, index, x: 300, y: 1100, w: 200, h: 120 })
  })
  await scrollTo(0, 1000)
  await page.mouse.move(...at(320, 120))
  await page.mouse.down()
  await page.mouse.move(...at(320, 60))
  await page.mouse.move(...at(320, 10))
  await frames()
  await page.mouse.up()
  const chart = await page.evaluate(() => window.__sheets.chartsOf(0)[0].y)
  check('a chart dropped on the frozen row lands there', chart < 20, String(chart))
  await page.evaluate(() => window.__sheets.run({ cmd: 'deleteChart', sheet: 0, index: 0 }))

  // Undo, the file, and what doesn't fit.
  const back = await page.evaluate(async () => {
    const bytes = await window.__sheets.save()
    const e = await window.__sheets.constructor.open(bytes, 'b.xlsx')
    const f = e.geometryOf(0).info.frozen.join()
    e.dispose()
    return f
  })
  check('the saved file is frozen the same way', back === '1,1', back)
  await scrollTo(0, 0)
  await view.locator('.sg-pane.topleft').click({ button: 'right', position: { x: 10, y: 10 } })
  await page.getByRole('menuitem', { name: 'Unfreeze panes' }).click()
  check('unfreezes from the cell menu', (await frozen()) === '0,0' && (await view.locator('.sg-pins').count()) === 0)
  await page.evaluate(() => window.__sheets.run({ cmd: 'undo' }))
  check('undo freezes again', (await frozen()) === '1,1')
  await select(110, 0)
  await view.getByRole('button', { name: 'Freeze panes', exact: true }).click()
  await page.getByRole('menuitem', { name: 'Freeze panes at A111' }).click()
  await page.getByRole('dialog', { name: 'Too much to freeze' }).waitFor()
  check('says when the frozen part would not fit', (await page.getByRole('dialog', { name: 'Too much to freeze' }).textContent()).includes('Rows 1 to 110'))
  await page.getByRole('dialog', { name: 'Too much to freeze' }).getByRole('button', { name: 'OK' }).click()
  await page.evaluate(() => window.__sheets.run({ cmd: 'freeze', sheet: 0, rows: 110, cols: 0 }))
  await scrollTo(0, 400)
  check('a file that freezes too much still scrolls', (await scrolled())[1] === 400 && (await view.locator('.sg-pins').count()) === 0)
} finally { await done(browser, logs) }
