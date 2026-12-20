// A formula Writan can't work out keeps the result Excel saved, through an edit, undo and save.
// Run against a VITE_TEST_HOOKS build. All writes stay in the fake native bridge.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, check, done, TMP } from './harness.mjs'

// As Excel saves it: B1 calls a function Writan doesn't have and C1 reads B1, both with the
// results Excel stored; D1 is plain arithmetic Writan works out.
const X = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main'
const R = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
const zip = new JSZip()
zip.file('[Content_Types].xml', `<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>`)
zip.file('_rels/.rels', `<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>`)
zip.file('xl/workbook.xml', `<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="${X}" xmlns:r="${R}"><sheets><sheet name="Model" sheetId="1" r:id="rId1"/></sheets><calcPr calcId="191028"/></workbook>`)
zip.file('xl/_rels/workbook.xml.rels', `<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>`)
zip.file('xl/worksheets/sheet1.xml', `<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="${X}"><sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1"><f>NOPE(A1)</f><v>42</v></c><c r="C1"><f>B1*2</f><v>84</v></c><c r="D1"><f>A1+1</f><v>2</v></c></row></sheetData></worksheet>`)
const dir = join(TMP, 'kept-results')
mkdirSync(dir, { recursive: true })
const path = join(dir, 'Model.xlsx')
writeFileSync(path, await zip.generateAsync({ type: 'nodebuffer' }))

const { browser, page, logs } = await launch({
  viewport: { width: 1000, height: 700 },
  init: () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 2, kinds: {} } })),
})
try {
  await start(page)
  await open(page, path)
  await page.waitForFunction(() => window.__sheets?.sheets.length === 1)
  const run = (command) => page.evaluate((cmd) => window.__sheets.run({ sheet: 0, ...cmd }), command)
  const cell = (row, col) => page.evaluate(([r, c]) => JSON.parse(window.__sheets.doc.cell(0, r, c)), [row, col])
  const shown = async () => Promise.all([0, 1, 2, 3].map(async (c) => (await cell(0, c)).display))
  const marks = () => page.locator('.view[data-active=true] path[fill="#8a8f98"]').count()
  const tooltip = page.locator('.view[data-active=true] .sg-kept')

  check('opens with the results Excel saved', (await shown()).join() === '1,42,84,2', (await shown()).join())
  check('no mark before anything is worked out', (await marks()) === 0)

  await run({ cmd: 'input', row: 0, col: 0, text: '5' })
  check('an edit keeps the results Writan cannot work out', (await shown()).join() === '5,42,84,6', (await shown()).join())
  check('the formula and its reader are marked', (await cell(0, 1)).kept === true && (await cell(0, 2)).kept === true && !(await cell(0, 3)).kept)
  await page.waitForFunction(() => document.querySelectorAll('.view[data-active=true] path[fill="#8a8f98"]').length === 2)
  check('two corner marks are drawn', (await marks()) === 2, String(await marks()))
  await run({ cmd: 'select', anchor: [0, 1], focus: [0, 1] })
  await tooltip.waitFor()
  check('selecting a marked cell says why', /Not recalculated/.test(await tooltip.textContent()), await tooltip.textContent())
  const box = await page.locator('.view[data-active=true] .sg-scroller').boundingBox()
  await page.screenshot({ path: join(TMP, 'sheets-kept-results.png'), clip: { x: box.x, y: box.y, width: 520, height: 150 }, animations: 'disabled' })
  await run({ cmd: 'select', anchor: [0, 3], focus: [0, 3] })
  check('an ordinary formula has no note', (await tooltip.count()) === 0)

  await run({ cmd: 'undo' })
  check('undo brings back every saved result', (await shown()).join() === '1,42,84,2', (await shown()).join())

  await run({ cmd: 'input', row: 0, col: 0, text: '7' })
  const saved = await page.evaluate(() => window.__workspace.useWorkspace.getState().save())
  check('saves', saved !== false)
  const bytes = Buffer.from(await page.evaluate((p) => [...(window.__fake.files.get(p) ?? [])], path))
  const out = await JSZip.loadAsync(bytes)
  const sheet = await out.file('xl/worksheets/sheet1.xml').async('string')
  const book = await out.file('xl/workbook.xml').async('string')
  check('the file keeps Excel’s results', /<c r="B1"><f>NOPE\(A1\)<\/f><v>42<\/v><\/c>/.test(sheet) && /<c r="C1"><f>B1\*2<\/f><v>84<\/v><\/c>/.test(sheet), sheet)
  check('and Writan’s own result', /<c r="D1"><f>A1\+1<\/f><v>8<\/v><\/c>/.test(sheet), sheet)
  check('and asks Excel to recalculate on open', /<calcPr[^>]*fullCalcOnLoad="1"/.test(book), book)
} finally { await done(browser, logs) }
