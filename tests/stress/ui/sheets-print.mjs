// A workbook's page setup is what its PDF and its printed pages follow: paper, scale, page breaks,
// repeated rows and columns, headers and footers.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, check, done, TMP } from './harness.mjs'

const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  const saved = await page.evaluate(() => {
    const e = window.__sheets
    const text = (label, rows, cols) => Array.from({ length: rows }, (_, r) => Array.from({ length: cols }, (_, c) => `${label}${r}_${c}`).join('\t')).join('\n')
    const fill = (sheet, label, rows, cols) => e.run({ cmd: 'paste', sheet, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: text(label, rows, cols) })
    fill(0, 'a', 60, 12)
    e.run({ cmd: 'addSheet' })
    fill(1, 'b', 90, 16)
    e.run({ cmd: 'addSheet' })
    fill(2, 'd', 30, 5)
    e.run({ cmd: 'addSheet' })
    fill(3, 'c', 30, 4)
    return [...e.save()]
  })
  const zip = await JSZip.loadAsync(new Uint8Array(saved))
  const patch = async (part, change) => zip.file(part, change(await zip.file(part).async('string')))
  const margins = '<pageMargins left="0.5" right="0.5" top="1" bottom="1" header="0.4" footer="0.4"/>'
  const setup = (xml, before, after) => {
    const end = `${margins}${after}`
    const bare = xml.replace(/<pageMargins[^>]*\/>/, '')
    return (before ? bare.replace(/(<worksheet[^>]*>)(<sheetPr[^>]*\/>)?/, `$1${before}`) : bare).replace('</sheetData>', `</sheetData>${end}`)
  }
  // A4 across, at 80%, with a break after row 20 and one after column E, and row 1 and column A on each page.
  await patch('xl/worksheets/sheet1.xml', (xml) => setup(xml, '', '<pageSetup paperSize="9" scale="80" orientation="landscape"/><headerFooter><oddHeader>&amp;L&amp;A&amp;R&amp;"Arial,Bold"Budget</oddHeader><oddFooter>&amp;CPage &amp;P of &amp;N</oddFooter></headerFooter><rowBreaks count="1" manualBreakCount="1"><brk id="20" max="16383" man="1"/></rowBreaks><colBreaks count="1" manualBreakCount="1"><brk id="5" max="1048575" man="1"/></colBreaks>'))
  await patch('xl/worksheets/sheet2.xml', (xml) => setup(xml, '<sheetPr><pageSetUpPr fitToPage="1"/></sheetPr>', '<pageSetup orientation="portrait" fitToHeight="0"/>'))
  await patch('xl/workbook.xml', (xml) => xml.replace(/<definedNames>[^]*<\/definedNames>|(?=<calcPr)|(?=<\/workbook>)/, '<definedNames><definedName name="_xlnm.Print_Titles" localSheetId="0">Sheet1!$A:$A,Sheet1!$1:$1</definedName><definedName name="_xlnm.Print_Area" localSheetId="2">Sheet3!$A$1:$B$30,Sheet3!$D$1:$E$5</definedName></definedNames>'))
  mkdirSync(TMP, { recursive: true })
  const path = join(TMP, 'page-setup.xlsx')
  writeFileSync(path, await zip.generateAsync({ type: 'nodebuffer' }))
  await open(page, path)
  await page.waitForFunction(() => window.__sheets?.sheets.length === 4 && window.__sheets.pageSetup(0).own)

  /** The size and text of each page of a PDF. */
  const read = (bytes) => page.evaluate(async (bytes) => {
    const { PdfEngine, pdfText } = await window.__loadPdfOcrTestApi()
    const reader = await PdfEngine.create()
    try {
      const { pages } = await reader.call('open', [new Uint8Array(bytes).buffer, ''])
      const out = []
      for (const p of pages) {
        const text = pdfText.textOf(pdfText.buildPageText(await reader.call('glyphs', [p.key]), [], p.width, p.height))
        out.push({ size: [Math.round(p.width), Math.round(p.height)].join('x'), words: text.split(/\s+/).filter(Boolean) })
      }
      return out
    } finally {
      reader.destroy()
    }
  }, [...bytes])
  const exported = async () => {
    const bytes = await page.evaluate(async () => {
      const { convert } = await window.__loadPdfOcrTestApi()
      const { activeId } = window.__workspace.useWorkspace.getState()
      window.__fake.savePath = '/setup.pdf'
      await convert.convertAndDeliver(activeId, 'pdf', 'save')
      return [...window.__fake.files.get('/setup.pdf')]
    })
    return read(bytes)
  }
  const cells = (p, label) => p.words.filter((w) => new RegExp(`^${label}\\d+_\\d+$`).test(w))
  /** Checks the pages of the first sheet, whatever they came from. */
  const first = (from, pages, total) => {
    check(`${from}: the first sheet is on A4 on its side`, pages.slice(0, 4).every((p) => p.size === '842x595'), pages.map((p) => p.size).join(' '))
    const whole = Array.from({ length: 60 }, (_, r) => Array.from({ length: 12 }, (_, c) => `a${r}_${c}`)).flat()
    const parts = [[0, 20, 0, 5], [20, 60, 0, 5], [0, 20, 5, 12], [20, 60, 5, 12]]
    const wanted = parts.map(([r0, r1, c0, c1]) => whole.filter((w) => {
      const [r, c] = w.slice(1).split('_').map(Number)
      return ((r >= r0 && r < r1) || r === 0) && ((c >= c0 && c < c1) || c === 0)
    }))
    // 40 rows and the repeated one don't fit under each other at 80%.
    const shown = [0, 1, 2, 3].map((k) => pages.filter((p) => {
      const has = cells(p, 'a')
      const [r0, r1, c0, c1] = parts[k]
      return has.includes(`a${r0 || r1 - 1}_${c0 || c1 - 1}`) || has.includes(`a${r1 - 1}_${c1 - 1}`)
    }).flatMap((p) => cells(p, 'a')))
    check(`${from}: pages break where they should, with the first row and column on each`, wanted.every((w, k) => new Set(shown[k]).size === w.length && w.every((c) => shown[k].includes(c))), shown.map((s) => new Set(s).size).join())
    const of = pages.filter((p) => cells(p, 'a').length)
    check(`${from}: each says its sheet and number`, of.every((p, i) => p.words.includes('Sheet1') && p.words.includes('Budget') && p.words.join(' ').includes(`Page ${i + 1} of ${total}`)), of.map((p) => p.words.slice(-4).join(' ')).join(' | '))
    return of.length
  }

  const pdf = await exported()
  const count = first('PDF', pdf, pdf.length)
  const second = pdf.filter((p) => cells(p, 'b').length)
  check('PDF: a sheet that fits its width is one page wide, upright', second.length === 2 && second.every((p) => p.size === '612x792') && cells(second[0], 'b').includes('b0_15'), second.map((p) => `${p.size} ${cells(p, 'b').length}`).join())
  check('PDF: each print area is on a page of its own', pdf.filter((p) => cells(p, 'd').length).map((p) => cells(p, 'd').length).join() === '60,10')
  check('PDF: one with no page setup has it all', cells(pdf.at(-1), 'c').length === 120)

  // An accent takes the other way to a PDF, which must come out the same.
  await page.evaluate(() => window.__sheets.run({ cmd: 'input', sheet: 3, row: 40, col: 0, text: 'é' }))
  const other = await exported()
  check('PDF: the same on the slower way', other.length === pdf.length && other.slice(0, -1).every((p, i) => p.size === pdf[i].size && p.words.toSorted().join() === pdf[i].words.toSorted().join()))

  // Printing is of the open sheet.
  await page.evaluate(() => {
    window.__sheets.run({ cmd: 'select', sheet: 0, anchor: [0, 0], focus: [0, 0] })
    window.__printed = new Promise((r) => (window.print = r))
  })
  await page.locator('.view[data-active="true"] .sg-input').first().focus()
  await page.keyboard.press((await page.evaluate(() => /Mac/.test(navigator.platform))) ? 'Meta+p' : 'Control+p')
  await page.evaluate(() => window.__printed)
  if (browser.browserType().name() === 'chromium') {
    const printed = await read(await page.pdf({ preferCSSPageSize: true, printBackground: true }))
    check('printing makes the same pages', first('print', printed, count) === count && printed.length === count, `${printed.length} ${count}`)
  }
  await page.evaluate(() => window.dispatchEvent(new Event('afterprint')))
  check('and leaves nothing behind', await page.evaluate(() => document.getElementById('print-root').childElementCount === 0))
} finally {
  await done(browser, logs)
}
