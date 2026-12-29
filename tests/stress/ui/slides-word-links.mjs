// Links on words in a slideshow, which PowerPoint makes and Writan can't: a click opens the address or goes where it
// says, the pointer shows it, and a click beside the words is any other click. Also on the second screen.
// node tests/stress/ui/slides-word-links.mjs   (ENGINE=webkit for WebKit)
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import JSZip from 'jszip'
import { check, done, launch, open, settled, start } from './harness.mjs'

const zip = await JSZip.loadAsync(readFileSync(resolve(import.meta.dirname, '../samples/S2-pptx-css-font-names.pptx')))
const slide = 'ppt/slides/slide1.xml'
const rels = 'ppt/slides/_rels/slide1.xml.rels'
const run = (text, click = '') => `<a:r><a:rPr lang="en-US" sz="3200">${click}</a:rPr><a:t>${text}</a:t></a:r>`
const words = run('See ') + run('the site', '<a:hlinkClick r:id="rId77"/>') + run(' or ') + run('go on', '<a:hlinkClick r:id="" action="ppaction://hlinkshowjump?jump=nextslide"/>')
const box = `<p:sp><p:nvSpPr><p:cNvPr id="70" name="Box"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="500000" y="5000000"/><a:ext cx="8000000" cy="800000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p>${words}</a:p></p:txBody></p:sp>`
zip.file(slide, (await zip.file(slide).async('string')).replace('</p:spTree>', `${box}</p:spTree>`))
const link = '<Relationship Id="rId77" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/site" TargetMode="External"/>'
zip.file(rels, (await zip.file(rels).async('string')).replace('</Relationships>', `${link}</Relationships>`))
const dir = resolve(import.meta.dirname, '../../../node_modules/.cache/writan-slides-word-links')
mkdirSync(dir, { recursive: true })
const file = `${dir}/links.pptx`
writeFileSync(file, await zip.generateAsync({ type: 'nodebuffer' }))

const { browser, context, page, logs } = await launch()
const opened = () => page.evaluate(() => window.__fake.opened.join())
const SITE = 'https://example.com/site'
const at = (where) => where.locator('.present [data-link]')
try {
  await start(page)
  await open(page, file)
  await page.waitForFunction(() => window.__slides)
  await page.evaluate(() => {
    window.__slides.run({ cmd: 'duplicateSlides', indexes: [0] })
    window.__slides.run({ cmd: 'duplicateSlides', indexes: [0] })
  })
  const act = (name) => page.evaluate((name) => void window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId).actions[name](), name)
  const hud = (text) => page.locator('.present-hud', { hasText: text }).waitFor()

  await act('pptx.present-start')
  await hud('1 / 3')
  const site = at(page).filter({ hasText: 'site' }).first()
  const cursor = (l) => l.evaluate((el) => getComputedStyle(document.elementFromPoint(el.getBoundingClientRect().x + 3, el.getBoundingClientRect().y + 10)).cursor)
  check('the pointer shows linked words', (await cursor(site)) === 'pointer', await cursor(site))
  await site.click()
  check('a click opens their address, and the show stays there', (await settled(opened, (o) => o === SITE)) === SITE)
  await hud('1 / 3')
  await at(page).filter({ hasText: 'on' }).first().click()
  await hud('2 / 3')
  check('a link to the next slide goes there', true)
  const b = await at(page).filter({ hasText: 'site' }).first().boundingBox()
  await page.mouse.click(b.x - 30, b.y + b.height / 2)
  await hud('3 / 3')
  check('a click on the words beside goes on, and opens nothing', (await opened()) === SITE)
  await page.keyboard.press('Escape')

  await context.unrouteAll()
  await page.evaluate(() => window.__slides.run({ cmd: 'setActive', index: 0 }))
  const window2 = context.waitForEvent('page')
  await page.getByRole('textbox', { name: 'Slide', exact: true }).focus()
  await page.keyboard.press('Alt+F5')
  const audience = await window2
  await at(audience).filter({ hasText: 'site' }).first().click()
  check('they work on the second screen', (await settled(opened, (o) => o === `${SITE},${SITE}`)) === `${SITE},${SITE}`)
} finally {
  await done(browser, logs.filter((l) => !l.startsWith('[popup] about:blank')))
}
