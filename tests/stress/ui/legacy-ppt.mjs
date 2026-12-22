// Old .ppt files: Writan says that it doesn't read their design, for as long as the tab is the .ppt
// file, and refuses one it finds no slides in instead of showing an empty deck.
import { resolve } from 'node:path'
import { launch, start, open, check, done, tabs, settled } from './harness.mjs'

const sample = (name) => resolve(import.meta.dirname, `../samples/${name}`)
const { browser, page, logs } = await launch()
await start(page)
const notice = page.locator('.view[data-active="true"] .deck-notice')

await open(page, sample('legacy.ppt'))
await page.locator('.sc-stage .sc-slide').first().waitFor()
check('an old .ppt file says what is missing', /doesn’t look here as it does in PowerPoint/.test(await notice.textContent()))

await page.evaluate(() => (window.__fake.savePath = '/out/legacy.pptx'))
await page.evaluate(() => window.__workspace.useWorkspace.getState().save())
const saved = await settled(() => tabs(page), (t) => t[0].path === '/out/legacy.pptx')
check('it saves as a new .pptx, and the note goes', saved[0].path === '/out/legacy.pptx' && (await notice.count()) === 0, JSON.stringify(saved))

await open(page, sample('L1-layout-check.pptx'))
await page.locator('.view[data-active="true"] .sc-stage .sc-slide').first().waitFor()
check('a .pptx has no such note', (await notice.count()) === 0)

await open(page, sample('legacy-no-slides.ppt'))
const refused = page.getByText('Couldn’t open this presentation')
await refused.waitFor()
check('a file with no slides to read is refused', await page.getByText(/may be from PowerPoint 95/).isVisible())

await done(browser, logs)
