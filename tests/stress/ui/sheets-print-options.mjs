// What a sheet's page setup says about how things look on paper: colors, errors, comments and pictures. And
// the sheet shows where its pages end once someone has changed something about them.
import { launch, start, check, done } from './harness.mjs'

const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  await page.evaluate(async () => {
    const e = window.__sheets
    await e.loadCommands()
    const run = (cmd) => e.run({ sheet: 0, ...cmd })
    run({ cmd: 'paste', range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: Array.from({ length: 70 }, (_, r) => `item${r}\t${r}`).join('\n') })
    run({ cmd: 'input', row: 1, col: 2, text: '=1/0' })
    run({ cmd: 'format', range: { r0: 0, c0: 0, r1: 0, c1: 1 }, patch: { fill: '#ff0000', color: '#0000ff' } })
    run({ cmd: 'addChart', range: { r0: 0, c0: 0, r1: 5, c1: 1 }, kind: 'column' })
    e.comment(0, { do: 'add', row: 3, col: 1, note: true, author: 'Ana', text: 'Check this one' })
  })
  const view = page.locator('.view[data-active="true"]')
  const setup = (patch) => page.evaluate((patch) => window.__sheets.run({ cmd: 'pageSetup', sheet: 0, patch }), patch)
  /** The pages the print panel would get, each as what it says, and what its colors and pictures are. */
  const printed = () => page.evaluate(async () => {
    const root = document.getElementById('print-root')
    const pages = await new Promise((resolve) => {
      window.print = () => resolve([...root.querySelectorAll('.print-page')].map((p) => ({ text: p.textContent, html: p.innerHTML, svgs: p.querySelectorAll('svg').length, colors: [...new Set([...p.querySelectorAll('span')].map((s) => getComputedStyle(s).color))] })))
      void window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId).print()
    })
    return pages
  })

  const usual = await printed()
  check('errors, colors and charts print as they show', usual[0].text.includes('#DIV/0!') && /#ff0000|255, ?0, ?0/.test(usual[0].html) && usual[0].colors.includes('rgb(0, 0, 255)') && usual[0].svgs > 0 && !usual.some((p) => p.text.includes('Check this one')), usual[0].colors.join(' '))
  await setup({ blackAndWhite: true, errors: 'dashes', comments: 'atEnd', draft: true })
  const plain = await printed()
  check('errors print as dashes', plain[0].text.includes('--') && !plain[0].text.includes('#DIV/0!'))
  check('text prints black, without fills', !/#ff0000|255, ?0, ?0/.test(plain[0].html) && plain[0].colors.every((c) => c === 'rgb(0, 0, 0)'), plain[0].colors.join(' '))
  check('a draft has no charts', plain.every((p) => !p.svgs))
  check('comments are listed on a page at the end', plain.length === usual.length + 1 && /Cell: B4/.test(plain.at(-1).text) && /Ana: ?Check this one/.test(plain.at(-1).text), plain.at(-1).text)
  await setup({ draft: false })
  const gray = await printed()
  const hues = [...gray[0].html.matchAll(/#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})\b/gi)].filter(([, r, g, b]) => r !== g || g !== b)
  check('charts print in gray', gray[0].svgs > 0 && !hues.length, hues.slice(0, 3).map((m) => m[0]).join(' '))

  const pdf = await page.evaluate(async () => {
    const { convert, PdfEngine, pdfText } = await window.__loadPdfOcrTestApi()
    window.__fake.savePath = '/options.pdf'
    await convert.convertAndDeliver(window.__workspace.useWorkspace.getState().activeId, 'pdf', 'save')
    const reader = await PdfEngine.create()
    try {
      const { pages } = await reader.call('open', [new Uint8Array(window.__fake.files.get('/options.pdf')).buffer, ''])
      const out = []
      for (const p of pages) out.push(pdfText.textOf(pdfText.buildPageText(await reader.call('glyphs', [p.key]), [], p.width, p.height)))
      return out
    } finally {
      reader.destroy()
    }
  })
  check('a PDF comes out the same', pdf.length === gray.length && pdf[0].includes('--') && !pdf[0].includes('#DIV/0!') && /Check this one/.test(pdf.at(-1)), `${pdf.length} pages, ${pdf.at(-1).slice(0, 80)}`)

  // Printing shows where pages end, and the menu hides it.
  const ends = view.locator('.sg-break.own')
  await ends.first().waitFor({ state: 'attached' })
  check('the sheet shows where its pages end', (await ends.count()) >= 1)
  await view.getByRole('button', { name: 'Page setup' }).click()
  await view.getByRole('button', { name: 'Page breaks' }).click()
  if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT })
  await page.getByRole('menuitem', { name: 'Hide where pages end', exact: true }).click()
  await ends.first().waitFor({ state: 'detached' })
  check('and hides it, which the file keeps', await page.evaluate(() => window.__sheets.pageSetup(0).showBreaks === false))
} finally {
  await done(browser, logs)
}
