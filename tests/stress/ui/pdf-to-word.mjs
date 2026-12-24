// Opens a PDF as an editable Word document from the PDF inspector's button, as Word does.
// The PDF is made by Writan itself from Markdown, so the text it should get back is known.
// Run against a VITE_TEST_HOOKS build with WRITAN_URL set to its preview URL.
import assert from 'node:assert/strict'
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
  assert.equal(result.title, 'Field report', 'The Word copy is named after the PDF')
  assert.ok(result.active, 'The Word copy opens in front')
  assert.ok(result.pdfStillOpen, 'The PDF stays open as it was')

  const zip = await JSZip.loadAsync(Buffer.from(result.bytes))
  const xml = await zip.file('word/document.xml').async('string')
  const paragraphs = [...xml.matchAll(/<w:p[ >][\s\S]*?<\/w:p>/g)].map((m) => m[0])
  const text = (p) => [...p.matchAll(/<w:t(?: [^>]*)?>([^<]*)<\/w:t>/g)].map((m) => m[1]).join('').replaceAll('&amp;', '&')
  const find = (start) => paragraphs.find((p) => text(p).startsWith(start))

  assert.match(find('Field Report') ?? '', /<w:pStyle w:val="Heading1"\/>/, 'The title becomes a heading')
  assert.match(find('Sites') ?? '', /<w:pStyle w:val="Heading\d"\/>/, 'The section title becomes a heading')
  const body = find('This report describes')
  assert.ok(body, 'The paragraph is there')
  assert.match(text(body), /water levels were higher than in the previous quarter\. More is on the project site\.$/, 'Its wrapped lines are one paragraph')
  assert.match(body, /<w:b\/>[\s\S]*?survey team/, 'Bold text stays bold')
  assert.match(body, /<w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"\/>/, 'Carlito, the stand-in Writan drew the PDF with, is Calibri again')
  assert.match(body, /<w:sz w:val="22"\/>/, 'The text is 11 point, as in the Markdown it came from')
  assert.match(body, /<w:hyperlink [^>]*r:id=/, 'The link is still a link')
  for (const item of ['Upper ridge, reached on foot', 'Lake shore, where the gauge is', 'The old quarry']) {
    assert.match(find(item) ?? '', /<w:numPr>/, `"${item}" is a list item`)
  }
  const table = xml.match(/<w:tbl>[\s\S]*?<\/w:tbl>/)?.[0] ?? ''
  const rows = [...table.matchAll(/<w:tr[ >][\s\S]*?<\/w:tr>/g)].map((r) => [...r[0].matchAll(/<w:tc>[\s\S]*?<\/w:tc>/g)].map((c) => text(c[0])))
  assert.deepEqual(rows, [['Site', 'Samples', 'Depth'], ['Upper ridge', '14', '2.5'], ['Lake shore', '22', '4.0'], ['Quarry', '9', '12.5']], 'The table is a table')
  assert.ok(find('The quarry samples were taken'), 'Text after the table is there')
  assert.match(xml, /<w:pgSz w:w="1190[56]" w:h="1683[78]"\/>/, 'The page is A4, like the PDF')

  // The Word editor shows it.
  await page.locator('.docx-page').first().waitFor()

  // Rich PDF: shaded banner, ruled table with colspan/rowspan/wraps/rotated header, standalone
  // rotated stamp, curved vector badge, and a bar chart whose labels align in a grid.
  const richStream = [
    // Dark blue banner (y_pdf 700..744 -> display y 48..92) with white title.
    '0.12 0.31 0.47 rg 54 700 504 44 re f',
    'BT /F2 16 Tf 1 1 1 rg 1 0 0 1 68 716 Tm (Operations Summary) Tj ET',
    // Curved green circle badge (standalone vector shape, area ~2000).
    '0.18 0.49 0.20 rg 90 656 m 90 670 79 681 65 681 c 51 681 40 670 40 656 c 40 642 51 631 65 631 c 79 631 90 642 90 656 c f',
    // Ruled table (y_pdf 470..610 -> display y 182..322, x 54..504).
    // Row 0 (y_pdf 580..610): col 0 rowspan=2, cols 1..2 colspan=2 shaded #1F4E79.
    '0.12 0.31 0.47 rg 54 550 100 60 re f 154 580 350 30 re f',
    '0.39 0.45 0.55 RG 0.75 w',
    '54 610 m 504 610 l S 154 580 m 504 580 l S 54 550 m 504 550 l S 54 470 m 504 470 l S',
    '54 470 m 54 610 l S 154 470 m 154 610 l S 329 470 m 329 580 l S 504 470 m 504 610 l S',
    'BT /F2 10 Tf 1 1 1 rg 1 0 0 1 64 590 Tm (Region) Tj 1 0 0 1 260 590 Tm (Quarterly Totals) Tj ET',
    // Row 1 (y_pdf 550..580): col 1 rotated 90 deg CCW (reading upward, btLr), col 2 upright.
    'BT /F1 9 Tf 0.1 0.1 0.1 rg 0 1 -1 0 242 554 Tm (Q1) Tj 1 0 0 1 340 562 Tm (Notes) Tj ET',
    // Row 2 (y_pdf 470..550): wrapped multi-line text in cols 1 and 2 simultaneously.
    'BT /F1 10 Tf 0.1 0.1 0.1 rg',
    '1 0 0 1 64 525 Tm (North) Tj',
    '1 0 0 1 164 525 Tm (First line of) Tj 1 0 0 1 164 510 Tm (column one) Tj',
    '1 0 0 1 339 525 Tm (First line of) Tj 1 0 0 1 339 510 Tm (column two) Tj',
    'ET',
    // Standalone rotated margin label (reading upward at x=565).
    'BT /F2 10 Tf 0.6 0.1 0.1 rg 0 1 -1 0 565 480 Tm (INTERNAL REVIEW) Tj ET',
    // Bar chart (y_pdf 210..420 -> display y 372..582) with 4 varying-height filled bars and
    // two aligned rows of labels directly underneath (would trigger naive isGrid).
    '0.95 0.97 0.99 rg 0.78 0.82 0.87 RG 1 w 54 210 450 210 re B',
    '0.20 0.25 0.33 RG 1 w 90 270 m 470 270 l S 90 270 m 90 400 l S',
    '0.15 0.39 0.92 rg 110 270 40 60 re f 200 270 40 90 re f 290 270 40 110 re f 380 270 40 125 re f',
    'BT /F1 9 Tf 0.1 0.1 0.1 rg',
    '1 0 0 1 124 252 Tm (60) Tj 1 0 0 1 214 252 Tm (80) Tj 1 0 0 1 304 252 Tm (90) Tj 1 0 0 1 394 252 Tm (95) Tj',
    '1 0 0 1 124 236 Tm (Q1) Tj 1 0 0 1 214 236 Tm (Q2) Tj 1 0 0 1 304 236 Tm (Q3) Tj 1 0 0 1 394 236 Tm (Q4) Tj',
    'ET',
  ].join('\n')
  const richObjs = [
    '1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj',
    '2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj',
    '3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R /F2 5 0 R >> >> /Contents 6 0 R >> endobj',
    '4 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >> endobj',
    '5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >> endobj',
    `6 0 obj << /Length ${Buffer.byteLength(richStream, 'latin1')} >> stream\n${richStream}\nendstream endobj`,
  ]
  const richBytes = await page.evaluate(async (b64) => {
    const api = await window.__loadPdfOcrTestApi()
    const pdfBytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))
    const out = await api.pdfToDocx.pdfToDocx({ pdfBytes, title: 'Rich layout' })
    return Array.from(out)
  }, makePdf(richObjs))

  const richZip = await JSZip.loadAsync(Buffer.from(richBytes))
  const richXml = await richZip.file('word/document.xml').async('string')
  const richMedia = Object.keys(richZip.files).filter((f) => f.startsWith('word/media/'))

  assert.match(richXml, /w:fill="1F4F78"|w:fill="1F4E79"|w:fill="1E4F78"/i, 'Shaded banner and header background survive')
  assert.match(richXml, /<w:gridSpan w:val="2"\/>/, 'Column-spanning cell becomes a Word gridSpan')
  assert.match(richXml, /<w:vMerge w:val="restart"\/>/, 'Row-spanning cell becomes a Word vMerge')
  assert.match(richXml, /<w:textDirection w:val="btLr"\/>/, 'Rotated table header keeps btLr textDirection')
  assert.ok(text(richXml).includes('First line of column one') && text(richXml).includes('First line of column two'), 'Multi-column wrapped cells stay joined')
  assert.ok(text(richXml).includes('INTERNAL REVIEW'), 'Standalone rotated margin text is preserved')
  assert.ok(richMedia.length >= 2, `Expected standalone vector badge and bar chart images, got ${richMedia.length}`)

  // Legacy TeX fonts can report an ordinary Latin letter for a symbol. Keep its
  // ink, without leaving a second copy of the prose behind the editable runs.
  const mathStream = [
    '0.7 0.8 0.9 rg 45 683 300 40 re f',
    '0 0 0 rg BT /F1 14 Tf 60 700 Td (Change this) Tj /F2 14 Tf 95 0 Td (D) Tj /F1 14 Tf 30 0 Td (afterwards) Tj ET',
    '0 0 0 RG 2 w 45 679 m 345 679 l S',
  ].join('\n')
  const mathPdf = makePdf([
    richObjs[0],
    '2 0 obj << /Type /Pages /Kids [3 0 R 7 0 R 8 0 R] /Count 3 >> endobj',
    richObjs[2],
    richObjs[3],
    '5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /ABCDEF+MT2SYT /Encoding /WinAnsiEncoding >> endobj',
    `6 0 obj << /Length ${mathStream.length} >> stream\n${mathStream}\nendstream endobj`,
    '7 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >> endobj',
    richObjs[2].replace('3 0 obj', '8 0 obj').replace('612 792', '792 800'),
  ])
  const { sizes, ...math } = await page.evaluate(async (b64) => {
    const api = await window.__loadPdfOcrTestApi()
    const pdfBytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))
    const bytes = await api.pdfToDocx.pdfToDocx({ pdfBytes })
    const doc = await api.WordEngine.open(bytes)
    const find = (query) => ({ cmd: 'find', query, matchCase: true, wholeWord: true })
    try {
      if (doc.run(find('Change')).count !== 2) throw Error('Missing editable text before the symbol')
      doc.run({ cmd: 'replaceMatch', index: 0, text: 'Edited' })
      const reopened = await api.WordEngine.open(doc.save())
      try {
        const p = reopened.paint(0, true)
        const art = p.items.filter((i) => i.t === 'image')
        const canvas = await api.draw({ ...p, items: art, styles: reopened.styles, media: reopened.media }, 1.5)
        const hasInk = (x, y, w, h) => canvas.getContext('2d').getImageData(x * 2, y * 2, w * 2, h * 2).data.some((c, i) => i % 4 === 0 && c < 80)
        return {
          sizes: reopened.sizes,
          edited: reopened.run(find('Edited')).count,
          after: reopened.run(find('afterwards')).count,
          stray: reopened.run(find('D')).count,
          behind: p.items[0]?.t === 'image',
          symbol: hasInk(154, 78, 15, 16),
          rule: hasInk(46, 111, 295, 4),
          ghost: hasInk(56, 78, 90, 16),
        }
      } finally {
        reopened.dispose()
      }
    } finally {
      doc.dispose()
    }
  }, mathPdf)
  assert.deepEqual(sizes.map((size) => size.map(Math.round)), [[816, 1056], [816, 1056], [1056, 1067]])
  assert.deepEqual(math, {
    edited: 1, after: 2, stray: 0, behind: true, symbol: true, rule: true, ghost: false,
  })

  // A form can require the same layout even without any math fonts.
  const label = 'BT /F1 12 Tf 60 700 Td (Applicant name) Tj ET'
  const value = 'BT /F1 12 Tf 2 5 Td (Sample) Tj ET'
  const formObjects = [
    '1 0 obj << /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R] >> >> endobj',
    richObjs[1],
    '3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 6 0 R /Annots [5 0 R] >> endobj',
    richObjs[3],
    '5 0 obj << /Type /Annot /Subtype /Widget /FT /Tx /T (name) /V (Sample) /P 3 0 R /Rect [60 660 190 680] /AP << /N 7 0 R >> >> endobj',
    `6 0 obj << /Length ${label.length} >> stream\n${label}\nendstream endobj`,
    `7 0 obj << /Type /XObject /Subtype /Form /Resources << /Font << /F1 4 0 R >> >> /BBox [0 0 130 20] /Length ${value.length} >> stream\n${value}\nendstream endobj`,
  ]
  const field = await page.evaluate(async (b64) => {
    const api = await window.__loadPdfOcrTestApi()
    const pdfBytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))
    const doc = await api.WordEngine.open(await api.pdfToDocx.pdfToDocx({ pdfBytes }))
    try {
      const p = doc.paint(0, true)
      const canvas = await api.draw({ ...p, styles: doc.styles, media: doc.media }, 1.5)
      return {
        label: doc.run({ cmd: 'find', query: 'Applicant name', matchCase: true, wholeWord: true }).count,
        value: canvas.getContext('2d').getImageData(120, 224, 100, 40).data.some((c) => c < 80),
      }
    } finally {
      doc.dispose()
    }
  }, makePdf(formObjects))
  assert.deepEqual(field, { label: 1, value: true })

  // The fields on the first page must not turn an OCR layer on the next
  // page into a picture. This scan already has enough text to skip OCR.
  const scan = [
    'q 612 0 0 792 0 0 cm /Scan Do Q',
    'BT /F1 14 Tf 3 Tr 54 700 Td 18 TL',
    ...Array.from({ length: 30 }, (_, i) => `(Recognized line ${i} on the second page of this document.) Tj T*`),
    'ET',
  ].join('\n')
  const mixed = makePdf([
    formObjects[0],
    '2 0 obj << /Type /Pages /Kids [3 0 R 8 0 R] /Count 2 >> endobj',
    ...formObjects.slice(2),
    '8 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> /XObject << /Scan 9 0 R >> >> /Contents 10 0 R >> endobj',
    '9 0 obj << /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 1 >> stream\nX\nendstream endobj',
    `10 0 obj << /Length ${scan.length} >> stream\n${scan}\nendstream endobj`,
  ])
  const recognized = await page.evaluate(async (b64) => {
    const api = await window.__loadPdfOcrTestApi()
    const pdfBytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))
    const doc = await api.WordEngine.open(await api.pdfToDocx.pdfToDocx({ pdfBytes }))
    try {
      return doc.run({ cmd: 'find', query: 'Recognized', matchCase: true, wholeWord: true }).count
    } finally {
      doc.dispose()
    }
  }, mixed)
  assert.equal(recognized, 30)

  // A note with front matter, a picture, a code block, a rule and tasks exports on one page:
  // no blank page or page of front matter, the code drawn at its size, and the picture in it.
  const pixel = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYPgPAAEDAQAIicLsAAAAAElFTkSuQmCC'
  const note = await page.evaluate(async (md) => {
    const { convert, PdfEngine, pdfText } = await window.__loadPdfOcrTestApi()
    const ws = window.__workspace.useWorkspace.getState()
    ws.openUnsaved(new TextEncoder().encode(md), 'Homelab.md')
    const tab = window.__workspace.useWorkspace.getState().tabs.find((t) => t.title === 'Homelab')
    const pdf = (await convert.convertTab(tab, 'pdf')).bytes
    const docx = (await convert.convertTab(tab, 'docx')).bytes
    await ws.closeTab(tab.id)
    const engine = await PdfEngine.create()
    try {
      const { pages } = await engine.call('open', [pdf.slice().buffer, ''])
      const glyphs = await engine.call('glyphs', [pages[0].key])
      return { pages: pages.length, text: pdfText.textOf(pdfText.buildPageText(glyphs, [], pages[0].width, pages[0].height)), docx: Array.from(docx) }
    } finally {
      engine.destroy()
    }
  }, `---\ntitle: Homelab backups\ntags:\n  - restic\n---\n\n# Backups\n\n![Diagram](data:image/png;base64,${pixel})\n\n\`\`\`sh\n$ restic backup ~/notes\n\`\`\`\n\n---\n\n- [ ] Rotate the key\n`)
  assert.equal(note.pages, 1, 'The note is one page, with no page for each ---')
  assert.match(note.text, /title\s*Homelab backups[\s\S]*Backups[\s\S]*restic backup ~\/notes[\s\S]*Rotate the key/, 'Front matter, heading, code and task are on the page in order')
  const noteZip = await JSZip.loadAsync(Buffer.from(note.docx))
  const noteXml = await noteZip.file('word/document.xml').async('string')
  assert.ok(Object.keys(noteZip.files).some((f) => f.startsWith('word/media/')), 'The picture is in the Word copy')
  assert.doesNotMatch(noteXml, /<w:sz w:val="0"\/>/, 'No text is set at size 0')
  assert.doesNotMatch(noteXml, /w:type="page"/, 'No --- is a page break')

  // Fonts that load on first use, like Arial Narrow's stand-in, have to be there before a PDF or
  // Word document is measured: the first one in a session is laid out as the second.
  const narrowDocx = new JSZip()
  narrowDocx.file('[Content_Types].xml', '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>')
  narrowDocx.file('_rels/.rels', '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>')
  const narrowText = 'The organization develops and disseminates an access control policy that addresses purpose, scope, roles and responsibilities. '.repeat(3)
  narrowDocx.file('word/document.xml', `<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>${`<w:p><w:r><w:rPr><w:rFonts w:ascii="Arial Narrow" w:hAnsi="Arial Narrow"/><w:sz w:val="22"/></w:rPr><w:t>${narrowText}</w:t></w:r></w:p>`.repeat(4)}</w:body></w:document>`)
  const narrowBytes = [...await narrowDocx.generateAsync({ type: 'uint8array' })]
  const inFreshPage = async (run, bytes) => {
    const fresh = await browser.newPage()
    try {
      await fresh.goto(BASE)
      await fresh.waitForFunction(() => !!window.__loadPdfOcrTestApi)
      return await fresh.evaluate(run, bytes)
    } finally {
      await fresh.close()
    }
  }
  const [first, second] = await inFreshPage(async (bytes) => {
    const { exporter } = await window.__loadPdfOcrTestApi()
    const pdf = async () => [...await exporter.exportWordToPdf(new Uint8Array(bytes))]
    return [await pdf(), await pdf()]
  }, narrowBytes)
  assert.ok(Buffer.from(first).equals(Buffer.from(second)), 'The first PDF of a document in Arial Narrow is laid out as the second')
  const narrowWord = await inFreshPage(async (bytes) => {
    const { pdfToDocx } = await window.__loadPdfOcrTestApi()
    return [...await pdfToDocx.pdfToDocx({ pdfBytes: new Uint8Array(bytes) })]
  }, second)
  const narrowXml = await (await JSZip.loadAsync(Buffer.from(narrowWord))).file('word/document.xml').async('string')
  assert.deepEqual([...new Set([...narrowXml.matchAll(/<w:sz w:val="(\d+)"/g)].map((m) => m[1]))], ['22'], 'Text in Arial Narrow keeps its size in Word')

  assert.ok(!logs.some((line) => line.startsWith('[pageerror]')), logs.join('\n'))
  console.log('PASS PDF opens as an editable Word document, and a note exports to PDF and Word')
} finally {
  await browser.close()
}

function makePdf(objects) {
  let pdf = '%PDF-1.4\n'
  const offsets = [0]
  for (const obj of objects) {
    offsets.push(Buffer.byteLength(pdf, 'latin1'))
    pdf += `${obj}\n`
  }
  const xref = Buffer.byteLength(pdf, 'latin1')
  pdf += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`
  for (let i = 1; i <= objects.length; i++) pdf += `${String(offsets[i]).padStart(10, '0')} 00000 n \n`
  pdf += `trailer << /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return Buffer.from(pdf, 'latin1').toString('base64')
}
