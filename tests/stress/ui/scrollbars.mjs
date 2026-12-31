// Writan's own scrollbars (src/lib/scrollbars.ts), on a Mac too: the web view's never show, and a
// bar shows on a scroll or at the edge, drags, fades, and goes when its tab or box does.
import { fileURLToPath } from 'node:url'
import { launch, start, check, done } from './harness.mjs'

const LONG = Array.from({ length: 80 }, (_, i) => `## Section ${i}\n\nA paragraph that takes up some room.\n`).join('\n')
const init = (text) => {
  if (/Linux/.test(navigator.platform)) Object.defineProperty(navigator, 'platform', { get: () => 'MacIntel' })
  window.__longText = text
}
// `scrollbars` turns on the browser's classic ones, which take room, as on a Mac with a mouse.
const { browser, page, logs } = await launch({ init, initArg: LONG, scrollbars: true })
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
  await page.mouse.wheel(0, 60)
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
  await page.mouse.move(thumb.x + thumb.width / 2, thumb.y + 20)
  await page.mouse.down()
  await page.mouse.move(thumb.x - 200, thumb.y + 60, { steps: 4 })
  const after = await box.evaluate((el) => el.scrollTop)
  check('it shows at the edge, and dragging it scrolls', after > before + 40, `${before} to ${after}`)
  await page.mouse.up()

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
