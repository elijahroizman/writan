// Writan's own scrollbars (src/lib/scrollbars.ts), on a Mac too: the web view's never show, and a
// bar shows on a scroll or at the edge, drags, fades, and goes when its tab or box does.
import { fileURLToPath } from 'node:url'
import { launch, start, check, done } from './harness.mjs'

const init = () => {
  if (/Linux/.test(navigator.platform)) Object.defineProperty(navigator, 'platform', { get: () => 'MacIntel' })
}
// `scrollbars` turns on the browser's classic ones, which take room, as on a Mac with a mouse.
const { browser, page, logs } = await launch({ init, scrollbars: true })
const SHOWN = '.overlay-scrollbar-y[data-shown]'
const word = fileURLToPath(new URL('../samples/L1-layout-check.docx', import.meta.url))
const sheet = fileURLToPath(new URL('../samples/L1-layout-check.xlsx', import.meta.url))
const open = (path) => page.evaluate((p) => window.__workspace.useWorkspace.getState().openPaths([p]), path)
/** The box that scrolls furthest in the tab in front. */
const scroller = () =>
  page.evaluateHandle(() => {
    const boxes = [...document.querySelectorAll(".view[data-active='true'] *")].filter((el) => /auto|scroll/.test(getComputedStyle(el).overflowY) && el.scrollHeight - el.clientHeight > 40)
    return boxes.sort((a, b) => b.clientWidth - a.clientWidth)[0]
  })
const bars = () => page.locator(SHOWN).count()

try {
  await start(page)
  await open(word)
  await page.waitForFunction(() => [...document.querySelectorAll(".view[data-active='true'] *")].some((el) => /auto|scroll/.test(getComputedStyle(el).overflowY) && el.scrollHeight - el.clientHeight > 40))
  const box = await scroller()
  const area = await box.boundingBox()
  const middle = [area.x + area.width / 2, area.y + area.height / 2]

  const room = await page.evaluate(() => [...document.querySelectorAll('*')].filter((el) => /auto|scroll/.test(getComputedStyle(el).overflowY) && el instanceof HTMLElement).map((el) => el.offsetWidth - el.clientWidth - parseFloat(getComputedStyle(el).borderLeftWidth) - parseFloat(getComputedStyle(el).borderRightWidth)).filter((w) => w > 0.5))
  check('the web view’s scrollbars take no room', room.length === 0, room.join(' '))

  await page.mouse.move(...middle)
  // A wheel turned before the pages are up scrolls nothing.
  for (let i = 0; i < 40 && !(await box.evaluate((el) => el.scrollTop)); i++) {
    await page.mouse.wheel(0, 60)
    await page.waitForTimeout(100)
  }
  await page.waitForSelector(SHOWN)
  check('a bar shows on a scroll', true)
  const color = await page.locator(`${SHOWN} > *`).first().evaluate((el) => {
    const probe = document.body.appendChild(document.createElement('i'))
    probe.style.color = 'var(--scrollbar)'
    const theme = getComputedStyle(probe).color
    probe.remove()
    return [getComputedStyle(el).backgroundColor, theme]
  })
  check('it has the theme’s color', color[0] === color[1], color.join(' vs '))
  await page.waitForSelector('.overlay-scrollbar', { state: 'detached', timeout: 4000 })
  check('it goes after the scroll', true)

  await page.mouse.move(area.x + area.width - 5, area.y + 40)
  await page.waitForSelector(SHOWN)
  const thumb = await page.locator(`${SHOWN} > *`).first().boundingBox()
  const before = await box.evaluate((el) => el.scrollTop)
  // What panels listen with to close on a press outside them.
  await page.evaluate(() => {
    window.__pressed = []
    for (const type of ['pointerdown', 'mousedown', 'click']) window.addEventListener(type, () => window.__pressed.push(type), true)
  })
  await page.mouse.move(thumb.x + thumb.width / 2, thumb.y + 20)
  await page.mouse.down()
  await page.mouse.move(thumb.x - 200, thumb.y + 60, { steps: 4 })
  const after = await box.evaluate((el) => el.scrollTop)
  check('it shows at the edge, and dragging it scrolls', after > before + 40, `${before} to ${after}`)
  await page.mouse.up()
  const pressed = await page.evaluate(() => window.__pressed)
  check('a press on it isn’t a press outside a panel', pressed.length === 0, pressed.join(' '))

  // A box that reaches past the one around it: its bar stops where it's cut off.
  await page.evaluate(() => {
    const outer = document.createElement('div')
    outer.id = 'outer'
    outer.style.cssText = 'position: fixed; left: 300px; top: 200px; width: 300px; height: 200px; overflow: auto; z-index: 99'
    outer.innerHTML = '<div style="height: 300px; overflow: auto"><div style="height: 900px"></div></div><div style="height: 300px"></div>'
    document.body.append(outer)
    outer.scrollTop = 50
    outer.firstElementChild.scrollTop = 50
  })
  await page.waitForTimeout(200)
  const cut = await page.evaluate(() => [...document.querySelectorAll('.overlay-scrollbar-y[data-shown]')].map((el) => el.style.clipPath).filter(Boolean))
  check('an inner box’s bar stops at the outer box', cut.length === 1 && cut[0] === 'inset(46px 0px)', cut.join(' '))
  // Two lines high, with a corner to resize it by: there's still room to drag.
  await page.evaluate(() => {
    const area = document.createElement('textarea')
    area.id = 'short'
    area.style.cssText = 'position: fixed; left: 700px; top: 200px; width: 200px; height: 52px; border: 1px solid; resize: vertical; z-index: 99'
    area.value = 'line\n'.repeat(12)
    document.body.append(area)
    area.scrollTop = 1
  })
  const short = page.locator('#short')
  const shortBar = page.locator(`${SHOWN} > *`).last()
  await page.waitForTimeout(200)
  const small = await shortBar.boundingBox()
  await page.mouse.move(small.x + small.width / 2, small.y + 4)
  await page.mouse.down()
  await page.mouse.move(small.x + small.width / 2, small.y + 24, { steps: 4 })
  await page.mouse.up()
  const dragged = await short.evaluate((el) => el.scrollTop)
  check('a short text box’s bar drags', dragged > 40, String(dragged))
  await page.emulateMedia({ media: 'print' })
  check('no bar prints', !(await page.locator(SHOWN).first().isVisible()))
  await page.emulateMedia({ media: 'screen' })
  await page.evaluate(() => document.querySelectorAll('#outer, #short').forEach((el) => el.remove()))
  await page.waitForFunction((n) => document.querySelectorAll('.overlay-scrollbar-y').length <= n, 1)
  await page.mouse.move(area.x + area.width - 6, area.y + 60)
  await page.waitForSelector(SHOWN)

  // The pointer rests on the bar while the tab changes without it, as ⌃⇥ does.
  const again = await page.locator(`${SHOWN} > *`).first().boundingBox()
  await page.mouse.move(again.x + again.width / 2, again.y + 20)
  await page.waitForTimeout(1500)
  check('it stays while the pointer is on it', (await bars()) > 0)
  const x = await page.locator(SHOWN).first().evaluate((el) => el.getBoundingClientRect().x)
  await open(sheet)
  await page.waitForFunction((x) => ![...document.querySelectorAll('.overlay-scrollbar-y')].some((el) => Math.abs(el.getBoundingClientRect().x - x) < 0.5), x, { timeout: 5000 }).then(
    () => check('it goes with its tab', true),
    () => check('it goes with its tab', false),
  )
} finally {
  await done(browser, logs)
}
