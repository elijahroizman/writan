// A table's total row stays at the bottom while its rows scroll, and clicking, typing and the keyboard
// work in it and above it. SHOTS=dir saves screenshots.
import { mkdirSync } from 'node:fs'
import { launch, start, check, done, settled } from './harness.mjs'

const shots = process.env.SHOTS
if (shots) mkdirSync(shots, { recursive: true })
const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  await page.evaluate(() => window.__sheets.loadCommands())
  const run = (cmd) => page.evaluate((c) => window.__sheets.run(c), cmd)
  const view = page.locator('.view[data-active="true"]')
  const scroller = view.locator('.sg-scroller')
  const strip = view.locator('.sg-pane.total')
  const frames = () => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
  const scrollTo = async (top, left = 0) => {
    await scroller.evaluate((el, [t, l]) => { el.scrollTop = t; el.scrollLeft = l }, [top, left])
    await frames()
  }
  const scrolled = () => scroller.evaluate((el) => el.scrollTop)
  const focus = () => page.evaluate(() => window.__sheets.state.focus.join())
  const input = (r, c) => page.evaluate(([r, c]) => JSON.parse(window.__sheets.doc.cell(0, r, c)).input, [r, c])
  const shows = (r, c) => page.evaluate(([r, c]) => JSON.parse(window.__sheets.doc.cell(0, r, c)).display, [r, c])
  const select = async (r, c) => { await run({ cmd: 'select', sheet: 0, anchor: [r, c], focus: [r, c] }); await view.locator('.sg-input').focus(); await frames() }
  /** Where a cell of the total row shows, or one in the cells that scroll. */
  const cellAt = (r, c, total) => page.evaluate(([r, c, total, z]) => {
    const g = window.__sheets.geometryOf(0)
    const root = document.querySelector('.view[data-active="true"]')
    const b = total ? [...root.querySelectorAll('.sg-pane.total .sg-cells')].at(-1).getBoundingClientRect() : root.querySelector('.sg-body').getBoundingClientRect()
    const k = b.width / g.width
    return { x: b.left + ((g.x(c) + g.x(c + 1)) / 2) * k, y: b.top + ((g.y(r) + g.y(r + 1)) / 2) * k, top: b.top + g.y(r) * k, bottom: b.top + g.y(r + 1) * k }
  }, [r, c, total])
  const click = async (r, c, total, options) => { const p = await cellAt(r, c, total); await page.mouse.click(p.x, p.y, options) }
  const bottom = () => scroller.evaluate((el) => el.getBoundingClientRect().top + el.clientHeight)
  const stripTop = async () => (await strip.first().boundingBox()).y
  const near = (a, b) => Math.abs(a - b) < 1.5

  // A table in B3:E203 with its total in row 204, and a shorter one beside it without one.
  const rows = ['Item\tRegion\tCount\tAmount', ...Array.from({ length: 200 }, (_, r) => `Item ${r + 1}\t${['North', 'South'][r % 2]}\t${r % 9}\t${r + 1}`)]
  await run({ cmd: 'paste', sheet: 0, range: { r0: 2, c0: 1, r1: 2, c1: 1 }, text: rows.join('\n') })
  await run({ cmd: 'createTable', sheet: 0, range: { r0: 2, c0: 1, r1: 202, c1: 4 } })
  await run({ cmd: 'paste', sheet: 0, range: { r0: 2, c0: 6, r1: 2, c1: 6 }, text: Array.from({ length: 300 }, (_, r) => (r ? `Side ${r}` : 'Side')).join('\n') })
  await select(5, 2)
  await scrollTo(1000)
  check('a table without a total row holds nothing', (await strip.count()) === 0 && (await view.locator('.sg-over').count()) === 0)
  await view.getByText('Total row').click()
  await page.waitForFunction(() => window.__sheets.geometryOf(0).info.totals?.length)
  await frames()
  const TOTAL = 203

  // Where it shows.
  await scrollTo(1000)
  check('the total row stays at the bottom', (await strip.count()) === 1 && near((await cellAt(TOTAL, 4, true)).bottom, await bottom()), `${(await cellAt(TOTAL, 4, true)).bottom} ${await bottom()}`)
  check('and says the total', (await strip.innerText()).includes('20100'), await strip.innerText())
  const wide = await strip.boundingBox()
  const columnEnd = await cellAt(10, 5, false)
  check('over its table’s columns only', wide.x + wide.width < columnEnd.x, `${wide.x + wide.width}`)
  check('with no heading beside it, as column A is in view', (await view.locator('.sg-held .sg-rowhead').count()) === 0)
  await scrollTo(1000, 70)
  check('and its own once the table is first in view', (await view.locator('.sg-held .sg-rowhead').innerText()) === '204')
  const revision = () => page.evaluate(() => window.__sheets.editRevision)
  const before = await revision()
  await scrollTo(100000)
  check('it goes once the real one shows', (await strip.count()) === 0)
  const end = await page.evaluate(() => window.__sheets.geometryOf(0).y(204))
  const height = await scroller.evaluate((el) => el.clientHeight - 22)
  await scrollTo(end - height)
  check('which is as soon as all of it does', (await strip.count()) === 0)
  await scrollTo(end - height - 10)
  check('and not while part of it is cut off', (await strip.count()) === 1 && near((await cellAt(TOTAL, 4, true)).bottom, await bottom()))

  check('scrolling changes nothing in the workbook', (await revision()) === before)

  // The pointer and typing.
  await scrollTo(1000)
  await click(TOTAL, 3, true)
  check('a click picks the real cell and the view stays', (await focus()) === `${TOTAL},3` && (await scrolled()) === 1000, `${await focus()} ${await scrolled()}`)
  check('it’s selected there', near((await strip.locator('.sg-cur').boundingBox()).y + 1, await stripTop()))
  await page.keyboard.type('=SUM(Table1[Count])')
  await frames()
  const typing = await strip.locator('.sg-editor').boundingBox()
  check('its editor fits in the window', typing && typing.y + typing.height <= (await bottom()) + 1, JSON.stringify(typing))
  check('typing keeps the view', (await scrolled()) === 1000)
  if (shots) await page.screenshot({ path: `${shots}/typing.png` })
  await scrollTo(100000)
  check('scrolling to its place keeps what’s typed', (await view.locator('.sg-editor').inputValue()) === '=SUM(Table1[Count])' && (await page.evaluate(() => document.activeElement?.classList.contains('sg-editor'))))
  await scrollTo(1000)
  await page.keyboard.press('Tab')
  await frames()
  check('Tab puts it in and goes along the row', (await input(TOTAL, 3)).startsWith('=') && (await focus()) === `${TOTAL},4` && (await scrolled()) === 1000, `${await input(TOTAL, 3)} ${await focus()} ${await scrolled()}`)
  await page.keyboard.press('ArrowLeft')
  check('so do the arrows', (await focus()) === `${TOTAL},3` && (await scrolled()) === 1000)
  await click(TOTAL, 3, true, { clickCount: 2 })
  check('a double-click edits what it has', (await strip.locator('.sg-editor').inputValue()).startsWith('=SUM('))
  await page.keyboard.press('Escape')
  await frames()
  check('and Escape leaves it there', (await scrolled()) === 1000 && (await strip.locator('.sg-editor').count()) === 0)
  await click(TOTAL, 2, true, { button: 'right' })
  check('a right-click is on its cell too', (await focus()) === `${TOTAL},2` && (await scrolled()) === 1000, await focus())
  await page.keyboard.press('Escape')

  await click(TOTAL, 3, true, { clickCount: 2 })
  await scrollTo(100000)
  await page.keyboard.press('Tab')
  await frames()
  const went = await cellAt(TOTAL, 4, false)
  check('after scrolling away, Tab shows the cell it goes to', (await focus()) === `${TOTAL},4` && went.top >= (await scroller.boundingBox()).y + 21 && went.bottom <= (await bottom()) + 1, JSON.stringify(went))

  // An edit above shows in it at once.
  await select(60, 4)
  await page.keyboard.type('1000')
  await page.keyboard.press('Enter')
  await settled(() => strip.innerText(), (t) => t.includes('21042'))
  check('an edit above it changes the total', (await strip.innerText()).includes('21042'), await strip.innerText())

  // The keyboard: the selected cell stays clear of it.
  await select(50, 4)
  await scrollTo(1000)
  let covered = null
  for (let i = 0; i < 40; i++) {
    await page.keyboard.press('ArrowDown')
    await frames()
    const r = Number((await focus()).split(',')[0])
    if (await strip.count()) { if ((await cellAt(r, 4, false)).bottom > (await stripTop()) + 1) covered ??= r }
  }
  check('the cell moved to is never under it', covered === null && (await focus()) === '90,4', `${covered} ${await focus()}`)
  await page.keyboard.press('PageDown')
  await frames()
  const paged = Number((await focus()).split(',')[0])
  check('nor after Page Down', (await cellAt(paged, 4, false)).bottom <= (await stripTop()) + 1)
  await select(150, 4)
  for (let r = 151; r <= TOTAL + 1; r++) await page.keyboard.press('ArrowDown')
  await frames()
  check('the arrows go through the real total row and past it', (await focus()) === `${TOTAL + 1},4` && (await strip.count()) === 0)
  await select(50, 4)
  await scrollTo(900)
  await page.keyboard.press('Control+ArrowDown')
  await frames()
  check('and a jump to the end goes to its place', (await focus()) === `${TOTAL},4` && (await strip.count()) === 0, await focus())

  // A cell scrolled under it that's typed in shows, and so does a long text.
  await scrollTo(1000)
  const under = await page.evaluate(([top, h]) => window.__sheets.geometryOf(0).rowAt(top + h - 10), [1000, height])
  await select(under, 2)
  check('the fill handle of a cell under it is hidden too', (await view.locator('.sg-fill-handle').count()) === 0)
  await page.keyboard.type('over')
  await frames()
  const over = await view.locator('.sg-editor').boundingBox()
  check('the cell typed in is over it', await page.evaluate(([x, y]) => !!document.elementFromPoint(x, y)?.closest('.sg-editor'), [over.x + 8, over.y + over.height / 2]))
  await page.keyboard.press('Escape')

  // Dragging down from the rows goes on under it, and one in it stays in it.
  await scrollTo(1000)
  const from = await cellAt(60, 2, false)
  await page.mouse.move(from.x, from.y)
  await page.mouse.down()
  for (let i = 0; i < 6; i++) { await page.mouse.move(from.x + (i % 2), (await stripTop()) + 8); await frames() }
  await page.mouse.up()
  const dragged = await page.evaluate(() => window.__sheets.range)
  check('a drag onto it scrolls the rows under it', dragged.r0 === 60 && dragged.r1 > 70 && dragged.r1 < 110 && (await scrolled()) > 1000, JSON.stringify(dragged))
  await scrollTo(1000)
  const [a, b] = [await cellAt(TOTAL, 1, true), await cellAt(TOTAL, 4, true)]
  await page.mouse.move(a.x, a.y)
  await page.mouse.down()
  await page.mouse.move(b.x, b.y, { steps: 4 })
  await frames()
  await page.mouse.up()
  const along = await page.evaluate(() => { const r = window.__sheets.range; return [r.r0, r.c0, r.r1, r.c1].join() })
  await page.mouse.move(b.x, b.y)
  await page.mouse.down()
  await page.mouse.move(b.x + 64, b.y, { steps: 4 })
  await frames()
  await page.mouse.up()
  const past = await page.evaluate(() => { const r = window.__sheets.range; return [r.r0, r.c0, r.r1, r.c1].join() })
  check('and past the table’s side the view stays', past === `${TOTAL},4,${TOTAL},5` && (await scrolled()) === 1000, `${past} ${await scrolled()}`)
  check('a drag along it picks its cells', along === `${TOTAL},1,${TOTAL},4`, along)

  // The fill handle copies a total to the next column.
  await click(TOTAL, 3, true)
  const handle = await strip.locator('.sg-fill-handle').boundingBox()
  const to = await cellAt(TOTAL, 2, true)
  await page.mouse.move(handle.x + 2, handle.y + 2)
  await page.mouse.down()
  await page.mouse.move(to.x, to.y, { steps: 6 })
  await frames()
  await page.mouse.up()
  await settled(() => input(TOTAL, 2), (t) => t.startsWith('='))
  check('filling from it fills the real cells and keeps the view', (await input(TOTAL, 2)).startsWith('=') && (await scrolled()) === 1000, await input(TOTAL, 2))

  // From rows and the total together it goes sideways only, and not up over the rows on the screen.
  await run({ cmd: 'select', sheet: 0, anchor: [TOTAL - 4, 3], focus: [TOTAL, 3] })
  await scrollTo(1000)
  const corner = await strip.locator('.sg-fill-handle').boundingBox()
  await page.mouse.move(corner.x + 2, corner.y + 2)
  await page.mouse.down()
  await page.mouse.move(corner.x + 20, corner.y - 60, { steps: 6 })
  await frames()
  const preview = await strip.locator('.sg-fill-preview').boundingBox()
  // Held at the side, which scrolls the table out of view.
  const side = await scroller.evaluate((el) => el.getBoundingClientRect().left + el.clientWidth - 20)
  await page.mouse.move(side, corner.y, { steps: 3 })
  await settled(() => scroller.evaluate((el) => el.scrollLeft), (x) => x > 600)
  const far = await view.locator('.sg-body > .sg-fill-preview').boundingBox()
  await page.keyboard.press('Escape')
  await page.mouse.up()
  check('a fill from it never goes up', preview && preview.height < 20 * 6, JSON.stringify(preview))
  check('nor once it scrolls sideways', far && far.height < 20 * 6 && (await scrolled()) === 1000 && (await scroller.evaluate((el) => el.scrollLeft)) > 600, JSON.stringify(far))
  await scrollTo(1000)

  // Shift-click takes in all down to it, also when the pointer moves a little.
  await select(60, 4)
  await scrollTo(1000)
  const last = await cellAt(TOTAL, 4, true)
  await page.keyboard.down('Shift')
  await page.mouse.move(last.x, last.y)
  await page.mouse.down()
  await page.mouse.move(last.x + 2, last.y)
  await frames()
  await page.mouse.up()
  await page.keyboard.up('Shift')
  const all = await page.evaluate(() => { const r = window.__sheets.range; return [r.r0, r.r1].join() })
  check('Shift-click selects down to it', all === `60,${TOTAL}` && (await scrolled()) === 1000, `${all} ${await scrolled()}`)

  // Clicking it puts in what's typed elsewhere.
  await select(60, 2)
  await page.keyboard.type('West')
  await click(TOTAL, 4, true)
  await frames()
  check('a click on it ends typing elsewhere and keeps the view', (await input(60, 2)) === 'West' && (await focus()) === `${TOTAL},4` && (await scrolled()) === 1000, `${await focus()} ${await scrolled()}`)
  await run({ cmd: 'undo' })

  // The scrollbar is right above it, and at the edge again once it's in its place with its editor.
  const bar = () => page.evaluate(() => document.querySelector('.overlay-scrollbar-x[data-shown]')?.getBoundingClientRect().bottom ?? null)
  await scrollTo(1010)
  const heldAt = await stripTop()
  const isAbove = (b) => b !== null && b <= heldAt && b > heldAt - 12
  const above = await settled(bar, isAbove)
  check('the scrollbar is above it', isAbove(above), `${above} ${heldAt}`)
  await click(TOTAL, 4, true, { clickCount: 2 })
  await scrollTo(100000)
  const edge = await bottom()
  const atEdge = (b) => b !== null && b > edge - 12 && b <= edge
  const moved = await settled(bar, atEdge)
  check('and at the edge when it isn’t held', atEdge(moved), `${moved} ${edge}`)
  await page.keyboard.press('Escape')
  await scrollTo(1000)

  // Filtered: it's held over the rows that are left, and not when they all fit.
  await run({ cmd: 'setFilter', sheet: 0, row: 2, col: 2, off: ['North'] })
  await frames()
  await scrollTo(600)
  check('with a filter on it stays too', (await strip.count()) === 1 && near((await cellAt(TOTAL, 4, true)).bottom, await bottom()) && (await shows(TOTAL, 4)) !== '21042', await shows(TOTAL, 4))
  await run({ cmd: 'undo' })
  await run({ cmd: 'hideLines', sheet: 0, rows: true, from: 3, to: TOTAL - 1, hide: true })
  await scrollTo(0)
  check('with no rows left there’s nothing to hold', (await strip.count()) === 0)
  await run({ cmd: 'undo' })

  // Frozen rows and columns that cut through the table.
  await run({ cmd: 'freeze', sheet: 0, rows: 3, cols: 2 })
  await scrollTo(1000, 120)
  check('with frozen columns it’s in both parts', (await strip.count()) === 2 && (await view.locator('.sg-pane.total.left').innerText()).includes('Total'), `${await strip.count()}`)
  const left = await view.locator('.sg-pane.total.left').boundingBox()
  await page.mouse.click(left.x + 20, left.y + left.height / 2)
  check('a click in the frozen part picks its cell', (await focus()) === `${TOTAL},1` && (await scrolled()) === 1000, await focus())
  await page.keyboard.press('ArrowRight')
  await frames()
  check('and the arrows go on into the other', (await focus()) === `${TOTAL},2` && (await scrolled()) === 1000, await focus())
  if (shots) await page.screenshot({ path: `${shots}/frozen.png` })
  const low = await page.evaluate(([top, h]) => window.__sheets.geometryOf(0).rowAt(top + h - 10), [1000, height])
  await select(low, 1)
  await page.keyboard.type('over')
  await frames()
  const frozenEditor = await view.locator('.sg-editor').boundingBox()
  check('a frozen cell typed in is over it too', await page.evaluate(([x, y]) => !!document.elementFromPoint(x, y)?.closest('.sg-editor'), [frozenEditor.x + 8, frozenEditor.y + frozenEditor.height / 2]))
  await page.keyboard.press('Escape')

  // Zoomed, and in a window with no room for it.
  for (const way of ['in', 'out', 'out', 'out']) await view.getByRole('button', { name: new RegExp(`^Zoom ${way}`) }).click()
  await scrollTo(700)
  const zoomed = await cellAt(TOTAL, 4, true)
  check('zoomed out it’s still at the bottom', near(zoomed.bottom, await bottom()), `${zoomed.bottom} ${await bottom()}`)
  await page.mouse.click(zoomed.x, zoomed.y)
  check('and a click is on its cell', (await focus()) === `${TOTAL},4`, await focus())
  await run({ cmd: 'freeze', sheet: 0, rows: 0, cols: 0 })
  await page.setViewportSize({ width: 700, height: 420 })
  await frames()
  await scrollTo(700)
  check('a small window has it', (await strip.count()) === 1)
  if (shots) await page.screenshot({ path: `${shots}/small.png` })
  await run({ cmd: 'columnWidth', sheet: 0, col: 1, px: 1200 })
  await scrollTo(700, 100)
  check('also when one column fills it', (await strip.count()) === 1 && (await strip.innerText()).includes('Total'))
  await scrollTo(700, 100000)
  check('and it’s gone once the table is out of view', (await strip.count()) === 0 && (await scroller.getAttribute('data-bar-above')) === null)

} finally { await done(browser, logs) }
