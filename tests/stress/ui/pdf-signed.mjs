// Saving changes to a PDF with a certificate signature: autosave holds back, Save asks once, and
// the answer can be a copy, which leaves the signed file alone. An unchanged file saves without a question.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, check, done, TMP } from './harness.mjs'

/** One page with a signature whose byte range fits (its contents are made up), or doesn't. */
function buildPdf(fits) {
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] /SigFlags 3 >> >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R] >>',
    '<< /Type /Annot /Subtype /Widget /FT /Sig /T (Sig) /V 5 0 R /Rect [0 0 0 0] /P 3 0 R /F 132 >>',
    `<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /adbe.pkcs7.detached /ByteRange [0 1000 2000 3000] /Contents <${'ab'.repeat(40)}> >>`,
  ]
  let out = '%PDF-1.7\n'
  const offsets = objects.map((o, i) => {
    const at = out.length
    out += `${i + 1} 0 obj\n${o}\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 6\n0000000000 65535 f \n${offsets.map((v) => `${String(v).padStart(10, '0')} 00000 n \n`).join('')}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  const before = out.indexOf('/Contents <') + '/Contents '.length + (fits ? 0 : 3)
  const after = out.indexOf('>', before) + 1
  // The numbers keep their width, so filling them in moves nothing.
  const pad = (n) => String(n).padStart(4, '0')
  return out.replace('1000 2000 3000', `${pad(before)} ${pad(after)} ${pad(out.length - after)}`)
}

mkdirSync(TMP, { recursive: true })
const SIGNED = join(TMP, 'signed.pdf')
const BROKEN = join(TMP, 'signed-before.pdf')
writeFileSync(SIGNED, buildPdf(true), 'latin1')
writeFileSync(BROKEN, buildPdf(false), 'latin1')
const COPY = join(TMP, 'signed (edited).pdf')

const init = () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: true, delay: 1, kinds: {} } }))
const { browser, page, logs } = await launch({ init, viewport: { width: 1200, height: 900 } })
const save = () => page.evaluate(() => void window.__workspace.useWorkspace.getState().save(window.__workspace.useWorkspace.getState().activeId))
const dialog = page.getByRole('alertdialog')
const press = (name) => dialog.getByRole('button', { name, exact: true }).click()
const written = (path) => page.evaluate((p) => window.__fake.files.has(p), path)
/** Whether the signed file still has its own bytes. */
const intact = () => page.evaluate(([p, was]) => !window.__fake.files.has(p) || new TextDecoder('latin1').decode(window.__fake.files.get(p)) === was, [SIGNED, buildPdf(true)])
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

  await rotate()
  await page.waitForTimeout(2500)
  check('autosave holds back', (await intact()) && (await active()).dirty && (await dialog.count()) === 0)

  await save()
  await dialog.waitFor({ timeout: 10000 })
  if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT })
  await press('Cancel')
  await page.waitForTimeout(300)
  check('Cancel saves nothing', (await intact()) && (await active()).dirty)

  await page.evaluate((p) => (window.__fake.savePath = p), COPY)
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
