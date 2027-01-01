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

  // Labs has networks read tables and formulas, and only then are they loaded.
  assert.deepEqual(models, [], 'The table model stays on the server while its switch is off')
  await page.keyboard.press('Control+,')
  await page.locator('.settings').getByText('Labs', { exact: true }).first().click()
  const labs = page.getByRole('switch', { name: 'AI tables and formulas in PDF to Word' })
  await labs.waitFor()
  if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT })
  assert.equal(await labs.getAttribute('aria-checked'), 'false', 'It starts off')
  await labs.click()
  assert.equal(await page.evaluate(() => JSON.parse(localStorage.getItem('workspace.settings')).labs.pdfToWordAi), true, 'The switch is remembered')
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
  const convertPaper = async () => {
    const bytes = await page.evaluate(async (paper) => {
      const { convert } = await window.__loadPdfOcrTestApi()
      const ws = window.__workspace.useWorkspace
      if (!ws.getState().tabs.some((t) => t.title.startsWith('Formulas'))) ws.getState().openUnsaved(new Uint8Array(paper), 'Formulas.pdf')
      const { bytes } = await convert.convertTab(ws.getState().tabs.find((t) => t.title.startsWith('Formulas')), 'docx')
      return Array.from(bytes)
    }, paper)
    const zip = await JSZip.loadAsync(Buffer.from(bytes))
    return { zip, xml: await zip.file('word/document.xml').async('string') }
  }
  const { zip: mathZip, xml: mathXml } = await convertPaper()
  assert.equal(mathModels.length, 1, 'The conversion loads the math model')
  assert.ok(mathXml.match(/<m:oMath[ >]/g)?.length > 100, 'Its formulas are equations')
  assert.ok(/<m:rad>/.test(mathXml) && /<m:nary>/.test(mathXml) && /<m:f>/.test(mathXml), 'With roots, sums and fractions')
  assert.deepEqual(Object.keys(mathZip.files).filter((name) => name.startsWith('word/media/')), [], 'It has no pictures')
  await labs.click()
  const loaded = models.length + mathModels.length
  const { xml: plainXml } = await convertPaper()
  assert.doesNotMatch(plainXml, /<m:oMath[ >]/, 'With the switch off they stay text')
  assert.ok(text(plainXml).length > 2000, 'And the words are there')
  assert.ok(Math.max(...[...plainXml.matchAll(/<w:sz w:val="(\d+)"/g)].map((m) => +m[1])) <= 40, 'No bigger than the title')
  assert.equal(models.length + mathModels.length, loaded, 'And no model loads')
  console.log('PASS formulas become equations')

  let media = 0
  // A page of `drawing`, with what else `annots` and `more` say, as Word has it.
  const convertPage = async (drawing, annots = '', more = []) => {
    const pdf = [
      '%PDF-1.4',
      `1 0 obj<</Type/Catalog/Pages 2 0 R${annots && '/AcroForm<</Fields[7 0 R]/DA(/F 12 Tf 0 g)/DR<</Font<</F 5 0 R>>>>>>'}>>endobj`,
      '2 0 obj<</Type/Pages/Count 1/Kids[3 0 R]>>endobj',
      `3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents 4 0 R${annots}/Resources<</Font<</F 5 0 R>>/XObject<</Im 6 0 R>>/ExtGState<</Faint<</ca .35>>/Solid<</ca 1>>>>>>>>endobj`,
      `4 0 obj<</Length ${drawing.length}>>stream\n${drawing}\nendstream endobj`,
      '5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj',
      '6 0 obj<</Type/XObject/Subtype/Image/Width 1/Height 1/ColorSpace/DeviceGray/BitsPerComponent 8/Filter/ASCIIHexDecode/Length 3>>stream\nEE>\nendstream endobj',
      ...more,
      'trailer<</Root 1 0 R>>',
      '%%EOF',
    ].join('\n')
    const bytes = await page.evaluate(async (pdf) => {
      const { pdfToDocx } = await window.__loadPdfOcrTestApi()
      return Array.from(await pdfToDocx.pdfToDocx({ pdfBytes: new TextEncoder().encode(pdf), title: 'Page' }))
    }, pdf)
    const zip = await JSZip.loadAsync(Buffer.from(bytes))
    media = Object.keys(zip.files).filter((name) => /^word\/media\/./.test(name)).length
    return text(await zip.file('word/document.xml').async('string'))
  }
  const words = (at, said) => ` 0 g BT /F 12 Tf 72 ${at} Td (${said}) Tj ET`
  // A picture behind the whole page, an icon drawn on it and a few words.
  const icon = '1 0 0 rg 100 700 m 100 712 124 712 124 700 c 124 688 100 688 100 700 c f'
  assert.match(await convertPage(`q 612 0 0 792 0 0 cm /Im Do Q ${icon}${words(600, 'Words over a picture')}`), /Words over a picture/)
  // Two big slanted shapes with a word between them.
  const shapes = '0.8 0.9 1 rg 0 0 m 612 0 l 0 380 l h f 612 792 m 0 792 l 612 412 l h f'
  assert.match(await convertPage(`${shapes}${words(396, 'Approved')}`), /Approved/)
  const squares = [40, 60, 80].map((x) => ` ${x} 40 8 8 re f ${x} 740 8 8 re f`).join('')
  assert.match(await convertPage(`${shapes}${squares}${words(396, 'Approved')}`), /Approved/, 'With more to the shapes, too')
  const alone = media
  assert.match(await convertPage(`${shapes}${squares} q 60 0 0 60 100 100 cm /Im Do Q${words(396, 'Approved')}`), /Approved/)
  assert.equal(media, alone + 1, 'A photo on a drawing that goes behind the words is there, once')
  const borders = ' 0 G 1 w 20 420 572 340 re S 20 30 572 340 re S'
  assert.match(await convertPage(`${shapes}${squares}${borders}${words(396, 'Approved')}`), /Approved/, 'And with lines round them')
  const prices = [['Tea', 3], ['Coffee', 5], ['Cake', 4], ['Juice', 6]].map(([what, price], i) => `${words(300 - i * 30, what)} BT /F 12 Tf 500 ${300 - i * 30} Td (${price}.00) Tj ET`).join('')
  assert.match(await convertPage(`0.8 0.9 1 rg 20 100 m 592 100 l 592 340 l 300 370 l 20 340 l h f${squares}${prices}`), /Coffee/, 'A price list is no chart')
  // Labels of a drawing that are painted over or cut off, and one drawn again on top.
  const label = (x, y, said) => `BT 0 g /F 12 Tf ${x} ${y} Td (${said}) Tj ET`
  const cover = (x, y) => `0.8 0.9 1 rg ${x} ${y} 120 20 re f`
  const drawing = `0.8 0.9 1 rg 60 300 m 300 560 l 500 300 l h f${squares} ${label(200, 330, 'Shown')} ${label(200, 360, 'Secret')} ${cover(195, 355)} q 0 0 5 5 re W n ${label(200, 390, 'Private')} Q ${label(200, 420, 'Twice')} ${cover(195, 415)} ${label(200, 420, 'Twice')} ${label(200, 480, 'Struck')} q 10 0 0 10 0 0 cm 0 G 2 w 19 48.4 m 26 48.4 l S Q q 190 505 m 340 505 l 340 508 l 195 508 l 195 530 l 190 530 l h W n ${label(200, 512, 'Corner')} Q`
  const labels = await convertPage(`${drawing}${words(720, 'A page with a drawing on it, and some words over that')}`)
  assert.match(labels, /Shown/)
  assert.match(labels, /Twice/)
  assert.doesNotMatch(labels, /Secret|Private|Struck|Corner/, 'What’s hidden in a drawing stays so')
  // Words written over others: those that show, in a drawing as they look, and on the page as text.
  const over = `${label(200, 450, 'John')} ${cover(195, 445)} ${label(200, 450, 'Jane')}`
  const named = await convertPage(`${drawing} ${over}${words(720, 'A page with a drawing on it, and some words over that')}`)
  assert.match(named, /Jane/)
  assert.doesNotMatch(named, /John/)
  assert.equal(media, 1)
  const fixed = (await convertPage(`${words(720, 'A page of words')} ${label(72, 600, '45.26%')} 1 g 60 595 120 20 re f ${label(72, 600, '45.28%')}`)).replaceAll(' ', '')
  assert.match(fixed, /45\.28%/, 'What was put right is where it was wrong')
  assert.doesNotMatch(fixed, /6/)
  const twice = await convertPage(`${words(720, 'A page of words')} ${label(72, 600, 'Order #1001')} 1 g 60 595 120 20 re f ${label(72, 600, 'Order #1001')}`)
  assert.match(twice.replaceAll(' ', ''), /Order#1001/)
  const shifted = await convertPage(`${words(720, 'A page of words')} ${label(72, 600, 'Order #1001')} 1 g 60 595 120 20 re f ${label(73.5, 600, 'Order #1001')}`)
  assert.equal(shifted.replaceAll(' ', '').split('Order#1001').length, 2, 'Once, also when it’s not in quite the same place')
  const year = await convertPage(`${words(720, 'A page of words')} ${label(72, 600, 'Due December 31, 2025')} 1 g 175 595 40 20 re f ${label(176.04, 600, '2026')}`)
  assert.match(year.replaceAll(' ', ''), /DueDecember31,2026/, 'Part of a line that was put right')
  assert.doesNotMatch(year, /2025/)
  const marked = await convertPage(`${words(720, 'A page of words')} ${label(72, 600, 'Due December 31, 2025')} 1 g 175 595 40 20 re f ${label(176.04, 600, '2026')} /Faint gs 1 1 0 rg 60 595 200 20 re f`)
  assert.match(marked.replaceAll(' ', ''), /DueDecember31,2026/)
  assert.doesNotMatch(marked, /2025/, 'Also when it’s highlighted')
  const behind = await convertPage(`${words(720, 'A page of words')} q 60 0 0 20 70 595 cm /Im Do Q ${label(72, 600, 'Number: 12345')} 1 g 120 595 60 20 re f ${label(121.3, 600, 'XXXXX')}`)
  assert.match(behind, /XXXXX/)
  assert.doesNotMatch(behind, /345/, 'A picture behind it changes nothing')
  const shadow = await convertPage(`${words(720, 'A page of words')} /Faint gs ${label(74, 598, 'Shadowed')} /Solid gs ${label(72, 600, 'Shadowed')}`)
  assert.equal(shadow.split('Shadowed').length, 2, 'A shadow is no second word')
  const halves = await convertPage(`${words(720, 'A page of words')} q 60 590 61 30 re W n ${label(72, 600, 'Number: 12345')} Q q 121 590 90 30 re W n ${label(72, 600, 'Number: 12345')} Q`)
  assert.equal(halves.replaceAll(' ', '').split('12345').length, 2, 'Copies that each show in part')
  assert.equal(halves.split('Number').length, 2)
  const clipped = await convertPage(`${words(720, 'A page of words')} q 60 590 65 30 re W n ${label(72, 600, 'Number: 12345')} Q`)
  assert.match(clipped, /Number/)
  assert.doesNotMatch(clipped, /345/, 'And part of one that’s cut off')
  // Words that can't be seen, over a shape and over a logo.
  const secret = `${words(700, 'Seen')} BT 3 Tr /F 12 Tf 72 300 Td (Secret) Tj ET`
  assert.doesNotMatch(await convertPage(`0.8 0.9 1 rg 0 0 m 612 0 l 0 700 l h f${secret}`), /Secret/)
  const logo = `q 90 0 0 20 72 600 cm /Im Do Q BT 3 Tr /F 12 Tf 74 604 Td (Secret) Tj ET 0 Tr${words(700, 'Seen')}`
  assert.doesNotMatch(await convertPage(logo), /Secret/)
  assert.equal(media, 1, 'The logo stays')
  console.log('PASS a page never becomes a picture of its words')

  // Ligatures: one PDFium only knows the code of, and one with a space put on its second half.
  const widths = Array.from({ length: 126 }, (_, i) => (i === 31 ? 278 : 600)).join(' ')
  const joined = `5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica/FirstChar 1/LastChar 126/Widths[${widths}]/Encoding<</Type/Encoding/BaseEncoding/WinAnsiEncoding/Differences[1/f_f_i/fi]>>>>endobj`
  const ligatures = await convertPage('BT /F 12 Tf 72 600 Td (An o\\001cial page of words) Tj 0 -40 Td [(Our )(\\002)325( )-47(ndings and the rest)] TJ 0 -40 Td [(Statistics of)325( )-47(Education)] TJ ET', '', [joined])
  assert.match(ligatures, /An official page/, 'A ligature is the letters in its name')
  assert.match(ligatures, /Our findings and/, 'A space on top of one is no gap')
  assert.match(ligatures, /Statistics of Education/, 'But one on top of a letter is')
  // One whose ToUnicode has only its last letter, as Ghostscript writes them: its name and width tell.
  const cmap = '1 begincodespacerange <00><ff> endcodespacerange 2 beginbfrange <01><01><0068> <20><7e><0020> endbfrange'
  const shortened = [joined.replace('/f_f_i/fi', '/T_h').replace('[600', '[1100').replace('>>endobj', '/ToUnicode 8 0 R>>endobj'), `8 0 obj<</Length ${cmap.length}>>stream\n${cmap}\nendstream endobj`]
  assert.match(await convertPage('BT /F 12 Tf 72 600 Td (\\001e path is the other) Tj ET', '', shortened), /The path is the other/)
  // A drawing with too many words on it for a figure is drawn behind them.
  const curves = [120, 300, 480, 660].map((y) => `0 0 1 RG 2 w 20 ${y} m 200 ${y + 200} 400 ${y - 200} 590 ${y} c S`).join(' ')
  const prose = Array.from({ length: 24 }, (_, i) => words(520 - i * 15, 'A line of the text that goes on over all of the drawing that is behind it')).join('')
  assert.match(await convertPage(curves + prose), /goes on over all/)
  assert.equal(media, 1, 'The drawing is there')
  // TeX's font of large signs, which has a bracket at 0 and a sum where others have X.
  const signs = '5 0 obj<</Type/Font/Subtype/Type1/BaseFont/CMEX10/FirstChar 0/LastChar 88/Widths[' + '600 '.repeat(89) + ']/Encoding<</Type/Encoding/Differences[0/parenleftbig/parenrightbig 88/summationdisplay]>>>>endobj'
  assert.match((await convertPage('BT /F 12 Tf 72 600 Td (\\000X\\001) Tj ET', '', [signs])).replaceAll(' ', ''), /\(∑\)/, 'Large signs are themselves')

  const field = (rest) => `7 0 obj<</Type/Annot/Subtype/Widget/T(Field)/Rect[80 660 400 690]/DA(/F 12 Tf 0 g)${rest}>>endobj`
  const form = (rest) => convertPage(words(720, 'A form'), '/Annots[7 0 R]', [field(rest)])
  assert.match(await form('/FT/Tx/F 4/V(Seen)'), /Seen/)
  assert.doesNotMatch(await form('/FT/Tx/F 2/V(Secret)'), /Secret/, 'A hidden field stays hidden')
  assert.doesNotMatch(await form('/FT/Tx/F 32/V(Secret)'), /Secret/)
  const outside = field('/FT/Tx/F 4/V(Secret)').replace('80 660 400 690', '700 660 1000 690')
  assert.doesNotMatch(await convertPage(words(720, 'A form'), '/Annots[7 0 R]', [outside]), /Secret/, 'So does one off the page')
  assert.match(await form('/FT/Ch/Ff 131072/F 4/Opt[[(US)(United States)][(CA)(Canada)]]/V(CA)'), /Canada/, 'What a list shows, not its code')
  assert.match(await form('/FT/Ch/Ff 2097152/F 4/Opt[(First)(Second)(Third)]/V[(First)(Third)]/I[0 2]'), /First, Third/, 'Everything picked')
  // A box is ticked when it's drawn ticked, whatever else the file says.
  const looks = ['8 0 obj<</Type/XObject/Subtype/Form/BBox[0 0 320 30]/Length 25>>stream\n0 0 m 30 30 l 0 30 l h f  \nendstream endobj', '9 0 obj<</Type/XObject/Subtype/Form/BBox[0 0 320 30]/Length 1>>stream\n \nendstream endobj']
  const box = (state, value) => convertPage(words(720, 'A form'), '/Annots[7 0 R]', [field(`/FT/Btn/F 4/V/${value}/AS/${state}/AP<</N<</Yes 8 0 R/Off 9 0 R>>>>`), ...looks])
  assert.match(await box('Yes', 'Off'), /☒/)
  assert.doesNotMatch(await box('Off', 'Yes'), /☒/)
  // One the page's edge cuts is what can be seen of it.
  const cut = field('/FT/Tx/F 4/V(Secret)').replace('80 660 400 690', '500 660 1000 690')
  assert.doesNotMatch(await convertPage(words(720, 'A form'), '/Annots[7 0 R]', [cut]), /Secret/)
  const drawn = (said) => ['8 0 obj<</Type/XObject/Subtype/Form/BBox[0 0 320 30]/Resources<</Font<</F 5 0 R>>>>', `BT /F 12 Tf 4 10 Td (${said}) Tj ET`]
  const stale = async (rest, said) => { const [head, body] = drawn(said); return convertPage(words(720, 'A form'), '/Annots[7 0 R]', [field(`${rest}/AP<</N 8 0 R>>`), `${head}/Length ${body.length}>>stream\n${body}\nendstream endobj`]) }
  const answer = await stale('/FT/Tx/Ff 1/F 4/V(Secret)', 'Visible answer')
  assert.match(answer, /Visible answer/, 'And what it’s drawn with, over what the file says is in it')
  assert.doesNotMatch(answer, /Secret/)
  const written = await stale('/FT/Tx/F 4/V(Jane)', 'John) Tj ET 1 g 0 0 200 30 re f 0 g BT /F 12 Tf 4 10 Td (Jane')
  assert.doesNotMatch(written, /John/, 'An answer written over isn’t there')
  console.log('PASS form fields say what the page shows')

  const look = (drawing) => `8 0 obj<</Type/XObject/Subtype/Form/BBox[0 0 220 60]/Resources<</Font<</F 5 0 R>>/ExtGState<</Clear<</ca 0>>>>>>/Length ${drawing.length}>>stream\n${drawing}\nendstream endobj`
  const mark = (rest, drawing) => convertPage(words(720, 'A page'), '/Annots[7 0 R]', [`7 0 obj<</Type/Annot/Rect[80 600 300 660]${rest}/AP<</N 8 0 R>>>>endobj`, look(drawing)])
  const typed = (said, before = '') => `${before} BT 0 g /F 12 Tf 4 40 Td (${said}) Tj ET`
  const note = (said) => `/Subtype/FreeText/F 4/DA(/Helv 12 Tf 0 g)/Contents(${said})`
  assert.match(await mark(note('Typed on it'), typed('Typed on it')), /Typed on it/, 'Text typed on a page is text')
  assert.equal(media, 0)
  const shown = await mark(note('Secret'), typed('Approved'))
  assert.match(shown, /Approved/, 'What it shows counts, not what it says')
  assert.doesNotMatch(shown, /Secret/)
  assert.doesNotMatch(await mark(note('Secret'), `${typed('Secret')} 0 0 220 60 re f`), /Secret/, 'Painted over')
  assert.equal(media, 1)
  assert.doesNotMatch(await mark(note('Secret'), `q 0 0 2 2 re W n ${typed('Secret')} Q`), /Secret/, 'Or cut off')
  assert.doesNotMatch(await mark(note('Secret'), typed('Secret', '/Clear gs')), /Secret/, 'What can’t be seen stays so')
  // Where a drawing has its corner makes no difference.
  const moved = (cover) => convertPage(words(720, 'A page'), '/Annots[7 0 R]', [`7 0 obj<</Type/Annot/Rect[80 600 300 660]${note('Private')}/AP<</N 8 0 R>>>>endobj`, look(`BT 0 g /F 12 Tf 304 540 Td (Private) Tj ET ${cover}`).replace('/BBox[0 0 220 60]', '/BBox[300 500 520 560]')])
  assert.match(await moved(''), /Private/)
  assert.doesNotMatch(await moved('300 500 220 60 re f'), /Private/)
  assert.doesNotMatch(await moved('0 G 24 w 300 544 m 520 544 l S'), /Private/, 'Nor what covers it')
  // Another mark over it, and a tick box drawn unlike what the file says.
  const under = [`7 0 obj<</Type/Annot/Rect[80 600 300 660]${note('Private')}/AP<</N 8 0 R>>>>endobj`, look(typed('Private')), '9 0 obj<</Type/Annot/Subtype/Square/F 4/Rect[70 590 310 670]/AP<</N 10 0 R>>>>endobj', '10 0 obj<</Type/XObject/Subtype/Form/BBox[0 0 240 80]/Length 21>>stream\n0 g 0 0 240 80 re f  \nendstream endobj']
  assert.match(await convertPage(words(720, 'A page'), '/Annots[7 0 R]', under.slice(0, 2)), /Private/)
  assert.doesNotMatch(await convertPage(words(720, 'A page'), '/Annots[7 0 R 9 0 R]', under), /Private/)
  assert.equal(media, 1, 'Both are in one picture')
  const square = '1 0 0 rg 10 10 200 40 re f'
  await mark('/Subtype/Stamp/F 1', square)
  assert.equal(media, 1, 'A stamp is there')
  await mark('/Subtype/Stamp/F 2', square)
  assert.equal(media, 0, 'But not a hidden one')
  console.log('PASS typed text and stamps come along')

  assert.ok(!logs.some((line) => line.startsWith('[pageerror]')), logs.join('\n'))
  console.log('PASS PDF opens as an editable Word document, and a note exports to PDF and Word')
} finally {
  await browser.close()
}

