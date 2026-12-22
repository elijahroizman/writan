// A PDF form field takes what's typed when it loses the keyboard. Closing the tab, or quitting,
// from the keyboard while it still has it must ask about that answer, not drop it.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, check, done, tabs, TMP } from './harness.mjs'

const objects = [
  '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] /DA (/Helv 10 Tf 0 g) >> >>',
  '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R] >>',
  '<< /Type /Annot /Subtype /Widget /FT /Tx /T (Name) /Rect [72 700 272 720] /P 3 0 R /F 4 >>',
]
let pdf = '%PDF-1.7\n'
const offsets = objects.map((o, i) => {
  const at = pdf.length
  pdf += `${i + 1} 0 obj\n${o}\nendobj\n`
  return at
})
const xref = pdf.length
pdf += `xref\n0 5\n0000000000 65535 f \n${offsets.map((v) => `${String(v).padStart(10, '0')} 00000 n \n`).join('')}trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
mkdirSync(TMP, { recursive: true })
const FILE = join(TMP, 'close-focused-field.pdf')
writeFileSync(FILE, pdf, 'latin1')

const init = () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 1, kinds: {} } }))
const { browser, page, logs } = await launch({ init, viewport: { width: 1200, height: 900 } })
const dialog = page.getByRole('alertdialog')
const asked = () => dialog.waitFor({ timeout: 5000 }).then(() => true, () => false)
const answer = (name) => dialog.getByRole('button', { name, exact: true }).click()
const type = async (text) => {
  const field = page.locator('.view[data-active="true"] .form-field[aria-label="Name"]')
  await field.waitFor({ timeout: 20_000 })
  await field.click()
  await page.keyboard.type(text)
}

try {
  await start(page)
  await open(page, FILE)

  await type('Zq7')
  await page.evaluate(() => window.__fake.emit('menu', 'quit'))
  check('quitting asks about the answer', await asked())
  if (await dialog.count()) await answer('Cancel')

  await type('Zq8')
  await page.evaluate(() => window.__fake.emit('menu', 'close-tab'))
  check('so does closing the tab', await asked())
  if (await dialog.count()) await answer('Save')
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.length === 0, null, { timeout: 10_000 }).catch(() => {})
  const saved = await page.evaluate((p) => new TextDecoder('latin1').decode(window.__fake.files.get(p) ?? new Uint8Array()), FILE)
  check('Save saves it and closes the tab', (await tabs(page)).length === 0 && saved.includes('Zq8'))
} finally {
  await done(browser, logs)
}
