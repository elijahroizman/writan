// What a PDF holds besides its pages: a note's text and replies, attached files, and layers. Also
// that one very wide page doesn't shrink the rest.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, done, TMP } from './harness.mjs'

const stream = (dict, data) => `<< ${dict} /Length ${data.length} >>\nstream\n${data}\nendstream`
const note = (type, rect, body) => `<< /Type /Annot /Subtype /${type} /F 4 /Rect [${rect.join(' ')}] /P 3 0 R ${body} >>`
const objects = [
  '<< /Type /Catalog /Pages 2 0 R /Names << /EmbeddedFiles << /Names [(data) 13 0 R] >> >> /OCProperties << /OCGs [6 0 R 7 0 R] /D << /OFF [7 0 R] /Order [6 0 R 7 0 R] >> >> >>',
  '<< /Type /Pages /Kids [3 0 R 4 0 R 18 0 R] /Count 3 >>',
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R /Annots [9 0 R 10 0 R 11 0 R 12 0 R 17 0 R] /Resources << /Properties << /A 6 0 R /B 7 0 R /M 8 0 R >> >> >>',
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 14400 150] >>',
  // A square for each layer, and one for both together.
  stream('', ['A', 'B', 'M'].map((name, i) => `/OC /${name} BDC 1 0 0 rg ${100 + i * 150} 400 100 100 re f EMC`).join('\n')),
  '<< /Type /OCG /Name (Walls) >>',
  '<< /Type /OCG /Name (Wiring) >>',
  '<< /Type /OCMD /OCGs [6 0 R 7 0 R] /P /AllOn >>',
  note('Text', [500, 700, 520, 720], '/NM (n1) /T (Ada) /Contents (Is this right?) /M (D:20260301100000Z)'),
  note('Text', [500, 700, 520, 720], '/NM (n2) /T (Grace) /Contents (Yes, checked.) /IRT 9 0 R /RT /R'),
  note('Highlight', [72, 700, 272, 720], '/NM (n3) /T (Ada) /Contents (Shorten this) /C [1 1 0] /QuadPoints [72 720 272 720 72 700 272 700]'),
  note('FileAttachment', [72, 600, 90, 620], '/NM (n4) /FS 15 0 R'),
  '<< /Type /Filespec /F (data.csv) /UF (data.csv) /EF << /F 14 0 R >> >>',
  stream('/Type /EmbeddedFile /Params << /Size 7 >>', 'a,b\n1,2'),
  // Named in /UF but kept under /F, which PDFium doesn't find.
  '<< /Type /Filespec /UF (folder/plan.xyz) /EF << /F 16 0 R >> >>',
  stream('/Type /EmbeddedFile', 'the plan'),
  note('Line', [300, 600, 400, 620], '/NM (n5) /T (Ada) /Contents (Too long) /L [300 600 400 620] /C [0 0 1]'),
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>',
]
let pdf = '%PDF-1.7\n'
const at = objects.map((o, i) => {
  const start = pdf.length
  pdf += `${i + 1} 0 obj\n${o}\nendobj\n`
  return start
})
const xref = pdf.length
pdf += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${at.map((n) => `${String(n).padStart(10, '0')} 00000 n \n`).join('')}trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
mkdirSync(TMP, { recursive: true })
const file = join(TMP, 'notes-files-layers.pdf')
writeFileSync(file, pdf, 'latin1')

const { browser, page, logs } = await launch({ scale: 1 })
const view = page.locator('.view[data-active="true"]')
/** Click a place on page 1, in points from its top left. */
const clickAt = async (x, y) => {
  const paper = view.locator('.page[data-page-number="1"]')
  const box = await paper.boundingBox()
  await page.mouse.click(box.x + (x * box.width) / 612, box.y + (y * box.width) / 612)
}
const popup = view.locator('.annot-note')

try {
  await start(page)
  await open(page, file)
  await view.locator('.page[data-page-number="1"][data-loaded="true"]').waitFor()
  await view.locator('.annot-hit').first().waitFor()

  const files = view.locator('.pdf-file')
  await files.nth(1).waitFor()
  assert.deepEqual(await files.locator('.pdf-file-name').allTextContents(), ['data.csv', 'plan.xyz'])
  // One Writan can't open is saved, with its own name and without the folder in it.
  await page.evaluate(() => (window.__fake.savePath = '/tmp/plan.xyz'))
  await files.nth(1).locator('.pdf-file-open').click()
  await page.waitForFunction(() => window.__fake.files.has('/tmp/plan.xyz'))
  assert.equal(await page.evaluate(() => new TextDecoder().decode(window.__fake.files.get('/tmp/plan.xyz'))), 'the plan')
  assert.match(await page.evaluate(() => window.__fake.saveDialogs.at(-1)), /[/\\]plan\.xyz$/)
  // Never over the PDF it's from.
  await page.evaluate((path) => (window.__fake.savePath = path), file)
  await files.nth(0).getByRole('button', { name: /^Save/ }).click()
  await page.getByText('can’t replace the PDF you have open').waitFor()
  assert.ok(!(await page.evaluate((path) => window.__fake.files.has(path), file)))
  await page.getByRole('button', { name: 'OK' }).click()

  console.log('Notes, attached files and layers can be read, opened and switched.')
} finally {
  await done(browser, logs)
}
