// Limits of PDF form fields: a list that takes several answers lets each one be picked and unpicked,
// and a text field with a longest length stops there while you type.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, done, TMP } from './harness.mjs'

function buildPdf() {
  const da = '/DA (/F1 10 Tf 0 g)'
  const widget = (y, h, body) => `<< /Type /Annot /Subtype /Widget /F 4 ${da} /Rect [72 ${y} 272 ${y + h}] /P 3 0 R ${body} >>`
  const objects = [
    `<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 5 0 R 6 0 R] ${da} /DR << /Font << /F1 7 0 R >> >> >> >>`,
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R 5 0 R 6 0 R] >>',
    widget(600, 80, '/FT /Ch /Ff 2097152 /T (Several) /Opt [(Art) (Math) (Music)] /V [(Art) (Music)] /I [0 2]'),
    widget(500, 60, '/FT /Ch /T (One) /Opt [(Red) (Blue)] /V (Red) /I [0]'),
    widget(400, 20, '/FT /Tx /T (Code) /MaxLen 2'),
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
  ]
  let out = '%PDF-1.7\n'
  const offsets = objects.map((o, i) => {
    const at = out.length
    out += `${i + 1} 0 obj\n${o}\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 8\n0000000000 65535 f \n${offsets.map((v) => `${String(v).padStart(10, '0')} 00000 n \n`).join('')}trailer\n<< /Size 8 /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return out
}

mkdirSync(TMP, { recursive: true })
const FILE = join(TMP, 'form-limits.pdf')
writeFileSync(FILE, buildPdf(), 'latin1')
const { browser, page, logs } = await launch({ viewport: { width: 1200, height: 900 } })

const field = (name) => page.locator(`.view[data-active="true"] .form-field[aria-label="${name}"]`)
/** What the engine has selected in a list, once it's `want`. */
const picked = async (name, want, why) => {
  let now
  for (let tries = 0; tries < 50; tries++) {
    now = await page.evaluate(async (name) => {
      const engine = [...window.__pdfEngines].at(-1)
      const [{ key }] = await engine.call('rotate', [[], 0])
      return (await engine.call('annotations', [key])).find((a) => a.field?.name === name).field.options.filter((o) => o.selected).map((o) => o.label)
    }, name)
    if (JSON.stringify(now) === JSON.stringify(want)) return
    await page.waitForTimeout(100)
  }
  assert.deepEqual(now, want, why)
}
/** Pick an option by its name, whether it has a check mark or not, once the field shows it as `on`. */
const pick = async (name, label, on) => {
  await field(name).locator('option', { hasText: on ? `✓ ${label}` : new RegExp(`^${label}$`) }).waitFor({ state: 'attached', timeout: 10_000 })
  await field(name).selectOption({ label: on ? `✓ ${label}` : label })
}

try {
  await start(page)
  await open(page, FILE)
  await field('Several').waitFor({ timeout: 20_000 })

  await pick('Several', 'Music', true)
  await picked('Several', ['Art'], 'unpicking one of two')
  await pick('Several', 'Math', false)
  await picked('Several', ['Art', 'Math'], 'picking another keeps the first')
  await pick('Several', 'Art', true)
  await pick('Several', 'Math', true)
  await picked('Several', [], 'unpicking all of them')
  await pick('Several', 'Music', false)
  await picked('Several', ['Music'], 'picking again')
  await field('One').selectOption({ label: 'Blue' })
  await picked('One', ['Blue'], 'a list with one answer swaps it')
  console.log('PASS: options can be picked and unpicked')

  await field('Code').click()
  await page.keyboard.type('ABCDEF')
  assert.equal(await field('Code').inputValue(), 'AB', 'typing must stop at the field’s longest length')
  await page.keyboard.press('Enter')
  console.log('PASS: a text field stops at its longest length')
} finally {
  await done(browser, logs)
}
