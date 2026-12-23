// Saving changes to a PDF with a certificate signature: autosave holds back, Save asks once, and
// the answer can be a copy, which leaves the signed file alone. An unchanged file saves without a
// question, and an edit made while it's being written is asked about later. No copy replaces the signed file.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, check, done, signedPdf, TMP } from './harness.mjs'

mkdirSync(TMP, { recursive: true })
const SIGNED = join(TMP, 'signed.pdf')
const BROKEN = join(TMP, 'signed-before.pdf')
writeFileSync(SIGNED, signedPdf(true), 'latin1')
writeFileSync(BROKEN, signedPdf(false), 'latin1')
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
  await save()
  await page.waitForTimeout(500)
  check('saving an unchanged signed PDF asks nothing', (await intact()) && (await dialog.count()) === 0)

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

  await savePath(SIGNED)
  await save()
  await dialog.waitFor({ timeout: 10000 })
  await press('Save a copy…')
  await page.waitForFunction(() => window.__fake.saveDialogs.length === 1)
  await dialog.waitFor({ timeout: 10000 })
  check('a copy over the signed file itself asks again', (await intact()) && (await dialog.innerText()).includes('invalid'))
  await press('Cancel')

  // Another app changed the signed file since it was opened, and the copy is picked through a link to it.
  const changed = signedPdf(true) + '% changed by another app\n'
  const LINK = join(TMP, 'link to signed.pdf')
  await page.evaluate(([link, target, text]) => {
    window.__fake.links.set(link, target)
    window.__fake.files.set(target, Object.assign(Uint8Array.from(text, (c) => c.charCodeAt(0)), { mtime: ++window.__fake.clock }))
  }, [LINK, SIGNED, changed])
  await savePath(LINK)
  await save()
  await dialog.waitFor({ timeout: 10000 })
  await press('Save a copy…')
  await page.waitForFunction(() => window.__fake.saveDialogs.length === 2)
  await page.waitForTimeout(500)
  const linked = await page.evaluate(([p, was]) => new TextDecoder('latin1').decode(window.__fake.files.get(p)) === was, [SIGNED, changed])
  check('a copy through a link to the changed signed file asks again', linked && (await dialog.count()) === 1 && (await dialog.innerText()).includes('invalid'))
  if (await dialog.count()) await press('Cancel')
  await page.evaluate((p) => window.__fake.files.delete(p), SIGNED)
  await page.getByRole('button', { name: 'Save flattened copy…' }).first().click()
  const message = page.locator('.dialog')
  await message.waitFor({ timeout: 10000 })
  check('a flattened copy can’t replace it', (await message.innerText()).includes('can’t replace') && (await intact()))
  await message.getByRole('button', { name: 'OK', exact: true }).click()

  await savePath(COPY)
  await save()
  await dialog.waitFor({ timeout: 10000 })
  await press('Save a copy…')
  check('a copy is saved', (await clean()) && (await written(COPY)) && (await active()).path === COPY)
  check('the signed file isn’t touched', (await intact()))
  await rotate()
  check('the copy saves without asking again', (await clean()) && (await dialog.count()) === 0)

  await openPdf(SIGNED)
  await rotate()
  await save()
  await dialog.waitFor({ timeout: 10000 })
  await press('Save anyway')
  check('Save anyway saves over it', (await clean()) && !(await intact()))
  await rotate()
  check('and doesn’t ask again', (await clean()) && (await dialog.count()) === 0)

  await openPdf(BROKEN)
  await rotate()
  check('a signature that was already broken doesn’t matter', (await clean()) && (await dialog.count()) === 0 && (await written(BROKEN)))
} finally {
  await done(browser, logs)
}
