// Damaged PDFs in the app: one cut off before its end opens with its whole pages and says so, a
// save writes the repaired file rather than the bytes it came from, and a file with no whole page
// says that instead of showing nothing.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, check, done, TMP } from './harness.mjs'

/** A PDF of `count` pages, each drawing a line of text, and where its table starts. */
function pdf(count) {
  const objects = ['<< /Type /Catalog /Pages 2 0 R >>', `<< /Type /Pages /Kids [${Array.from({ length: count }, (_, i) => `${3 + 2 * i} 0 R`).join(' ')}] /Count ${count} >>`]
  for (let i = 0; i < count; i++) {
    const text = `BT /F1 24 Tf 72 700 Td (Page ${i + 1} of a cut-off file) Tj ET`
    objects.push(`<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> /Contents ${4 + 2 * i} 0 R >>`)
    objects.push(`<< /Length ${text.length} >>\nstream\n${text}\nendstream`)
  }
  let out = '%PDF-1.7\n'
  const offsets = objects.map((o, i) => {
    const at = out.length
    out += `${i + 1} 0 obj\n${o}\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((v) => `${String(v).padStart(10, '0')} 00000 n \n`).join('')}`
  out += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return { text: out, xref }
}

mkdirSync(TMP, { recursive: true })
const whole = pdf(3)
const CUT = join(TMP, 'cut-off.pdf')
writeFileSync(CUT, whole.text.slice(0, whole.xref + 20), 'latin1')
const LOST = join(TMP, 'cut-in-a-page.pdf')
writeFileSync(LOST, whole.text.slice(0, whole.text.lastIndexOf('\nstream\n') + 20), 'latin1')
const NOTHING = join(TMP, 'cut-before-a-page.pdf')
writeFileSync(NOTHING, whole.text.slice(0, whole.text.indexOf('3 0 obj') + 30), 'latin1')

const { browser, page, logs } = await launch({ viewport: { width: 1200, height: 900 } })
const dialog = page.locator('.dialog')
const message = async () => {
  await dialog.waitFor({ timeout: 20_000 })
  const text = await dialog.innerText()
  await dialog.getByRole('button', { name: 'OK', exact: true }).click()
  return text
}
const pages = () => page.evaluate(async () => (await [...window.__pdfEngines].at(-1).call('rotate', [[], 0])).length)

try {
  await start(page)
  await open(page, CUT)
  const said = await message()
  check('a file cut off before its end says so', said.includes('cut off') && said.includes('3 pages'), said)
  check('and opens with its 3 pages', (await pages()) === 3)
  // Saving it writes the repaired file: one that ends as a PDF should, not the bytes it came from.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().save(window.__workspace.useWorkspace.getState().activeId))
  await page.waitForFunction((p) => window.__fake.files.has(p), CUT, { timeout: 20_000 })
  const saved = await page.evaluate((p) => new TextDecoder('latin1').decode(window.__fake.files.get(p)), CUT)
  check('a save writes the repaired file', /%%EOF\s*$/.test(saved) && (saved.match(/\/Type\s*\/Page\b/g) ?? []).length === 3, `${saved.length} bytes`)

  await open(page, LOST)
  const lost = await message()
  check('a page that isn’t whole is counted as lost', lost.includes('incomplete') && lost.includes('2 pages') && lost.includes('One page couldn’t be read'), lost)
  check('and the others open', (await pages()) === 2)

  await open(page, NOTHING)
  // The message, once the spinner is gone.
  const shown = await page
    .waitForFunction(() => {
      const state = document.querySelector('.view[data-active="true"] .center-state')
      return state && !state.querySelector('.spin') && state.textContent.trim() ? state.textContent : null
    }, null, { timeout: 20_000 })
    .then((h) => h.jsonValue())
  check('a file with no whole page says so', shown.includes('first whole page'), shown)
} finally {
  await done(browser, logs)
}
