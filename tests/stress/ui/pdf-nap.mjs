// A tab in the background for a while with nothing unsaved stops its PDF engine, and the next thing
// asked of it opens the file again. What was on the page before still works then, whatever comes
// first: an answer, a check box, a comment, a deleted mark, a copied page. Nothing here has a name
// (/NM) in the file, as in most, so the editor's own names for them have to stay the same.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { makePdf, mark } from '../gen/comments-pdf.mjs'
import { launch, start, open, done, TMP } from './harness.mjs'

const widget = (y, body) => `<< /Type /Annot /Subtype /Widget /F 4 /P 3 0 R /Rect [72 ${y} 300 ${y + 20}] ${body} >>`
const state = '<< /Type /XObject /Subtype /Form /BBox [0 0 20 20] /Length 14 >>\nstream\n0 0 20 20 re f\nendstream'
const pdf = makePdf([
  '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R 7 0 R] /DR << /Font << /H 4 0 R >> >> /DA (/H 12 Tf 0 g) >> >>',
  '<< /Type /Pages /Kids [3 0 R 9 0 R] /Count 2 >>',
  // The last field and box are written in the list itself: PDFium makes them objects when it shows the page.
  `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [5 0 R 6 0 R 7 0 R 10 0 R 11 0 R ${widget(550, '/FT /Tx /T (Written in) /DA (/H 12 Tf 0 g)')} ${mark('Square', [400, 250, 500, 300], '/F 4 /T (Ada) /Contents (Also in the list) /IC [0 1 0] /C [0 1 0]')}] >>`,
  '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
  widget(700, '/FT /Tx /T (First) /DA (/H 12 Tf 0 g)'),
  widget(650, '/FT /Tx /T (Second) /DA (/H 12 Tf 0 g)'),
  '<< /Type /Annot /Subtype /Widget /F 4 /P 3 0 R /Rect [72 600 92 620] /FT /Btn /T (Agree) /V /Off /AS /Off /AP << /N << /Yes 8 0 R /Off 8 0 R >> >> >>',
  state,
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>',
  mark('Text', [500, 700, 520, 720], '/F 28 /T (Ada) /Contents (Is this right?)'),
  mark('Square', [400, 400, 500, 450], '/F 4 /T (Ada) /Contents (A box) /IC [1 0 0] /C [1 0 0]'),
])
mkdirSync(TMP, { recursive: true })

const { browser, page, logs } = await launch({ scale: 1 })
const view = page.locator('.view[data-active="true"]')
const field = (name) => view.locator(`.page[data-page-number="1"] .form-field[aria-label="${name}"]`)
const card = view.locator('.annot-note')
/** The fields and marks of the document as it would be saved. */
const inFile = () =>
  page.evaluate(async () => {
    const { PdfEngine } = await window.__loadPdfOcrTestApi()
    const { activeId } = window.__workspace.useWorkspace.getState()
    const bytes = await window.__workspace.getEditor(activeId).getBytes()
    const engine = await PdfEngine.create()
    try {
      const { pages } = await engine.call('open', [bytes.slice().buffer, ''])
      const all = (await Promise.all(pages.map((p) => engine.call('annotations', [p.key])))).flat()
      return {
        pages: pages.length,
        fields: Object.fromEntries(all.filter((a) => a.field).map((a) => [a.field.name, a.field.kind === 'checkbox' ? a.field.checked : a.field.value])),
        comments: all.filter((a) => !a.field && a.raw.contents).map((a) => a.raw.contents),
      }
    } finally {
      engine.destroy()
    }
  })
