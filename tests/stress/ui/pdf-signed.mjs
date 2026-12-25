// Saving changes to a PDF with a certificate signature: autosave holds back, Save asks once, and
// the answer can be a copy, which leaves the signed file alone. An unchanged file saves without a
// question, and an edit made while it's being written is asked about later. No copy replaces the signed file.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, check, done, signedPdf, TMP } from './harness.mjs'

mkdirSync(TMP, { recursive: true })
const SIGNED = join(TMP, 'signed.pdf')
writeFileSync(SIGNED, signedPdf(true), 'latin1')
const COPY = join(TMP, 'signed (edited).pdf')

const init = () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: true, delay: 1, kinds: {} } }))
const { browser, page, logs } = await launch({ init, viewport: { width: 1200, height: 900 } })
const save = () => page.evaluate(() => void window.__workspace.useWorkspace.getState().save(window.__workspace.useWorkspace.getState().activeId))
const savePath = (path) => page.evaluate((p) => (window.__fake.savePath = p), path)
const dialog = page.getByRole('alertdialog')
const press = (name) => dialog.getByRole('button', { name, exact: true }).click()
const written = (path) => page.evaluate((p) => window.__fake.files.has(p), path)
/** Whether the signed file still has its own bytes. */
const intact = () => page.evaluate(([p, was]) => !window.__fake.files.has(p) || new TextDecoder('latin1').decode(window.__fake.files.get(p)) === was, [SIGNED, signedPdf(true)])
const active = () => page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.id === window.__workspace.useWorkspace.getState().activeId))
const clean = () => page.waitForFunction(() => !window.__workspace.useWorkspace.getState().tabs.find((t) => t.id === window.__workspace.useWorkspace.getState().activeId).dirty, null, { timeout: 15000 }).then(() => true, () => false)
const rotate = async () => {
  await page.locator('.view[data-active="true"]').getByRole('button', { name: 'Rotate right', exact: true }).click()
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.id === window.__workspace.useWorkspace.getState().activeId).dirty, null, { timeout: 10000 })
}
const openPdf = async (path) => {
  await open(page, path)
  await page.waitForSelector('.view[data-active="true"] .page[data-page-number="1"] canvas', { timeout: 20000 })
}

try {
  await start(page)
  await openPdf(SIGNED)

  // An edit made while the unchanged file is being written.
  await page.evaluate(() => (window.__fake.writeDelay = 1500))
  await save()
  await page.waitForTimeout(300)
  await rotate()
  check('the edit came during the save', (await page.evaluate(() => window.__fake.writes.length)) === 1)
  await page.waitForFunction(() => window.__fake.writes.length === 2)
  await page.evaluate(() => (window.__fake.writeDelay = 0))
  await page.waitForTimeout(2500)
  const held = [await intact(), (await active()).dirty, (await dialog.count()) === 0]
  check('autosave holds back', held.every(Boolean), `file as it was, still unsaved, no question: ${held}`)

  await save()
  await dialog.waitFor({ timeout: 10000 })
  if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT })
  await press('Cancel')
  await page.waitForTimeout(300)
  check('Cancel saves nothing', (await intact()) && (await active()).dirty)



  await savePath(COPY)
  await save()
  await dialog.waitFor({ timeout: 10000 })
  await press('Save a copy…')
  check('a copy is saved', (await clean()) && (await written(COPY)) && (await active()).path === COPY)
  check('the signed file isn’t touched', (await intact()))

  await openPdf(SIGNED)
  await rotate()
  await save()
  await dialog.waitFor({ timeout: 10000 })
  await press('Save anyway')
  check('Save anyway saves over it', (await clean()) && !(await intact()))

} finally {
  await done(browser, logs)
}
