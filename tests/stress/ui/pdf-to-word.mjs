// Opens a PDF as an editable Word document from the PDF inspector's button, as Word does.
// The PDF is made by Writan itself from Markdown, so the text it should get back is known.
// Run against a VITE_TEST_HOOKS build with WRITAN_URL set to its preview URL.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import JSZip from 'jszip'
import { BASE, launch } from './harness.mjs'

const markdown = `# Field Report

This report describes the work of the **survey team** between April and June. The team visited eleven sites and collected samples from each of them, and water levels were higher than in the previous quarter. More is on [the project site](https://example.com/survey).

## Sites

- Upper ridge, reached on foot
- Lake shore, where the gauge is
- The old quarry

| Site | Samples | Depth |
| --- | ---: | ---: |
| Upper ridge | 14 | 2.5 |
| Lake shore | 22 | 4.0 |
| Quarry | 9 | 12.5 |

The quarry samples were taken from the lower terrace only.
`

const { browser, page, logs } = await launch({ tauri: false })
const models = []
const mathModels = []
page.on('request', (request) => /tableModel/.test(request.url()) && models.push(request.url()))
page.on('request', (request) => /mathModel/.test(request.url()) && mathModels.push(request.url()))
try {
  await page.goto(BASE)
  await page.waitForFunction(() => !!window.__workspace && !!window.__loadPdfOcrTestApi)
  const pdf = await page.evaluate(async (md) => {
    const { convert } = await window.__loadPdfOcrTestApi()
    const ws = window.__workspace.useWorkspace.getState()
    ws.openUnsaved(new TextEncoder().encode(md), 'Field report.md')
    const tab = window.__workspace.useWorkspace.getState().tabs.find((t) => t.kind === 'md')
    const { bytes } = await convert.convertTab(tab, 'pdf')
    await ws.closeTab(tab.id)
    window.__workspace.useWorkspace.getState().openUnsaved(bytes, 'Field report.pdf')
    return bytes.length
  }, markdown)
  assert.ok(pdf > 1000, 'Expected a PDF made from the Markdown')

  const button = page.getByRole('button', { name: 'Edit as Word document' })
  await button.waitFor()
  await page.waitForFunction(() => !document.querySelector('.pane.right button.primary[disabled]'))
  await button.click()
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.some((t) => t.kind === 'docx'), null, { timeout: 60_000 })
  const result = await page.evaluate(() => {
    const { tabs, activeId } = window.__workspace.useWorkspace.getState()
    const tab = tabs.find((t) => t.kind === 'docx')
    return { title: tab.title, active: tab.id === activeId, dirty: tab.dirty, pdfStillOpen: tabs.some((t) => t.kind === 'pdf'), bytes: Array.from(tab.bytes ?? []) }
  })

  const zip = await JSZip.loadAsync(Buffer.from(result.bytes))
  const xml = await zip.file('word/document.xml').async('string')
  const paragraphs = [...xml.matchAll(/<w:p[ >][\s\S]*?<\/w:p>/g)].map((m) => m[0])
  const text = (p) => [...p.matchAll(/<w:t(?: [^>]*)?>([^<]*)<\/w:t>/g)].map((m) => m[1]).join('').replaceAll('&amp;', '&')
  const find = (start) => paragraphs.find((p) => text(p).startsWith(start))

  const body = find('This report describes')
  assert.ok(body, 'The paragraph is there')
  assert.match(text(body), /water levels were higher than in the previous quarter\. More is on the project site\.$/, 'Its wrapped lines are one paragraph')
  const table = xml.match(/<w:tbl>[\s\S]*?<\/w:tbl>/)?.[0] ?? ''
  const rows = [...table.matchAll(/<w:tr[ >][\s\S]*?<\/w:tr>/g)].map((r) => [...r[0].matchAll(/<w:tc>[\s\S]*?<\/w:tc>/g)].map((c) => text(c[0])))
  assert.deepEqual(rows, [['Site', 'Samples', 'Depth'], ['Upper ridge', '14', '2.5'], ['Lake shore', '22', '4.0'], ['Quarry', '9', '12.5']], 'The table is a table')
  assert.ok(find('The quarry samples were taken'), 'Text after the table is there')

  // The Word editor shows it.
  await page.locator('.docx-page').first().waitFor()

  // Labs has the network find tables, and only then is it loaded.
  assert.deepEqual(models, [], 'The table model stays on the server while its switch is off')
  await page.keyboard.press('Control+,')
  await page.locator('.settings').getByText('Labs', { exact: true }).first().click()
  const labs = page.getByRole('switch', { name: 'AI tables in PDF to Word' })
  await labs.waitFor()
  if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT })
  assert.equal(await labs.getAttribute('aria-checked'), 'false', 'It starts off')
  await labs.click()
  assert.equal(await page.evaluate(() => JSON.parse(localStorage.getItem('workspace.settings')).labs.pdfTables), true, 'The switch is remembered')
  const again = await page.evaluate(async () => {
    const { convert } = await window.__loadPdfOcrTestApi()
    const tab = window.__workspace.useWorkspace.getState().tabs.find((t) => t.kind === 'pdf')
    const start = performance.now()
    const { bytes } = await convert.convertTab(tab, 'docx')
    return { ms: performance.now() - start, bytes: Array.from(bytes) }
  })
  assert.equal(models.length, 1, 'The conversion loads the model')
  const second = await (await JSZip.loadAsync(Buffer.from(again.bytes))).file('word/document.xml').async('string')
  const found = [...(second.match(/<w:tbl>[\s\S]*?<\/w:tbl>/)?.[0] ?? '').matchAll(/<w:tr[ >][\s\S]*?<\/w:tr>/g)].map((r) => [...r[0].matchAll(/<w:tc>[\s\S]*?<\/w:tc>/g)].map((c) => text(c[0])))
  assert.deepEqual(found, rows, 'It reads the same table')
  console.log(`PASS the table model converts it too (${Math.round(again.ms)} ms)`)

  // A paper TeX made: its formulas are equations, and nothing of it is a picture.
  assert.deepEqual(mathModels, [], 'The math model stays on the server until a page has a math font')
  const paper = [...readFileSync(new URL('../samples/formulas.pdf', import.meta.url))]
  const math = await page.evaluate(async (bytes) => {
    const { pdfToDocx } = await window.__loadPdfOcrTestApi()
    return Array.from(await pdfToDocx.pdfToDocx({ pdfBytes: new Uint8Array(bytes), title: 'Formulas' }))
  }, paper)
  assert.equal(mathModels.length, 1, 'The conversion loads the math model')
  const mathZip = await JSZip.loadAsync(Buffer.from(math))
  const mathXml = await mathZip.file('word/document.xml').async('string')
  assert.ok(mathXml.match(/<m:oMath[ >]/g)?.length > 100, 'Its formulas are equations')
  assert.ok(/<m:rad>/.test(mathXml) && /<m:nary>/.test(mathXml) && /<m:f>/.test(mathXml), 'With roots, sums and fractions')
  assert.deepEqual(Object.keys(mathZip.files).filter((name) => name.startsWith('word/media/')), [], 'It has no pictures')
  console.log('PASS formulas become equations')

  assert.ok(!logs.some((line) => line.startsWith('[pageerror]')), logs.join('\n'))
  console.log('PASS PDF opens as an editable Word document, and a note exports to PDF and Word')
} finally {
  await browser.close()
}