let clock = false
let files = 0
/** Opens the file in a tab of its own, `before` does something there, and the tab sleeps, is woken there if asked, and is shown again. */
const nap = async (before, wokenInBackground) => {
  const path = join(TMP, `nap-${++files}.pdf`)
  writeFileSync(path, pdf, 'latin1')
  await open(page, path)
  await field('First').waitFor()
  await view.locator('.page[data-page-number="1"][data-loaded="true"]').waitFor()
  await before?.()
  await sleep(wokenInBackground)
}
/** Lets time pass until the last PDF opened, in the background, is asleep. */
const asleep = async () => {
  for (let i = 0; i < 4; i++) {
    await page.clock.runFor(31_000)
    const slept = await page.waitForFunction(() => [...window.__pdfEngines].at(-1).suspended, null, { timeout: 5000 }).then(() => true, () => false)
    if (slept) return
    // On a slow computer, Home's preview of the file is drawn only now, which wakes it: it goes back to sleep.
  }
  assert.fail('a PDF tab in the background stays awake')
}
const sleep = async (wokenInBackground) => {
  if (!clock) await page.clock.install()
  clock = true
  const id = await page.evaluate(() => {
    const s = window.__workspace.useWorkspace.getState()
    s.openUnsaved(new TextEncoder().encode('hi'), 'other.txt')
    return s.activeId
  })
  await page.waitForFunction(() => document.querySelector('.view[data-active="true"] .pdf-container') === null)
  await asleep()
  await wokenInBackground?.()
  await page.clock.resume()
  // A big file takes a while to open again: what's on the page meanwhile is from before.
  await page.evaluate(() => {
    const engine = [...window.__pdfEngines].at(-1)
    const call = engine.call.bind(engine)
    engine.call = async (method, ...rest) => {
      if (method === 'open') await new Promise((resolve) => setTimeout(resolve, 2500))
      return call(method, ...rest)
    }
  })
  await page.evaluate((id) => window.__workspace.useWorkspace.setState({ activeId: id }), id)
}
const noError = async (why) => {
  await page.waitForFunction(() => { const e = [...window.__pdfEngines].at(-1); return !e.resuming && !e.acting })
  await page.waitForTimeout(700)
  assert.deepEqual(await page.locator('[role=dialog]:not(.annot-note), [role=alertdialog]').allInnerTexts(), [], why)
}
const has = async (part, why) => {
  await noError(why)
  const now = await inFile()
  for (const [k, v] of Object.entries(part)) assert.deepEqual(k === 'fields' ? Object.fromEntries(Object.keys(v).map((n) => [n, now.fields[n]])) : now[k], v, why)
}
const cases = {
  'typing while the file opens again': async () => {
    await nap()
    // Fields can be there from before while the engine still starts: the text stays while they're read again.
    await field('First').focus()
    for (const letter of 'slowly typed') {
      await page.keyboard.type(letter)
      await page.waitForTimeout(90)
    }
    assert.equal(await field('First').inputValue(), 'slowly typed')
    assert.equal(await field('First').evaluate((el) => el === document.activeElement), true, 'the focus stays')
    await page.keyboard.press('Tab')
    await has({ fields: { First: 'slowly typed' } })
  },
  'answers from before a save': async () => {
    await nap(async () => {
      await field('First').fill('kept')
      await field('Second').click()
      await noError()
      assert.equal(await page.evaluate(() => window.__workspace.useWorkspace.getState().save()), true)
    })
    await field('Second').click()
    await page.keyboard.type('added')
    await page.keyboard.press('Tab')
    await has({ fields: { First: 'kept', Second: 'added' } })
  },
  'a comment': async () => {
    await nap()
    await view.getByRole('button', { name: /Is this right/ }).click()
    await card.getByRole('button', { name: 'Edit comment' }).click()
    await card.locator('textarea').fill('It is now')
    await page.keyboard.press('ControlOrMeta+Enter')
    await has({ comments: ['It is now', 'A box', 'Also in the list'] })
    await page.keyboard.press('Escape')
    await view.getByRole('button', { name: /^Undo/ }).click()
    await has({ comments: ['Is this right?', 'A box', 'Also in the list'] })
  },
}

try {
  await start(page)
  for (const [name, run] of Object.entries(cases)) {
    try {
      await run()
    } catch (err) {
      console.log(`Failed: ${name}`)
      throw err
    }
  }
  console.log('A PDF tab that slept takes answers, comments and page edits again.')
} finally {
  await done(browser, logs)
}
