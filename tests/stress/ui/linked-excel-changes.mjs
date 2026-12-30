// Links to a workbook that changed while it was closed: a cut range says so, a renamed chart is found, links from
// older Writans work, and “Update now” says why when it can't. A link that updates by itself says why beside it.
import JSZip from 'jszip'
import { inspectorTab, launch, start, check, done, open, shot, settled } from './harness.mjs'

const { browser, page, logs } = await launch()
const shots = process.env.SHOTS
const BOOK = '/links/Book.xlsx'
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  await page.evaluate(async () => {
    const e = (window.__made = window.__sheets)
    await e.loadCommands()
    const run = (cmd) => e.run({ sheet: 0, ...cmd })
    run({ cmd: 'paste', range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: Array.from({ length: 300 }, (_, r) => (r ? `m${r}\t${r}\t${r * 2}` : 'Month\tSales\tCosts')).join('\n') })
    run({ cmd: 'addChart', range: { r0: 0, c0: 0, r1: 5, c1: 1 }, kind: 'column' })
    run({ cmd: 'addChart', range: { r0: 0, c0: 0, r1: 5, c1: 2 }, kind: 'line' })
    run({ cmd: 'setChart', index: 1, patch: { title: 'Both' } })
  })
  /** Puts the workbook as it is now where the links look for it. */
  const saveBook = () => page.evaluate((path) => void window.__fake.files.set(path, window.__made.save()), BOOK)
  const change = (cmd) => page.evaluate((cmd) => window.__made.run({ sheet: 0, ...cmd }), cmd)
  const closeActive = () => page.evaluate(() => { const w = window.__workspace.useWorkspace.getState(); return w.closeTab(w.activeId) })
  await saveBook()
  await open(page, BOOK)
  await page.waitForFunction(() => window.__sheets !== window.__made && window.__sheets?.chartsOf(0).length === 2)
  const ids = await page.evaluate(() => [window.__made, window.__sheets].map((e) => e.knownCharts(0).map((c) => c.id).join()))
  check('new charts have ids of their own, which the file keeps', ids[0] === ids[1] && new Set(ids[0].split(',')).size === 2 && ids[0].startsWith('{'), ids.join(' | '))

  await page.evaluate(() => void (window.__opened = window.__sheets))
  const view = page.locator('.view[data-active="true"]')
  const modal = page.getByRole('dialog', { name: 'Link from Excel' })
  const dialog = page.locator('.dialog')
  const section = view.locator('[data-testid="linked-excel-section"]')
  const said = async () => {
    await dialog.waitFor()
    const text = await dialog.textContent()
    await dialog.getByRole('button', { name: 'OK', exact: true }).click()
    return text
  }
  const linksOf = (app) => page.evaluate((app) => window[app].links.map(({ kind, range, cut, chartTitle, chartIndex }) => ({ kind, range, cut, chartTitle, chartIndex })), app)

  for (const [kind, app, name] of [['docx', '__docxLinks', 'Word'], ['pptx', '__slidesLinks', 'PowerPoint']]) {
    await page.evaluate((kind) => window.__workspace.useWorkspace.getState().newDocument(kind), kind)
    await page.waitForFunction((app) => !!window[app], app)
    const insert = view.locator('button[title="Link a live range or chart from an open Excel workbook"]')
    const pick = () => modal.locator('[data-testid="excel-link-workbook"]').selectOption({ label: 'Book' })
    await inspectorTab(page, 'Insert')
    await insert.click()
    await pick()
    await modal.locator('[data-testid="excel-link-range"]').fill('A1:C200')
    check(`${name}: a range that fits has no note`, !(await modal.getByRole('status').count()))
    await modal.locator('[data-testid="excel-link-range"]').fill('A1:BZ300')
    const note = await modal.getByRole('status').textContent()
    check(`${name}: the dialog says a range is cut`, note.includes('the first 200 of 300 rows and 63 of 78 columns'), note)
    if (shots) await shot(page, `${shots}/${kind}-modal.png`, modal.locator('> div'))
    await modal.locator('[data-testid="excel-link-range"]').fill('A1:C300')
    await modal.locator('[data-testid="excel-link-insert-btn"]').click()
    await modal.waitFor({ state: 'detached' })
    await inspectorTab(page, 'Insert')
    await insert.click()
    await pick()
    await modal.locator('[data-testid="excel-link-kind-chart"]').click()
    await modal.locator('input[type="checkbox"]').uncheck()
    await modal.locator('[data-testid="excel-link-insert-btn"]').click()
    await modal.waitFor({ state: 'detached' })
    check(`${name}: and so does its link, which keeps the whole range`, (await section.textContent()).includes('Shows only the first 200 of 300 rows.') && (await linksOf(app))[0].range === 'A1:C300', JSON.stringify(await linksOf(app)))

    await page.evaluate(() => window.__opened.run({ cmd: 'renameSheet', sheet: 0, name: 'Figures' }))
    const why = section.getByRole('status')
    await why.first().waitFor()
    const reasons = await why.allTextContents()
    check(`${name}: a link that can’t update by itself says why, without a dialog`, reasons.length === 1 && /“Book” has no sheet called “Sheet1” anymore/.test(reasons[0]) && !(await dialog.count()), reasons.join(' | '))
    if (shots) for (const scheme of ['light', 'dark']) {
      await page.emulateMedia({ colorScheme: scheme })
      await shot(page, `${shots}/${kind}-problem-${scheme}.png`, section)
    }
    await page.evaluate(() => window.__opened.run({ cmd: 'undo' }))
    await why.first().waitFor({ state: 'detached' })
    check(`${name}: and stops once it can`, !(await why.count()) && !(await dialog.count()))
  }

  // What an older Writan saved: no id, number or cells.
  const saved = await page.evaluate(async () => {
    const bytes = await window.__docxLinks.writeToBytes(window.__docxEditor.save())
    return btoa(bytes.reduce((s, b) => s + String.fromCharCode(b), ''))
  })
  const zip = await JSZip.loadAsync(Buffer.from(saved, 'base64'))
  const part = JSON.parse(await zip.file('writan/excel-links.json').async('string'))
  check('the file keeps what the chart is known by', part.links[1].chartId?.startsWith('{') && part.links[1].chartCells === 'Sheet1!$B$2', JSON.stringify(part.links[1]))
  for (const link of part.links) for (const key of ['chartId', 'chartNumber', 'chartCells', 'cut']) delete link[key]
  part.links[0].range = 'A1:C200'
  zip.file('writan/excel-links.json', JSON.stringify(part))
  await page.evaluate((data) => void window.__fake.files.set('/links/Old.docx', Uint8Array.from(atob(data), (c) => c.charCodeAt(0))), (await zip.generateAsync({ type: 'uint8array' }).then((b) => Buffer.from(b).toString('base64'))))

  // Close the workbook, then change it: “Sales” is renamed and moved behind another that takes its name.
  await page.evaluate((path) => { const w = window.__workspace.useWorkspace.getState(); return w.closeTab(w.tabs.find((t) => t.path === path).id) }, BOOK)
  const deck = await linksOf('__slidesLinks')
  await section.locator('button[title="Update now"]').last().click()
  await settled(() => page.evaluate(() => window.__slidesLinks.updating), (busy) => !busy)
  check('an unchanged workbook on disk updates without a word', !(await dialog.count()) && JSON.stringify(await linksOf('__slidesLinks')) === JSON.stringify(deck), JSON.stringify(await linksOf('__slidesLinks')))
  await change({ cmd: 'setChart', index: 0, patch: { title: 'Revenue' } })
  await change({ cmd: 'moveChart', index: 0, x: 700, y: 500, w: 300, h: 200 })
  await change({ cmd: 'addChart', range: { r0: 0, c0: 0, r1: 5, c1: 1 }, kind: 'pie' })
  await saveBook()
  await section.locator('button[title="Update now"]').last().click()
  const renamed = await settled(() => linksOf('__slidesLinks'), (l) => l[1].chartTitle === 'Revenue')
  check('a renamed chart is found, not one that took its name', renamed[1].chartTitle === 'Revenue' && renamed[1].chartIndex === 0 && !(await dialog.count()), JSON.stringify(renamed))

  await open(page, '/links/Old.docx')
  await page.waitForFunction(() => window.__docxLinks?.links.length === 2 && !window.__docxLinks.links[0].cut)
  await section.locator('button[title="Update now"]').first().click()
  await settled(() => page.evaluate(() => window.__docxLinks.updating), (busy) => !busy)
  check('an older link to a range updates', !(await dialog.count()))
  // The old link knows only “Sales”, which another chart is called now.
  await change({ cmd: 'deleteChart', index: 2 })
  await saveBook()
  await section.locator('button[title="Update now"]').last().click()
  const lost = await said()
  check('an older link to a renamed chart says it can’t find it', /can’t find the chart “Sales” on “Sheet1”/.test(lost), lost)
  await change({ cmd: 'setChart', index: 0, patch: { title: 'Sales' } })
  await saveBook()
  await section.locator('button[title="Update now"]').last().click()
  await settled(() => page.evaluate(() => window.__docxLinks.links[1].chartId ?? ''), (id) => id !== '')
  await change({ cmd: 'setChart', index: 0, patch: { title: 'Income' } })
  await saveBook()
  await section.locator('button[title="Update now"]').last().click()
  const followed = await settled(() => linksOf('__docxLinks'), (l) => l[1].chartTitle === 'Income')
  check('an older link that updated once follows the next rename', followed[1].chartTitle === 'Income', JSON.stringify(followed))

  await change({ cmd: 'renameSheet', sheet: 0, name: 'Figures' })
  await saveBook()
  await section.locator('button[title="Update now"]').first().click()
  if (shots) {
    await dialog.waitFor()
    await shot(page, `${shots}/no-sheet.png`)
  }
  const sheet = await said()
  check('a renamed sheet is the reason', /“Book” has no sheet called “Sheet1” anymore/.test(sheet), sheet)
  await page.evaluate((path) => void window.__fake.files.delete(path), BOOK)
  await section.locator('[data-testid="update-all-excel-links"]').click()
  const gone = await said()
  check('“Update all” gives the reason for each', (gone.match(/isn’t at \/links\/Book\.xlsx anymore/g) ?? []).length === 2, gone)
  await page.evaluate((path) => {
    const bytes = new Uint8Array(1024)
    bytes.set([0xd0, 0xcf, 0x11, 0xe0])
    window.__fake.files.set(path, bytes)
  }, BOOK)
  await section.locator('button[title="Update now"]').first().click()
  const broken = await said()
  check('a file that isn’t a workbook is the reason', /“Book” couldn’t be read:/.test(broken), broken)
  const deleted = await page.evaluate(() => {
    window.__docxEditor.updateLinkedImage = () => false
    window.__docxEditor.linkedTags = () => []
    return window.__docxLinks.links.length
  })
  await section.locator('[data-testid="update-all-excel-links"]').click()
  const missing = await said()
  check('links whose table or picture was deleted go, and it says so', deleted === 2 && /The linked table isn’t in this document/.test(missing) && /The linked picture isn’t/.test(missing) && (await linksOf('__docxLinks')).length === 0, missing)
  await closeActive()
} finally {
  await done(browser, logs)
}
