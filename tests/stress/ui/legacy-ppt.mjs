// Old .ppt files: they open with their design, Writan says what's left out for as long as the tab is
// the .ppt file, a save makes a new file, and one with no slides to read is refused.
import { resolve } from 'node:path'
import { launch, start, open, check, done, tabs, settled } from './harness.mjs'

const sample = (name) => resolve(import.meta.dirname, `../samples/${name}`)
const { browser, page, logs } = await launch()
await start(page)
const notice = page.locator('.view[data-active="true"] .deck-notice')

await open(page, sample('legacy-design.ppt'))
await page.locator('.sc-stage .sc-slide').first().waitFor()
check('an old .ppt file says what is left out', /old \.ppt file.*animations.*new \.pptx/s.test(await notice.textContent()))
const deck = await page.evaluate(() => {
  const e = window.__slides
  e.run({ cmd: 'setActive', index: 1 })
  return { slides: e.slides.length, hidden: e.slides.map((s) => !!s.hidden), kinds: e.elements.map((x) => x.kind), html: e.html(2) }
})
check('its slides, shapes and tables are there', deck.slides === 4 && deck.hidden[2] && deck.kinds.length >= 6 && deck.html.includes('Results by region'), JSON.stringify({ ...deck, html: '' }))

await page.evaluate(() => (window.__fake.savePath = '/out/legacy-design.pptx'))
await page.evaluate(() => window.__workspace.useWorkspace.getState().save())
const saved = await settled(() => tabs(page), (t) => t[0].path === '/out/legacy-design.pptx')
check('it saves as a new .pptx, and the note goes', saved[0].path === '/out/legacy-design.pptx' && (await notice.count()) === 0, JSON.stringify(saved))

await open(page, sample('L1-layout-check.pptx'))
await page.locator('.view[data-active="true"] .sc-stage .sc-slide').first().waitFor()
check('a .pptx has no such note', (await notice.count()) === 0)

await open(page, sample('legacy-no-slides.ppt'))
const refused = page.getByText('Couldn’t open this presentation')
await refused.waitFor()
check('a file with no slides to read is refused', await page.getByText(/may be from PowerPoint 95/).isVisible())

await done(browser, logs)
