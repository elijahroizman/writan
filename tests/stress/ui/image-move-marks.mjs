// Marks in the Images editor after they're drawn: moved, resized, recolored, retyped and deleted,
// also once the picture is turned. And blur and black out, which leave nothing to read in the file.
// SHOTS=dir saves the screenshots for a pull request.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, check, done, settled, shot, TMP } from './harness.mjs'

const dir = join(TMP, 'image-move-marks')
mkdirSync(dir, { recursive: true })
const shots = process.env.SHOTS
if (shots) mkdirSync(shots, { recursive: true })
const { browser, page, logs } = await launch({
  viewport: { width: 1000, height: 700 },
  init: () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } })),
})
page.setDefaultTimeout(5000)
const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
const view = '.view[data-active="true"]'
const box = page.locator(`${view} .img-text`)
const button = (name) => page.locator(`${view} .img-toolbar button[title^="${name}"]`)
const tool = (name) => button(name).click()
const drag = async (from, to) => {
  await page.mouse.move(...from)
  await page.mouse.down()
  await page.mouse.move((from[0] + to[0]) / 2, (from[1] + to[1]) / 2)
  await page.mouse.move(...to)
  await page.mouse.up()
}
/** The picture as it would be saved: its size, and the box around the pixels of a color, on screen. */
const look = (color = 'red') =>
  page.evaluate(async (color) => {
    const ws = window.__workspace
    const bytes = await ws.getEditor(ws.useWorkspace.getState().activeId).getBytes()
    const bitmap = await createImageBitmap(new Blob([bytes]))
    const c = document.createElement('canvas')
    c.width = bitmap.width
    c.height = bitmap.height
    const ctx = c.getContext('2d')
    ctx.drawImage(bitmap, 0, 0)
    const { data } = ctx.getImageData(0, 0, c.width, c.height)
    const is = { red: (r, g, b) => r > 200 && g < 120 && b < 120, blue: (r, g, b) => r < 80 && b > 200, black: (r, g, b) => r + g + b < 30 }[color]
    let [left, top, right, bottom, count] = [Infinity, Infinity, -1, -1, 0]
    for (let i = 0; i < data.length; i += 4) {
      if (!is(data[i], data[i + 1], data[i + 2])) continue
      const [x, y] = [(i / 4) % c.width, Math.floor(i / 4 / c.width)]
      ;[left, top, right, bottom, count] = [Math.min(left, x), Math.min(top, y), Math.max(right, x), Math.max(bottom, y), count + 1]
    }
    const at = document.querySelector('.view[data-active="true"] .img-picture').getBoundingClientRect()
    const k = at.width / c.width
    return { count, left: at.left + left * k, top: at.top + top * k, right: at.left + right * k, bottom: at.top + bottom * k }
  }, color)
const near = (a, b, by = 3) => Math.abs(a - b) <= by
const brief = (r) => [r.left, r.top, r.right, r.bottom].map(Math.round).join()

