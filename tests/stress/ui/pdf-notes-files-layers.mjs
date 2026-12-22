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
/** Which squares show, once they're `want`. */
const squares = async (want, why) => {
  const read = () =>
    page.evaluate(() => {
      const c = document.querySelector('.view[data-active="true"] .page[data-page-number="1"] canvas.page-base')
      const k = c.width / 612
      return [150, 300, 450].map((x) => c.getContext('2d').getImageData(Math.round(x * k), Math.round((792 - 450) * k), 1, 1).data[1] < 128)
    })
  let now
  for (let tries = 0; tries < 50; tries++) {
    now = await read()
    if (JSON.stringify(now) === JSON.stringify(want)) return
    await page.waitForTimeout(100)
  }
  assert.deepEqual(now, want, why)
}

try {
  await start(page)
  await open(page, file)
  await view.locator('.page[data-page-number="1"][data-loaded="true"]').waitFor()
  await view.locator('.annot-hit').first().waitFor()

  const width = (await view.locator('.page[data-page-number="1"]').boundingBox()).width
  assert.ok(width > 400, `the Letter page is ${width}px wide beside a page 200 inches wide`)

  // Read the wide page to its end, then go on: the next page is where it can be seen, by scrolling and by its thumbnail.
  const scroller = view.locator('.pdf-container')
  const inView = () =>
    page.waitForFunction(() => {
      const [box, window] = ['.page[data-page-number="3"]', '.pdf-container'].map((s) => document.querySelector(`.view[data-active="true"] ${s}`)?.getBoundingClientRect())
      return box && box.left >= window.left && box.right <= window.right && box.top < window.bottom - 200
    })
  const readBanner = async () => {
    await view.locator('.thumb[data-page="2"]').click()
    await scroller.evaluate((el) => (el.scrollLeft = el.scrollWidth))
  }
  await readBanner()
  await view.locator('.thumb[data-page="3"]').click()
  await inView()
  await readBanner()
  const pageBox = await scroller.boundingBox()
  await page.mouse.move(pageBox.x + 300, pageBox.y + 300)
  // While some of the wide page shows, the view stays where it was put.
  const across = () => scroller.evaluate((el) => [el.scrollLeft, document.querySelector('.view[data-active="true"] .page[data-page-number="2"]').getBoundingClientRect().bottom - el.getBoundingClientRect().top])
  const [end] = await across()
  for (let steps = 0; steps < 60; steps++) {
    await page.mouse.wheel(0, 20)
    await page.waitForTimeout(40)
    const [left, below] = await across()
    if (below > 4) assert.equal(left, end, `the view moved sideways with ${below}px of the wide page showing`)
    else if (below < -4) break
  }
  await inView()
  await view.locator('.thumb[data-page="1"]').click()

  await clickAt(510, 792 - 710)
  await popup.waitFor()
  assert.deepEqual(await popup.locator('.annot-note-text').allTextContents(), ['Is this right?', 'Yes, checked.'])
  assert.deepEqual(await popup.locator('.annot-note-author').allTextContents(), ['Ada', 'Grace'])
  await clickAt(100, 792 - 710)
  await popup.getByText('Shorten this').waitFor()
  await clickAt(350, 792 - 610)
  await popup.getByText('Too long').waitFor()
  await page.keyboard.press('Escape')
  await popup.waitFor({ state: 'detached' })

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

  await squares([true, false, false], 'as the file opens')
  await view.getByRole('button', { name: 'Layers' }).click()
  const layer = (name) => view.getByRole('switch', { name: `Show ${name}` })
  await layer('Wiring').click()
  await squares([true, true, true], 'the hidden layer, and what needs both, show')
  await layer('Walls').click()
  await squares([false, true, false], 'the other layer goes')
  // An edit shows while layers are switched, and the document keeps its own state.
  const highlighted = () =>
    page.evaluate(() => {
      const c = document.querySelector('.view[data-active="true"] .page[data-page-number="1"] canvas.page-base')
      const k = c.width / 612
      return c.getContext('2d').getImageData(Math.round(172 * k), Math.round(82 * k), 1, 1).data[2] < 200
    })
  assert.ok(await highlighted())
  await clickAt(100, 792 - 710)
  await popup.getByText('Shorten this').waitFor()
  await page.keyboard.press('Delete')
  for (let tries = 0; tries < 50 && (await highlighted()); tries++) await page.waitForTimeout(100)
  assert.ok(!(await highlighted()), 'the deleted highlight is gone')
  await squares([false, true, false], 'the layers stay switched after an edit')
  const own = await page.evaluate(async () => (await [...window.__pdfEngines].at(-1).call('layers', [])).map((l) => [l.name, l.shown]))
  assert.deepEqual(own, [['Walls', true], ['Wiring', false]])
  await layer('Walls').click()
  await layer('Wiring').click()
  await squares([true, false, false], 'back as the file has them')

  // One Writan opens gets a tab of its own.
  await files.nth(0).locator('.pdf-file-open').click()
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.some((t) => t.kind === 'csv' && t.title === 'data'))
  console.log('Notes, attached files and layers can be read, opened and switched.')
} finally {
  await done(browser, logs)
}
