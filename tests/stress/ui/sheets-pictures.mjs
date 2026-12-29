// Pictures and shapes on a sheet: pasted, moved, sized, turned, cropped, restacked, restyled and deleted, with undo,
// after a crash and after saving. SHOTS=dir saves screenshots.
import { launch, start, open, check, done, settled, shot, crash } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  const run = (cmd) => page.evaluate((c) => window.__sheets.run(c), cmd)
  const view = page.locator('.view[data-active="true"]')
  const near = (a, b, by = 1.5) => Math.abs(a - b) <= by
  // Each one's box and turn, back to front, once the code that says so is here.
  const shapes = () => page.evaluate(() => {
    const e = window.__sheets
    return e.picturesOf(0).filter((p) => p.id).map((p) => ({ front: p.front, ...e.shapesView([p.id])?.shapes[0] }))
  })
  const becomes = async (what, ok, read = shapes) => { const now = await settled(read, ok); check(what, ok(now), JSON.stringify(now).slice(0, 600)) }
  const drag = async (from, dx, dy, keys = []) => {
    const b = await from.boundingBox()
    const [x, y] = [b.x + b.width / 2, b.y + b.height / 2]
    for (const k of keys) await page.keyboard.down(k)
    await page.mouse.move(x, y)
    await page.mouse.down()
    await page.mouse.move(x + dx / 2, y + dy / 2)
    await page.mouse.move(x + dx, y + dy)
    await page.mouse.up()
    for (const k of keys) await page.keyboard.up(k)
  }
  const handle = (i) => view.locator('.sg-frame .sg-handle').nth(i)

  // A picture pasted with a cell selected goes there, and is selected.
  await page.evaluate(() => window.__sheets.loadCommands())
  await run({ cmd: 'input', sheet: 0, row: 0, col: 0, text: '7' })
  await run({ cmd: 'addChart', sheet: 0, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, kind: 'column' })
  await run({ cmd: 'moveChart', sheet: 0, index: 0, x: 384, y: 100, w: 320, h: 200 })
  await run({ cmd: 'select', sheet: 0, anchor: [2, 1], focus: [2, 1] })
  await view.locator('.sg-input').focus()
  await page.evaluate(async () => {
    const canvas = Object.assign(document.createElement('canvas'), { width: 200, height: 120 })
    const c = canvas.getContext('2d')
    c.fillStyle = '#4472C4'
    c.fillRect(0, 0, 200, 120)
    c.fillStyle = '#FFC000'
    c.fillRect(0, 0, 100, 60)
    const blob = await new Promise((done) => canvas.toBlob(done))
    const data = new DataTransfer()
    data.items.add(new File([blob], 'Logo.png', { type: 'image/png' }))
    document.activeElement.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
  })
  await becomes('a pasted picture goes at the selected cell', ([p]) => p?.is === 'picture' && near(p.x, 64) && near(p.y, 40) && p.w === 200 && p.h === 120)
  const picture = view.locator('.sg-picture.can')
  await handle(8).waitFor()

  await drag(picture, 30, 50)
  await becomes('dragging it moves it', ([p]) => near(p.x, 94) && near(p.y, 90) && p.w === 200)
  await drag(handle(4), 100, 0)
  await becomes('and a corner sizes it in proportion', ([p]) => near(p.w, 300) && near(p.h, 180) && near(p.x, 94))
  await page.keyboard.press('ArrowRight')
  await becomes('the arrow keys move it a pixel', ([p]) => near(p.x, 95, 0.6))
  await run({ cmd: 'undo' })
  await run({ cmd: 'undo' })
  await becomes('undo takes back one change at a time', ([p]) => near(p.x, 94) && near(p.w, 200))

  // Cropped by a quarter from the left.
  await view.getByRole('button', { name: 'Crop', exact: true }).click()
  const edge = page.locator('.crop-handle.w')
  await edge.waitFor()
  await drag(edge, 50, 0)
  await page.keyboard.press('Enter')
  await becomes('cropping cuts a side off', ([p]) => near(p.crop[0], 0.25, 0.02) && near(p.w, 150) && near(p.x, 144))

  // In the corner of frozen rows and columns, it's cropped where it shows, however far the rest is scrolled.
  const id = (await shapes())[0].id
  await page.evaluate((id) => { const e = window.__sheets; e.changeShapes({ shape: 'place', places: [{ id, x: 10, y: 10, w: 150, h: 120 }] }); e.run({ cmd: 'freeze', sheet: 0, rows: 7, cols: 3 }) }, id)
  await view.locator('.sg-scroller').evaluate((el) => el.scrollTo(700, 400))
  await view.locator('.sg-pane.topleft .can').first().waitFor()
  await view.getByRole('button', { name: 'Crop', exact: true }).click()
  await edge.waitFor()
  const [shown, cut] = await Promise.all([view.locator('.sg-pane.topleft .sg-frame').boundingBox(), page.locator('.crop-handle.w').boundingBox()])
  check('cropping is where it shows in frozen cells', near(shown.x, cut.x + cut.width / 2, 8) && near(shown.y + shown.height / 2, cut.y + cut.height / 2, 8), JSON.stringify([shown, cut]))
  await page.keyboard.press('Escape')
  await run({ cmd: 'undo' })
  await run({ cmd: 'undo' })
  await view.locator('.sg-scroller').evaluate((el) => el.scrollTo(0, 0))

  await drag(handle(8), 200, 90)
  await becomes('the handle above turns it', ([p]) => p.rot > 45 && p.rot < 135 && near(p.w, 150))
  await view.getByRole('textbox', { name: 'Alt text' }).fill('Our logo')
  await view.getByRole('textbox', { name: 'Alt text' }).blur()
  await view.locator('label.field', { hasText: 'With cells' }).locator('select').selectOption('not')
  await view.getByRole('button', { name: 'Send to back' }).click()
  await becomes('its alt text, place among the cells and layer change', ([p]) => p.alt.text === 'Our logo' && p.moves === 'not' && !p.front)
  if (shots) await shot(page, `${shots}/pictures.png`)
  await run({ cmd: 'columnWidth', sheet: 0, col: 0, px: 200 })
  const was = JSON.stringify(await shapes())
  await becomes('it stays in place when a column gets wider', ([p]) => near(p.x, 144) && near(p.w, 150))

  await crash(page)
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  await page.evaluate(() => window.__sheets.loadCommands())
  const same = (now) => JSON.stringify(now) === was
  await becomes('it’s there after a crash', same)
  await page.evaluate(() => window.__fake.files.set('/tmp/pictures.xlsx', window.__sheets.doc.save()))
  await open(page, '/tmp/pictures.xlsx')
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.length === 2 && window.__sheets?.sheets.length)
  await page.evaluate(() => window.__sheets.loadCommands())
  const saved = await shapes()
  check('and after saving and opening', saved.length === 1 && saved[0].alt.text === 'Our logo' && saved[0].moves === 'not' && near(saved[0].w, 150) && near(saved[0].crop[0], 0.25, 0.02), JSON.stringify(saved))
  check('with the picture', await page.evaluate(async () => (await window.__sheets.paintPictures(0)).length === 1))

  // A right-click is about the shape under it, whichever was selected.
  await page.evaluate(() => {
    const e = window.__sheets
    e.changeShapes({ shape: 'picture', media: e.doc.addSheetPicture('image/png', new Uint8Array([1])), name: 'Second', x: 500, y: 320, w: 100, h: 60 })
  })
  await view.locator('.sg-shape.can .im').first().click()
  await view.getByRole('img', { name: 'Second' }).click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Delete', exact: true }).click()
  await becomes('the menu deletes the one it opened on', (now) => now.length === 1 && now[0].id === saved[0].id)

  // Turned, it's drawn as shapes are.
  await view.locator('.sg-shape.can .im').first().click()
  await handle(8).waitFor()
  await page.keyboard.press('Delete')
  await becomes('Delete takes it out', (now) => !now.length)
  const left = await page.evaluate(() => { const b = window.__sheets.doc.save(); return new TextDecoder('latin1').decode(b).includes('xl/media/') })
  check('and out of the file', !left)
} finally {
  await done(browser, logs)
}