try {
  await start(page)
  const path = join(dir, 'shot.png')
  writeFileSync(path, Buffer.from(await page.evaluate(() => {
    const c = document.createElement('canvas')
    c.width = 1600
    c.height = 1000
    const ctx = c.getContext('2d')
    ctx.fillStyle = '#fff'
    ctx.fillRect(0, 0, c.width, c.height)
    // Something to hide.
    ctx.fillStyle = '#000'
    ctx.font = '40px sans-serif'
    ctx.fillText('Password: hunter2', 1000, 800)
    return c.toDataURL('image/png').split(',')[1]
  }), 'base64'))
  await open(page, path)
  await page.locator(`${view} .img-picture`).waitFor()
  const at = await page.locator(`${view} .img-picture`).boundingBox()
  const p = (x, y) => [at.x + x, at.y + y]

  // ── A box, moved and resized
  await tool('Box')
  await drag(p(100, 100), p(200, 160))
  await tool('Move marks')
  await drag(p(100, 130), p(150, 180))
  let red = await look()
  check('a mark moves by dragging it', near(red.left, at.x + 150) && near(red.top, at.y + 150) && near(red.right, at.x + 250), brief(red))
  await drag([red.right - 1, red.bottom - 1], p(350, 300))
  red = await look()
  check('and is resized by a corner, the other staying', near(red.left, at.x + 150) && near(red.top, at.y + 150) && near(red.right, at.x + 350) && near(red.bottom, at.y + 300), brief(red))
  if (shots) await shot(page, join(shots, 'mark-picked.png'), `${view} .img-viewer`)
  await page.locator(`${view} .img-swatch[data-color="#0a84ff"]`).click()
  check('a color goes on the picked mark', (await look()).count === 0 && (await look('blue')).count > 100)
  await page.keyboard.press(`${mod}+z`)
  await page.keyboard.press(`${mod}+z`)
  red = await look()
  check('undo takes back one change at a time', near(red.right, at.x + 250), brief(red))
  await page.mouse.click(red.left + 1, red.top + 20)
  await page.keyboard.press('Delete')
  check('Delete removes the picked mark', (await look()).count === 0)

  // ── A line, by its end
  await tool('Line')
  await drag(p(100, 300), p(200, 300))
  await tool('Move marks')
  await page.mouse.click(...p(150, 300))
  await drag(p(200, 300), p(200, 400))
  red = await look()
  check('a line is resized by its end', near(red.left, at.x + 100) && near(red.top, at.y + 300) && near(red.right, at.x + 200) && near(red.bottom, at.y + 400), brief(red))
  await page.mouse.click(...p(150, 350))
  await page.keyboard.press('Delete')

  // ── Text, retyped after the picture is turned
  await tool('Text')
  await page.mouse.click(...p(100, 200))
  await page.keyboard.type('First')
  await page.keyboard.press('Escape')
  const first = await look()
  await tool('Turn right')
  const turned = await look()
  check('text turns with the picture', turned.bottom - turned.top > turned.right - turned.left, brief(turned))
  await tool('Move marks')
  await page.mouse.dblclick((turned.left + turned.right) / 2, (turned.top + turned.bottom) / 2)
  check('a double-click opens it again', (await box.innerText()) === 'First')
  await page.keyboard.type(' and second')
  const typing = await box.boundingBox()
  if (shots) await shot(page, join(shots, 'text-turned.png'), `${view} .img-viewer`)
  await page.keyboard.press('Escape')
  const longer = await look()
  check('what’s typed goes on from there', near(longer.top, turned.top) && near(longer.right, turned.right) && longer.bottom > turned.bottom + 40 && longer.bottom < typing.y + typing.height, `${brief(turned)} → ${brief(longer)}`)
  await drag([(longer.left + longer.right) / 2, longer.top + 10], [(longer.left + longer.right) / 2 - 80, longer.top + 60])
  const away = await look()
  check('it moves the way it’s dragged', near(away.left, longer.left - 80) && near(away.top, longer.top + 50), `${brief(longer)} → ${brief(away)}`)
  for (let i = 0; i < 3; i++) await page.keyboard.press(`${mod}+z`)
  const back = await look()
  check('undo brings back the text as it was', near(back.left, first.left) && near(back.right, first.right) && back.count === first.count, `${brief(first)} → ${brief(back)}`)
  await page.keyboard.press(`${mod}+z`)

  // ── Blur and black out
  const secret = await look('black')
  const cover = [[secret.left - 6, secret.top - 6], [secret.right + 6, secret.bottom + 6]]
  await tool('Blur or black out')
  await drag(...cover)
  check('blur leaves none of the letters', (await look('black')).count === 0, `${secret.count} → ${(await look('black')).count}`)
  if (shots) await shot(page, join(shots, 'blur.png'), `${view} .img-viewer`)
  await tool('Move marks')
  await page.mouse.click(secret.left + 20, secret.top + 5)
  await page.locator(`${view} .img-toolbar`).getByRole('button', { name: 'Black out', exact: true }).click()
  const black = await look('black')
  check('black out covers all of it', near(black.left, cover[0][0]) && near(black.bottom, cover[1][1]) && black.count > secret.count * 3, brief(black))
  await drag([secret.left + 20, secret.top + 5], [secret.left + 20, secret.top - 195])
  check('moved away, the picture under it is as it was', (await look('black')).bottom > secret.bottom - 3)
  await page.keyboard.press(`${mod}+z`)

  // ── A drag that's cut short
  const covered = (await look('black')).count
  const grab = async () => {
    await page.mouse.move(secret.left + 20, secret.top + 5)
    await page.mouse.down()
    await page.mouse.move(secret.left + 26, secret.top + 9)
    await page.mouse.move(secret.left + 24, secret.top + 7)
  }
  await grab()
  // A second finger, as to pinch.
  await page.evaluate(() => {
    const stage = document.querySelector('.view[data-active="true"] .img-stage')
    stage.setPointerCapture = () => {}
    const at = stage.getBoundingClientRect()
    stage.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, pointerId: 99, button: 0, clientX: at.left + 5, clientY: at.bottom - 5 }))
    delete stage.setPointerCapture
  })
  await page.mouse.up()
  const after = await look('black')
  check('a second finger during a drag leaves it hidden', near(after.count, covered, covered * 0.05), `${covered} → ${after.count}`)
  await page.keyboard.press(`${mod}+z`)
  await grab()
  await page.keyboard.press(`${mod}+z`)
  await page.mouse.up()
  check('undo during a drag takes back only the drag', (await look('black')).count === covered, `${covered} → ${(await look('black')).count}`)
  await page.keyboard.press(`${mod}+s`)
  await settled(() => page.evaluate(() => window.__workspace.useWorkspace.getState().tabs[0].dirty), (d) => !d)
} catch (err) {
  check('ran to the end', false, err.stack)
}
await done(browser, logs)
