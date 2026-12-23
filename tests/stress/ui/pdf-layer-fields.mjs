// An answer redraws only its field's place on the page. A layer switched off there stays off, and one
// switched on stays on, on the page with the field typed in and on another that shows the same field.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, done, TMP } from './harness.mjs'

const stream = (data) => `<< /Length ${data.length} >>\nstream\n${data}\nendstream`
const page = (widget) => `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 300] /Contents 5 0 R /Annots [${widget} 0 R] /Resources << /Properties << /R 6 0 R /B 7 0 R >> >> >>`
const widget = (on) => `<< /Type /Annot /Subtype /Widget /Parent 8 0 R /F 4 /P ${on} 0 R /Rect [100 100 400 140] >>`
const objects = [
  '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [8 0 R] /DA (/Helv 18 Tf 0 g) /DR << /Font << /Helv 11 0 R >> >> >> /OCProperties << /OCGs [6 0 R 7 0 R] /D << /OFF [7 0 R] /Order [6 0 R 7 0 R] >> >> >>',
  '<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>',
  page(9),
  page(10),
  // Red is under the left half of the field and shows; blue is under the right half and doesn't.
  stream('/OC /R BDC 1 0 0 rg 100 100 150 40 re f EMC\n/OC /B BDC 0 0 1 rg 250 100 150 40 re f EMC'),
  '<< /Type /OCG /Name (Red) >>',
  '<< /Type /OCG /Name (Blue) >>',
  '<< /FT /Tx /T (Name) /Kids [9 0 R 10 0 R] /DA (/Helv 18 Tf 0 g) >>',
  widget(3),
  widget(4),
  '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>',
]
let pdf = '%PDF-1.7\n'
const offsets = objects.map((o, i) => {
  const at = pdf.length
  pdf += `${i + 1} 0 obj\n${o}\nendobj\n`
  return at
})
const xref = pdf.length
pdf += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('')}trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
mkdirSync(TMP, { recursive: true })
const file = join(TMP, 'layer-fields.pdf')
writeFileSync(file, pdf, 'latin1')

const { browser, page: tab, logs } = await launch({ scale: 1 })
const view = tab.locator('.view[data-active="true"]')
/** Which colors are at the field on a page: each layer's, and the answer's. */
const colors = (number) =>
  tab.evaluate((number) => {
    const c = document.querySelector(`.view[data-active="true"] .page[data-page-number="${number}"] canvas.page-base`)
    if (!c) return null
    const k = c.width / 612
    const d = c.getContext('2d').getImageData(Math.round(102 * k), Math.round(162 * k), Math.round(296 * k), Math.round(36 * k)).data
    const found = { red: 0, blue: 0, ink: 0 }
    for (let i = 0; i < d.length; i += 4) {
      if (d[i] > 200 && d[i + 1] < 60 && d[i + 2] < 60) found.red++
      else if (d[i + 2] > 200 && d[i] < 60 && d[i + 1] < 60) found.blue++
      else if (d[i] < 60 && d[i + 1] < 60 && d[i + 2] < 60) found.ink++
    }
    return { red: found.red > 100, blue: found.blue > 100, ink: found.ink }
  }, number)
/** Waits for the field on both pages to have these layers under it, and an answer or not. */
const shows = async (want, why) => {
  for (const number of [1, 2]) {
    let now
    for (let tries = 0; tries < 60; tries++) {
      now = await colors(number)
      if (now && now.red === want.red && now.blue === want.blue && now.ink > 20 === want.ink) break
      await tab.waitForTimeout(100)
    }
    assert.deepEqual(now && { red: now.red, blue: now.blue, ink: now.ink > 20 }, want, `${why}, page ${number}`)
  }
}

try {
  await start(tab)
  await open(tab, file)
  await view.locator('.page[data-page-number="2"][data-loaded="true"]').waitFor()
  await shows({ red: true, blue: false, ink: false }, 'as the file opens')

  await view.getByRole('button', { name: 'Layers' }).click()
  await view.getByRole('switch', { name: 'Show Red' }).click()
  await view.getByRole('switch', { name: 'Show Blue' }).click()
  await shows({ red: false, blue: true, ink: false }, 'with the layers switched')

  const field = view.locator('.page[data-page-number="1"] .form-field').locator('input, textarea').or(view.locator('.page[data-page-number="1"] input.form-field, .page[data-page-number="1"] textarea.form-field')).first()
  await field.fill('An answer that is long')
  await field.blur()
  await shows({ red: false, blue: true, ink: true }, 'after an answer')
  // Nothing drawn later brings them back either.
  await tab.waitForTimeout(1500)
  await shows({ red: false, blue: true, ink: true }, 'a while after an answer')
  console.log('Layers stay as they were switched where an answer is drawn.')
} finally {
  await done(browser, logs)
}
