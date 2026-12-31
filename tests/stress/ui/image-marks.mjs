// Text and the eraser in the Images editor, and where the edits go: a macOS screenshot is saved as
// the PNG it is, and a picture Writan can't write (HEIC, GIF) as a new file beside it, without
// converting it first. Text still being typed is saved, and comes back after a crash.
// SHOTS=dir saves the screenshots for a pull request.
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, check, crash, done, settled, shot, TMP } from './harness.mjs'

const dir = join(TMP, 'image-marks')
mkdirSync(dir, { recursive: true })
const shots = process.env.SHOTS
if (shots) mkdirSync(shots, { recursive: true })
const GIF = Buffer.from('R0lGODdhAQABAIAAAP///wAAACwAAAAAAQABAAACAkQBADs=', 'base64')
const gif = join(dir, 'moving.gif')
writeFileSync(gif, GIF)

const { browser, page, logs } = await launch({
  viewport: { width: 1000, height: 700 },
  init: () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } })),
})
page.setDefaultTimeout(5000)
const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
const view = '.view[data-active="true"]'
const box = page.locator(`${view} .img-text`)
const picture = page.locator(`${view} .img-picture`)
const tool = (name) => page.locator(`${view} .img-toolbar button[title^="${name}"]`).click()
const tab = () => page.evaluate(() => { const ws = window.__workspace.useWorkspace.getState(); const t = ws.tabs.find((x) => x.id === ws.activeId); return { path: t.path, dirty: t.dirty } })
const save = async () => {
  await page.keyboard.press(`${mod}+s`)
  return settled(tab, (t) => !t.dirty)
}
const files = () => page.evaluate(() => [...window.__fake.files.keys()])
/** The type a picture is, how big, and the box around its red pixels. */
const look = (path) =>
  page.evaluate(async (path) => {
    const ws = window.__workspace
    const bytes = path ? window.__fake.files.get(path) : await ws.getEditor(ws.useWorkspace.getState().activeId).getBytes()
    const bitmap = await createImageBitmap(new Blob([bytes]))
    const c = document.createElement('canvas')
    c.width = bitmap.width
    c.height = bitmap.height
    const ctx = c.getContext('2d')
    ctx.drawImage(bitmap, 0, 0)
    const { data } = ctx.getImageData(0, 0, c.width, c.height)
    let [left, top, right, bottom, count] = [c.width, c.height, 0, 0, 0]
    for (let i = 0; i < data.length; i += 4) {
      if (data[i] < 200 || data[i + 1] > 120) continue
      const [x, y] = [(i / 4) % c.width, Math.floor(i / 4 / c.width)]
      ;[left, top, right, bottom, count] = [Math.min(left, x), Math.min(top, y), Math.max(right, x), Math.max(bottom, y), count + 1]
    }
    return { png: bytes[0] === 0x89, jpeg: bytes[0] === 0xff, width: c.width, height: c.height, count, left, top, right, bottom }
  }, path)

