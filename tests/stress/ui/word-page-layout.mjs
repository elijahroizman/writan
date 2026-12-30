// Section breaks, a section's paper and columns, headers for first and even pages, and watermarks in a Word document,
// from the inspector and the keyboard, in the saved file and once it's opened again. SHOTS=dir saves screenshots.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { BASE, check as report, done, inspectorTab, launch, open, TMP } from './harness.mjs'

const check = (name, ok, detail) => report(name, ok, ok ? '' : JSON.stringify(detail))
const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ timezoneId: 'America/New_York', locale: 'en-US' })
const run = (cmd) => page.evaluate((c) => window.__docxEditor.run(c), cmd)
const shot = (name) => shots && page.screenshot({ path: join(shots, `${name}.png`) })
const section = (title) => page.locator('section.section:visible', { has: page.locator('.section-title', { hasText: title }) })
const paper = section(/^Page$/)
const setup = () => page.evaluate(() => JSON.parse(window.__docxEditor.doc.pageSetup()))
/** Waits for the page setup to have what `want` has, as what sets it may be loading. */
const until = (want) =>
  page.waitForFunction((want) => {
    const now = JSON.parse(window.__docxEditor.doc.pageSetup())
    return Object.entries(want).every(([k, v]) => JSON.stringify(now[k]) === JSON.stringify(v))
  }, want, { timeout: 10000 })
const caret = (block, offset = 0) => run({ cmd: 'select', anchor: [[block], offset], focus: [[block], offset] })
const zip = async () =>
  JSZip.loadAsync(
    Buffer.from(
      await page.evaluate(async () => {
        const s = window.__workspace.useWorkspace.getState()
        return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
      }),
    ),
  )
const xml = async (name = 'word/document.xml') => (await zip()).file(name).async('string')
const sizes = () => page.evaluate(() => window.__docxEditor.sizes.map(([w, h]) => (w > h ? 'landscape' : 'portrait')))
const pages = () => page.evaluate(() => window.__docxEditor.state.page.total)
const pick = async (name) => {
  await inspectorTab(page, 'Edit')
  await page.getByRole('button', { name: 'Section break', exact: true }).click()
  await page.getByRole('menuitem', { name, exact: true }).click()
  await inspectorTab(page, 'Document')
}
const field = async (name, value, nth = 0) => {
  const f = paper.getByLabel(name, { exact: true }).nth(nth)
  await f.fill(String(value))
  await f.press('Enter')
}
const headers = async () => page.evaluate((n) => Array.from({ length: n }, (_, i) => window.__docxEditor.doc.headerFooterText(i, 'header') ?? null), await pages())

