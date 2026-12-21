// Presenting and printing first leave text editing, so the empty bullet under the caret stays out of both.
import { ENGINE, launch, start, check, done } from './harness.mjs'

const countBullets = (text) => (text.match(/•/g) ?? []).length

const { browser, page, logs } = await launch({ tauri: false })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.getByRole('textbox', { name: 'Slide', exact: true }).waitFor()
  await page.waitForFunction(() => window.__slides?.slides?.length === 2)
  const run = (command) => page.evaluate((cmd) => window.__slides.run(cmd), command)
  const editing = () => page.evaluate(() => window.__slides.state.editing)
  const editorBulletCount = () => page.evaluate(() => (document.querySelector('.deck-stage .slide-surface')?.textContent.match(/•/g) ?? []).length)

  await run({ cmd: 'insertTextBox' })
  const box = await page.evaluate(() => window.__slides.elements.at(-1)?.id)
  await run({ cmd: 'beginEdit', id: Number(box), x: null, y: null })
  await run({ cmd: 'insertText', text: 'First' })
  await run({ cmd: 'bullets', kind: 'bullet' })
  await run({ cmd: 'enter' })
  await page.waitForFunction(() => (document.querySelector('.deck-stage .slide-surface')?.textContent.match(/•/g) ?? []).length === 2)
  check('the caret shows the empty second bullet while editing', (await editing()) === box && (await editorBulletCount()) === 2)

  const text = await page.evaluate(async () => {
    const { convert, PdfEngine, pdfText } = await window.__loadPdfOcrTestApi()
    const ws = window.__workspace.useWorkspace.getState()
    const tab = ws.tabs.find((t) => t.id === ws.activeId)
    const pdf = await convert.tabToPdf(tab)
    const reader = await PdfEngine.create()
    try {
      const { pages: [first] } = await reader.call('open', [pdf.buffer, ''])
      const glyphs = await reader.call('glyphs', [first.key])
      return pdfText.textOf(pdfText.buildPageText(glyphs, [], first.width, first.height))
    } finally {
      reader.destroy()
    }
  })
  check('PDF export omits the empty bullet', text.includes('First') && countBullets(text) === 1, text)
  check('PDF export keeps the caret and empty bullet in the editor', (await editing()) === box && (await editorBulletCount()) === 2)

  const printed = await page.evaluate(async () => {
    const originalPrint = window.print
    let snapshot = null
    window.print = () => {
      snapshot = {
        editing: window.__slides.state.editing,
        pages: document.querySelectorAll('#print-root .pptx-print-page').length,
        texts: [...document.querySelectorAll('#print-root .pptx-print-page .slide-surface')].map((el) => el.textContent ?? ''),
      }
    }
    try {
      const ws = window.__workspace
      const id = ws.useWorkspace.getState().activeId
      await ws.getEditor(id)?.print?.()
      window.dispatchEvent(new Event('afterprint'))
    } finally {
      window.print = originalPrint
    }
    return snapshot
  })
  check('printing leaves text editing', printed?.editing === null && (await editing()) === null, JSON.stringify({ snapshot: printed?.editing, after: await editing() }))
  check('printing does not render the empty caret bullet', printed?.pages === 2 && countBullets(printed?.texts?.[0] ?? '') === 1, `bullets=${countBullets(printed?.texts?.[0] ?? '')}, pages=${printed?.pages}`)

  await run({ cmd: 'beginEdit', id: Number(box), x: null, y: null })
  await run({ cmd: 'moveCaret', to: 'end', extend: false })
  await page.waitForFunction(() => (document.querySelector('.deck-stage .slide-surface')?.textContent.match(/•/g) ?? []).length === 2)
  await page.evaluate(() => {
    const ws = window.__workspace
    ws.getEditor(ws.useWorkspace.getState().activeId)?.actions?.['pptx.present']?.()
  })
  await page.locator('.present .slide-surface').first().waitFor()
  const presented = await page.evaluate(() => ({
    editing: window.__slides.state.editing,
    text: [...document.querySelectorAll('.present .slide-surface')].at(-1)?.textContent ?? '',
  }))
  check('presenting leaves text editing', presented.editing === null, JSON.stringify(presented.editing))
  check('presenting does not render the empty caret bullet', countBullets(presented.text) === 1, `bullets=${countBullets(presented.text)}`)
  // WebKit can consume Escape before it reaches the slideshow during cleanup.
  if (ENGINE === 'webkit') await page.locator('.present').dispatchEvent('keydown', { key: 'Escape' })
  else await page.keyboard.press('Escape')
  await page.locator('.present').waitFor({ state: 'detached' })
} finally {
  await done(browser, logs)
}
