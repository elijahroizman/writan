// Old .ppt files: they open with their design, Writan says what's left out for as long as the tab is
// the .ppt file, and a save makes a new file beside it. old-formats.mjs has the rest of how that works.
import { resolve } from 'node:path'
import { launch, start, open, check, done, tabs, settled } from './harness.mjs'

const sample = (name) => resolve(import.meta.dirname, `../samples/${name}`)
const { browser, page, logs } = await launch()
await start(page)
const notice = page.locator('.view[data-active="true"] .converted-note')

await open(page, sample('legacy-design.ppt'))
await page.locator('.sc-stage .sc-slide').first().waitFor()
const deck = await page.evaluate(() => {
  const e = window.__slides
  e.run({ cmd: 'setActive', index: 1 })
  return { slides: e.slides.length, hidden: e.slides.map((s) => !!s.hidden), kinds: e.elements.map((x) => x.kind), html: e.html(2) }
})
check('its slides, shapes and tables are there', deck.slides === 4 && deck.hidden[2] && deck.kinds.length >= 6 && deck.html.includes('Results by region'), JSON.stringify({ ...deck, html: '' }))

check('the note says what’s left out', (await notice.getAttribute('title')).includes('Animations, transitions, sounds and macros are left out'))
await page.evaluate(() => window.__workspace.useWorkspace.getState().save())
const saved = await settled(() => tabs(page), (t) => t[0].path === sample('legacy-design.pptx'))
check('it saves as a new .pptx beside it', saved[0].path === sample('legacy-design.pptx') && (await notice.innerText()).startsWith('Saved as legacy-design.pptx.'), JSON.stringify(saved))

await done(browser, logs)