try {
  await page.goto(BASE)
  await page.waitForSelector('.home', { timeout: 30000 })
  await page.getByRole('button', { name: 'New document', exact: true }).first().click()
  await page.waitForFunction(() => window.__docxEditor?.sizes.length)
  await page.locator('.docx-page').first().click({ position: { x: 300, y: 200 } })
  const words = 'The harbor is quiet in the morning, and the boats come back one after another with the night’s catch.'
  for (let i = 0; i < 4; i++) {
    if (i) await page.keyboard.press('Enter')
    await page.keyboard.type(`Day ${i + 1}. ${words}`)
  }

  // A section of its own, and what's particular to it.
  await caret(1)
  await pick('New page')
  await until({ sections: 2, section: 1 })
  check('a section break starts a page', (await pages()) === 2, await pages())
  check('the inspector says which section it is', /Section 2 of 2/.test(await paper.innerText()), await paper.innerText())
  await paper.getByText('Landscape').click()
  await until({ orientation: 'landscape' })
  check('only that section turns', (await sizes()).join() === 'portrait,landscape', await sizes())
  await page.keyboard.press('ControlOrMeta+z')
  await until({ orientation: 'portrait' })

  // Columns, alike and not, and a break between them.
  await field('Columns', 2)
  await until({ columns: { count: 2, spaceTwips: 720, line: false, widthsTwips: [] } }).catch(() => {})
  check('the section has two columns', (await setup()).columns.count === 2, await setup())
  await paper.getByLabel('Line between columns').check()
  await page.waitForFunction(() => JSON.parse(window.__docxEditor.doc.pageSetup()).columns.line)
  await paper.getByLabel('Equal column width').uncheck()
  await page.waitForFunction(() => JSON.parse(window.__docxEditor.doc.pageSetup()).columns.widthsTwips.length === 2)
  const room = (await setup()).columns.widthsTwips.flat().reduce((a, b) => a + b)
  await field('Width 1', 2)
  await page.waitForFunction(() => JSON.parse(window.__docxEditor.doc.pageSetup()).columns.widthsTwips[0]?.[0] === 2880)
  const own = (await setup()).columns.widthsTwips
  check('the other column gives what one gets', own.flat().reduce((a, b) => a + b) === room, own)
  await caret(2)
  await page.keyboard.press('ControlOrMeta+Shift+Enter')
  await shot('columns')
  const body = await xml()
  check('the file has the columns as Word writes them', /<w:cols [^>]*w:num="2"[^>]*>\s*<w:col w:w="2880" w:space="\d+"\/><w:col w:w="\d+"\/>/.test(body) && /w:sep="1"/.test(body) && /w:equalWidth="0"/.test(body), body.match(/<w:cols.*?<\/w:cols>/g))
  check('and the column break', /<w:br w:type="column"\/>/.test(body), body)

  // Selected text gets a section of its own.
  await run({ cmd: 'select', anchor: [[3], 0], focus: [[3], 20] })
  await paper.getByLabel('Apply to').selectOption('text')
  await paper.getByText('Landscape').click()
  await until({ sections: 3, orientation: 'landscape' })
  check('selected text goes on a page of its own', (await sizes()).join() === 'portrait,portrait,landscape', await sizes())
  await caret(3)
  await page.keyboard.press('Backspace')
  await until({ sections: 2 })
  check('Backspace at its start takes the break out', (await pages()) >= 2, await pages())
  await page.keyboard.press('ControlOrMeta+z')
  await until({ sections: 3 })

  // Headers of their own.
  await caret(0)
  await page.getByRole('button', { name: 'Header', exact: true }).click()
  await page.keyboard.type('Every page')
  const header = (title) => section(title)
  await header(/^Header$/).getByLabel('Different first page').check()
  await until({ firstPage: true })
  await page.keyboard.type('Cover')
  check('the inspector says it’s the first page’s', (await header(/^First page header$/).count()) === 1, await page.locator('.section-title:visible').allInnerTexts())
  await page.keyboard.press('Escape')
  check('the first page has its own header', JSON.stringify(await headers()) === JSON.stringify(['Cover', 'Every page', 'Every page']), await headers())
  await page.evaluate(() => window.__docxEditor.run({ cmd: 'editHeaderFooter', page: 2, which: 'header' }))
  await header(/^Header$/).getByLabel('Same as previous section').uncheck()
  await until({ header: { pages: 'default', linked: false } })
  await page.keyboard.type('My ')
  await shot('header')
  await page.keyboard.press('Escape')
  const now = await headers()
  check('a section can stop following the one before', now[1] === 'Every page' && /My /.test(now[2]), now)
  await page.evaluate(() => window.__docxEditor.run({ cmd: 'editHeaderFooter', page: 1, which: 'header' }))
  await page.getByLabel('Different odd and even pages').check()
  await until({ evenPages: true })
  await page.keyboard.type('Even')
  await page.keyboard.press('Escape')
  check('even pages have their own', (await headers())[1] === 'Even', await headers())
  check('the setting is in the file', /<w:evenAndOddHeaders\/>/.test(await xml('word/settings.xml')), '')

  // A watermark.
  await inspectorTab(page, 'Document')
  await paper.getByRole('button', { name: 'Watermark' }).click()
  const dialog = page.getByRole('dialog', { name: 'Watermark' })
  await dialog.getByRole('combobox', { name: 'Words' }).selectOption('DRAFT')
  await shot('watermark-dialog')
  await dialog.getByRole('button', { name: 'Add', exact: true }).click()
  await page.waitForFunction(() => window.__docxEditor.doc.watermark())
  await page.waitForTimeout(100)
  await shot('watermark')
  const parts = async () => {
    const z = await zip()
    return Promise.all(Object.keys(z.files).filter((f) => /^word\/header[^/]*\.xml$/.test(f)).map((f) => z.file(f).async('string')))
  }
  check('every header has it', (await parts()).every((h) => /PowerPlusWaterMarkObject/.test(h) && /string="DRAFT"/.test(h)), (await parts()).map((h) => h.slice(0, 300)))
  const file = join(TMP, 'page-layout.docx')
  writeFileSync(file, await (await zip()).generateAsync({ type: 'nodebuffer' }))
  await open(page, file)
  await page.waitForFunction(() => window.__docxEditor?.sizes.length === 3)
  const again = [await setup(), await headers(), await sizes(), JSON.parse(await page.evaluate(() => (window.__docxEditor.loadCommands(), window.__docxEditor.loadCommands().then(() => window.__docxEditor.doc.watermark()))))]
  check('it opens as it was saved', again[0].sections === 3 && again[1][0] === 'Cover' && again[1][1] === 'Even' && again[2].join() === 'portrait,portrait,landscape' && again[3].text === 'DRAFT' && again[3].size === null, again)
  await inspectorTab(page, 'Document')
  await paper.getByRole('button', { name: 'Watermark' }).click()
  await dialog.getByText('Picture', { exact: true }).click()
  const png = await page.evaluate(async () => {
    const c = Object.assign(document.createElement('canvas'), { width: 300, height: 200 })
    const g = c.getContext('2d')
    g.fillStyle = '#204080'
    g.fillRect(0, 0, 300, 200)
    return c.toDataURL().split(',')[1]
  })
  const logo = join(TMP, 'logo.png')
  writeFileSync(logo, Buffer.from(png, 'base64'))
  await page.evaluate((p) => void (window.__fake.picked = p), logo)
  await dialog.getByRole('button', { name: 'Choose a picture' }).click()
  await dialog.getByRole('button', { name: 'logo.png' }).waitFor()
  await dialog.getByRole('button', { name: 'Save', exact: true }).click()
  await page.waitForFunction(() => JSON.parse(window.__docxEditor.doc.watermark() ?? '{}').picture)
  check('a picture takes its place, washed out', (await parts()).every((h) => /WordPictureWatermark/.test(h) && /gain="19661f"/.test(h) && !/PowerPlus/.test(h)), '')
  // Drawn as pale as Word shows it: 0.3 of the color and the rest white.
  await page.waitForFunction(() => document.querySelector('.docx-page image, .docx-page img'), null, { timeout: 10000 })
  await page.waitForTimeout(300)
  await shot('picture')
  await inspectorTab(page, 'Document')
  await paper.getByRole('button', { name: 'Watermark' }).click()
  await dialog.getByRole('button', { name: 'Remove' }).click()
  await page.waitForFunction(() => !window.__docxEditor.doc.watermark())
  check('it can be taken out', (await parts()).every((h) => !/<w:pict/.test(h)), '')

  // Tracked, a break and a section's settings are changes to accept or reject.
  await page.evaluate(() => window.__docxEditor.setTracking(true, 'Ada'))
  await caret(0, 10)
  await pick('Same page')
  await until({ sections: 4 })
  await field('Columns', 3)
  await page.waitForFunction(() => JSON.parse(window.__docxEditor.doc.pageSetup()).columns.count === 3)
  await inspectorTab(page, 'Edit')
  check('they’re listed', (await page.locator('.revision-list li').count()) === 2, await page.locator('.revision-list li').allInnerTexts())
  await page.evaluate(() => window.__docxEditor.resolveRevisions(false))
  await caret(0)
  check('rejecting them brings back what was', (await setup()).sections === 3 && (await setup()).columns.count === 1, await setup())
  check('nothing went wrong on the page', logs.filter((l) => /error/i.test(l)).length === 0, logs)
} catch (e) {
  await shot('failed')
  check('ran to the end', false, String(e.stack ?? e).slice(0, 800))
}
await done(browser, logs)