try {
  await start(page)
  // macOS puts a narrow space before "pm".
  const screenshot = join(dir, 'Screenshot 2026-12-31 at 4.53.31\u202fpm.png')
  const plain = await page.evaluate(() => {
    const c = document.createElement('canvas')
    c.width = 1600
    c.height = 1000
    const ctx = c.getContext('2d')
    ctx.fillStyle = '#fff'
    ctx.fillRect(0, 0, c.width, c.height)
    ctx.fillStyle = '#dde'
    ctx.fillRect(100, 100, 500, 300)
    return c.toDataURL('image/png').split(',')[1]
  })
  writeFileSync(screenshot, Buffer.from(plain, 'base64'))

  // ── Text
  await open(page, screenshot)
  await picture.waitFor()
  const frame = await picture.boundingBox()
  const zoom = 1600 / frame.width
  await tool('Text')
  await page.mouse.click(frame.x + frame.width - 160, frame.y + 100)
  await page.keyboard.type('What is this whole section for?')
  await page.keyboard.press('Enter')
  await page.keyboard.type('Remove it')
  const typed = await box.boundingBox()
  check('text wraps at the edge of the picture', typed.x + typed.width <= frame.x + frame.width + 1 && typed.height > 70, JSON.stringify(typed))
  check('it counts as unsaved while it’s typed', (await tab()).dirty)
  if (shots) await shot(page, join(shots, 'text-typing.png'), `${view} .img-viewer`)
  const before = await look()
  check('and is in the picture’s bytes with the box still open', before.count > 200 && (await box.count()) === 1, JSON.stringify(before))
  await page.locator(`${view} .img-swatch[data-color="#0a84ff"]`).click()
  check('a color is for the text being typed', (await box.count()) === 1 && (await look()).count === 0)
  await page.locator(`${view} .img-swatch[data-color="#ff3b30"]`).click()
  await page.mouse.click(frame.x + 60, frame.y + frame.height - 60)
  check('a click elsewhere finishes it', (await box.count()) === 0)
  if (shots) await shot(page, join(shots, 'text-done.png'), `${view} .img-viewer`)
  const drawn = await look()
  const at = { left: (typed.x - frame.x) * zoom, top: (typed.y - frame.y) * zoom, right: (typed.x + typed.width - frame.x) * zoom, bottom: (typed.y + typed.height - frame.y) * zoom }
  check('it’s drawn where it was typed, on as many lines', drawn.left >= at.left - 2 && drawn.right <= at.right + 2 && drawn.top >= at.top && drawn.top < at.top + 20 && drawn.bottom <= at.bottom && drawn.bottom > at.bottom - 25, JSON.stringify({ drawn, at }))

  let saved = await save()
  check('a screenshot is saved as the PNG it is', saved.path === screenshot && (await look(screenshot)).png && (await files()).length === 1, JSON.stringify(await files()))

  // ── The eraser
  await tool('Line')
  await page.mouse.move(frame.x + 60, frame.y + 300)
  await page.mouse.down()
  await page.mouse.move(frame.x + 400, frame.y + 300, { steps: 3 })
  await page.mouse.up()
  // Turned after they were drawn, so the marks are somewhere else on screen.
  await page.locator(`${view} button[title="Turn right"]`).click()
  const turned = await look()
  const now = await picture.boundingBox()
  const scale = now.width / turned.width
  await tool('Eraser')
  // The line runs down now. One quick move across it.
  const lineX = now.x + (1000 - 300 * zoom) * scale
  const lineY = now.y + 200 * zoom * scale
  await page.mouse.move(lineX - 60, lineY)
  await page.mouse.down()
  await page.mouse.move(lineX + 60, lineY)
  await page.mouse.up()
  const without = await look()
  check('the eraser takes out the whole mark it crosses, and only that', turned.count - without.count > 800 && without.count > 200, `${turned.count} → ${without.count}`)
  await page.keyboard.press(`${mod}+z`)
  check('undo brings it back', (await look()).count === turned.count)
  await page.keyboard.press(`${mod}+${process.platform === 'darwin' ? 'Shift+z' : 'y'}`)
  check('redo takes it out again', (await look()).count === without.count)
  // The text, and then the turn undone: nothing's left, so it's the file it was.
  const word = { x: now.x + (without.left + 6) * scale, y: now.y + ((without.top + without.bottom) / 2) * scale }
  await page.mouse.click(word.x, word.y)
  check('and text', (await look()).count === 0)
  await page.locator(`${view} button[title="Turn left"]`).click()
  await page.locator(`${view} button[title="Turn left"]`).click()

  // The picture is on its side now: what's drawn after a turn goes where it's drawn.
  const side = await picture.boundingBox()
  await tool('Line')
  await page.mouse.move(side.x + 50, side.y + 100)
  await page.mouse.down()
  await page.mouse.move(side.x + 150, side.y + 100, { steps: 3 })
  await page.mouse.up()
  const after = await look()
  const k = side.width / after.width
  check('a mark made after a turn is where it was drawn', Math.abs(after.left * k - 50) < 4 && Math.abs(after.right * k - 150) < 4 && Math.abs(after.top * k - 100) < 4, JSON.stringify(after))
  await page.keyboard.press(`${mod}+z`)

  // ── Right-click
  await picture.click({ button: 'right', position: { x: 100, y: 100 } })
  const items = await page.locator('.menu .menu-item').allInnerTexts()
  check('a right-click offers Copy', items.length === 1 && items[0].startsWith('Copy'), items.join())
  await page.keyboard.press('Escape')

  // ── Types Writan can't write
  await open(page, gif)
  await page.waitForFunction(() => document.querySelector('.view[data-active="true"] .img-picture')?.width === 1)
  await save()
  check('without edits, nothing is written beside a GIF', (await tab()).path === gif && !(await files()).some((f) => f.endsWith('moving.png')))
  await page.locator(`${view} button[title="Turn right"]`).click()
  check('the tools are there at once, and a note says where edits go', (await page.locator(`${view} .converted-note`).innerText()).endsWith('Edits save to a new moving.png'))
  saved = await save()
  check('its edits go to a PNG beside it', saved.path === join(dir, 'moving.png') && (await look(saved.path)).png, JSON.stringify(saved))
  await page.keyboard.press(`${mod}+z`)
  await settled(tab, (t) => t.dirty)
  await save()
  check('with every edit undone, that file is still a PNG', (await look(saved.path)).png)
  check('and the GIF stays as it was', readFileSync(gif).equals(GIF) && !(await page.evaluate((p) => window.__fake.writes.slice(1).some((w) => w.path === p && w.size !== 35), gif)))

  // ── A crash while typing
  await open(page, screenshot)
  await page.waitForFunction(() => document.querySelector('.view[data-active="true"] .img-picture')?.width > 1)
  const again = await picture.boundingBox()
  await tool('Text')
  await page.mouse.click(again.x + 100, again.y + 200)
  const kept = await look()
  await page.keyboard.type('Half typed')
  await page.waitForTimeout(1500)
  await crash(page)
  await page.waitForFunction(() => window.__workspace?.useWorkspace.getState().tabs.some((t) => t.dirty))
  await page.evaluate(() => { const ws = window.__workspace.useWorkspace.getState(); ws.activate(ws.tabs.find((t) => t.dirty).id) })
  await picture.waitFor()
  const back = await look()
  check('text that was being typed comes back after a crash', back.count > kept.count + 100, `${kept.count} → ${back.count}`)
} catch (err) {
  check('ran to the end', false, err.stack)
}
await done(browser, logs)
