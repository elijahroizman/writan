// Save dialogs start in the document's folder, and File › Export as PDF asks where to save instead
// of leaving an unsaved tab behind. Recent files stay for 30 days.
import { dirname, join, resolve } from 'node:path'
import { launch, start, open, check, done, tabs } from './harness.mjs'

const docx = resolve(import.meta.dirname, '../samples/L1-layout-check.docx')
const folder = dirname(docx)
// Settings from before recent files were kept for 30 days: the 3 was the default, not a choice.
const init = () => {
  if (localStorage.getItem('workspace.recents')) return
  localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, recentDays: 3 }))
  localStorage.setItem('workspace.recents', JSON.stringify([{ path: '/old/Notes.md', kind: 'md', openedAt: Date.now() - 10 * 86_400_000 }]))
}
const { browser, page, logs } = await launch({ init })
const menu = (id) => page.evaluate((id) => window.__fake.emit('menu', id), id)
const dialogs = () => page.evaluate(() => window.__fake.saveDialogs)
const savePath = (path) => page.evaluate((p) => (window.__fake.savePath = p), path)
/** Runs a menu command and returns what its save dialog suggested. */
const suggested = async (command) => {
  const before = (await dialogs()).length
  await menu(command)
  await page.waitForFunction((n) => window.__fake.saveDialogs.length > n, before, { timeout: 20000 }).catch(() => {})
  await page.waitForTimeout(500)
  return (await dialogs())[before]
}

await start(page)
check('a file opened 10 days ago is still in Recent', await page.evaluate(() => window.__workspace.useWorkspace.getState().recents.some((r) => r.path === '/old/Notes.md')))

await open(page, docx)
await page.locator('.docx-page').first().waitFor()
await page.waitForTimeout(500)

let at = await suggested('save-as')
check('Save As starts in the document’s folder', at === join(folder, 'L1-layout-check.docx'), at)

at = await suggested('export-pdf')
let open_ = await tabs(page)
check('Export as PDF asks where to save, in the document’s folder', at === join(folder, 'L1-layout-check.pdf'), at)
check('cancelling the export leaves no tab', open_.length === 1, JSON.stringify(open_))

await savePath('/exports/Report.pdf')
await menu('export-pdf')
await page.waitForFunction(() => window.__fake.files.has('/exports/Report.pdf'), null, { timeout: 20000 }).catch(() => {})
await page.waitForTimeout(500)
open_ = await tabs(page)
check('the exported PDF opens as a saved file', open_.length === 2 && open_[1].path === '/exports/Report.pdf' && !open_[1].dirty, JSON.stringify(open_))

await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), open_[0].id)
const writes = await page.evaluate(() => window.__fake.writes.length)
await menu('export-pdf')
await page.waitForFunction((n) => window.__fake.writes.length > n, writes, { timeout: 20000 }).catch(() => {})
await page.waitForTimeout(500)
open_ = await tabs(page)
const reloaded = await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs[1].loadId)
check('exporting again to the same file shows the new PDF in the same tab', open_.length === 2 && reloaded > 0, `${reloaded} ${JSON.stringify(open_)}`)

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

// A copy opened in a tab has no file yet: its dialog starts beside the document it came from.
await savePath(null)
await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), open_[0].id)
await menu('convert-file')
await page.getByText('Pages to print or send').waitFor()
await page.keyboard.press('1')
await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.length === 3, null, { timeout: 20000 }).catch(() => {})
await page.waitForTimeout(1500)
at = await suggested('save')
check('a converted copy saves beside its document', at === join(folder, 'L1-layout-check.pdf'), at)

await done(browser, logs)
