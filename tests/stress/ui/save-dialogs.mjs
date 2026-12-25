// File › Export as PDF asks where to save instead of leaving an unsaved tab behind.
import { resolve } from 'node:path'
import { launch, start, open, check, done, tabs } from './harness.mjs'

const docx = resolve(import.meta.dirname, '../samples/L1-layout-check.docx')

const { browser, page, logs } = await launch()
const menu = (id) => page.evaluate((id) => window.__fake.emit('menu', id), id)
const dialogs = () => page.evaluate(() => window.__fake.saveDialogs)
const savePath = (path) => page.evaluate((p) => (window.__fake.savePath = p), path)
/** Runs a menu command and waits for the save dialog it opens. */
const openSaveDialog = async (command) => {
  const before = (await dialogs()).length
  await menu(command)
  await page.waitForFunction((n) => window.__fake.saveDialogs.length > n, before, { timeout: 20000 }).catch(() => {})
  await page.waitForTimeout(500)
}

await start(page)

await open(page, docx)
await page.locator('.docx-page').first().waitFor()
await page.waitForTimeout(500)

await openSaveDialog('save-as')
await openSaveDialog('export-pdf')
let open_ = await tabs(page)
check('cancelling the export leaves no tab', open_.length === 1, JSON.stringify(open_))

await savePath('/exports/Report.pdf')
await menu('export-pdf')
await page.waitForFunction(() => window.__fake.files.has('/exports/Report.pdf'), null, { timeout: 20000 }).catch(() => {})
await page.waitForTimeout(500)
open_ = await tabs(page)
check('the exported PDF opens as a saved file', open_.length === 2 && open_[1].path === '/exports/Report.pdf' && !open_[1].dirty, JSON.stringify(open_))

// A dialog that returns a bare name hasn't asked about Report.pdf.
const activate = (i) => page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), open_[i].id)
const written = await page.evaluate(() => window.__fake.writes.length)
await activate(0)
await savePath('/exports/Report')
await menu('export-pdf')
await page.getByRole('button', { name: 'Replace', exact: true }).waitFor()
await page.getByRole('button', { name: 'Cancel', exact: true }).click()
await page.waitForTimeout(300)
check('a name typed without .pdf asks before replacing the file', (await page.evaluate(() => window.__fake.writes.length)) === written)

await savePath('/exports/Report.pdf')
await page.evaluate((id) => window.__workspace.useWorkspace.getState().markDirty(id, true), open_[1].id)
await menu('export-pdf')
await page.getByText('is open with unsaved changes').waitFor()
check('exporting over an open PDF with unsaved changes leaves it alone', (await page.evaluate(() => window.__fake.writes.length)) === written)
await page.keyboard.press('Escape')
await page.evaluate((id) => window.__workspace.useWorkspace.getState().markDirty(id, false), open_[1].id)

await done(browser, logs)
