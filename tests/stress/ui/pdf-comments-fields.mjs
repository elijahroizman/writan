// An answer only draws its field's place on the page again. A comment that's changed or deleted on
// that page meanwhile, a layer that's switched, and a duplicated page's own fields all have to show
// right around it: also when the answer waits for a font.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { makePdf, mark } from '../gen/comments-pdf.mjs'
import { launch, start, open, done, TMP } from './harness.mjs'

const layers = '/OC /R BDC 1 0 0 rg 100 100 150 40 re f EMC\n/OC /B BDC 0 0 1 rg 250 100 150 40 re f EMC'
const pdf = makePdf([
  '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [8 0 R] /DA (/Helv 18 Tf 0 g) /DR << /Font << /Helv 9 0 R >> >> >> /OCProperties << /OCGs [6 0 R 7 0 R] /D << /OFF [7 0 R] /Order [6 0 R 7 0 R] >> >> >>',
  '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 300] /Contents 5 0 R /Annots [8 0 R 4 0 R] /Resources << /Properties << /R 6 0 R /B 7 0 R >> >> >>',
  mark('Highlight', [380, 130, 480, 170], '/F 4 /T (Ada) /Contents (Over the corner) /C [0 1 0] /QuadPoints [380 170 480 170 380 130 480 130]'),
  `<< /Length ${layers.length} >>\nstream\n${layers}\nendstream`,
  '<< /Type /OCG /Name (Red) >>',
  '<< /Type /OCG /Name (Blue) >>',
  '<< /Type /Annot /Subtype /Widget /FT /Tx /T (Name) /F 4 /P 3 0 R /DA (/Helv 18 Tf 0 g) /Rect [100 100 400 140] >>',
  '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>',
])
mkdirSync(TMP, { recursive: true })
const file = join(TMP, 'comments-fields.pdf')
writeFileSync(file, pdf, 'latin1')

const { browser, page, logs } = await launch({
  scale: 1,
  init: () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } })),
})
const view = page.locator('.view[data-active="true"]')
/** What a page shows: each layer under the field, the highlight outside it, and ink in the field. */
const look = (number) =>
  page.evaluate((number) => {
    const c = document.querySelector(`.view[data-active="true"] .page[data-page-number="${number}"] canvas.page-base`)
    if (!c) return null
    const k = c.width / 612
    const count = (x, y, w, h, is) => {
      const d = c.getContext('2d').getImageData(Math.round(x * k), Math.round((300 - y - h) * k), Math.round(w * k), Math.round(h * k)).data
      let n = 0
      for (let i = 0; i < d.length; i += 4) if (is(d[i], d[i + 1], d[i + 2])) n++
      return n
    }
    return {
      red: count(102, 102, 146, 36, (r, g, b) => r > 200 && g < 60 && b < 60) > 100,
      blue: count(252, 102, 120, 36, (r, g, b) => b > 200 && r < 60 && g < 60) > 100,
      green: count(410, 145, 60, 20, (r, g, b) => g > 200 && r < 60 && b < 60) > 100,
      ink: count(102, 102, 270, 36, (r, g, b) => r < 60 && g < 60 && b < 60) > 20,
    }
  }, number)
const shows = async (number, want, why) => {
  let now
  for (let tries = 0; tries < 80; tries++) {
    now = await look(number)
    if (JSON.stringify(now) === JSON.stringify(want)) return
    await page.waitForTimeout(100)
  }
  assert.deepEqual(now, want, `${why}, page ${number}`)
}
/** Still so a while later, once everything that waits for a pause is drawn. */
const stays = async (number, want, why) => {
  await shows(number, want, why)
  await page.waitForTimeout(1500)
  assert.deepEqual(await look(number), want, `${why}, a while later, page ${number}`)
}
const field = (number) => view.locator(`.page[data-page-number="${number}"] input.form-field`)
const answer = async (number, text) => {
  await field(number).fill(text)
  await field(number).blur()
}
const pick = async (number) => {
  await view.locator(`.page[data-page-number="${number}"]`).getByRole('button', { name: /Over the corner/ }).focus()
  await page.keyboard.press('Enter')
  await view.locator('.annot-note').waitFor()
}

try {
  await start(page)
  await open(page, file)
  await field(1).waitFor()
  await shows(1, { red: true, blue: false, green: true, ink: false }, 'as the file opens')
  await view.getByRole('button', { name: 'Layers' }).click()
  await view.getByRole('switch', { name: 'Show Red' }).click()
  await view.getByRole('switch', { name: 'Show Blue' }).click()
  await shows(1, { red: false, blue: true, green: true, ink: false }, 'with the layers switched')

  // An answer whose drawing is held back, and a comment that goes and comes back meanwhile.
  await page.evaluate(() => {
    const engine = [...window.__pdfEngines].at(-1)
    const call = engine.call.bind(engine)
    const held = new Promise((resolve) => (window.__draw = resolve))
    engine.call = async (method, ...rest) => {
      if (method === 'drawText') await held
      return call(method, ...rest)
    }
  })
  await answer(1, 'Привет')
  await pick(1)
  await page.keyboard.press('Delete')
  await view.locator('.annot-note').waitFor({ state: 'detached' })
  // It can't be picked any more, before the answer is drawn.
  await view.getByRole('button', { name: /Over the corner/ }).waitFor({ state: 'detached', timeout: 5000 })
  await page.evaluate(() => window.__draw())
  await stays(1, { red: false, blue: true, green: false, ink: true }, 'the answer is drawn and the highlight gone')
  await view.getByRole('button', { name: /^Undo/ }).click()
  await stays(1, { red: false, blue: true, green: true, ink: true }, 'undo brings the highlight back')

  // A comment changed right after an answer, and the other way round.
  await answer(1, '')
  await pick(1)
  await view.locator('.annot-note').getByRole('button', { name: 'Edit comment' }).click()
  await view.locator('.annot-note textarea').fill('Over the corner, still')
  await page.keyboard.press('Control+Enter')
  await answer(1, 'first')
  await stays(1, { red: false, blue: true, green: true, ink: true }, 'an answer after an edited comment')
  await view.locator('.annot-note').getByText('Over the corner, still').waitFor()
  await page.keyboard.press('Escape')
  await view.getByRole('button', { name: /still/ }).waitFor()

  // The copy has a field of its own, and a comment of its own. Its layers aren't the document's, so
  // what a hidden one holds shows on it, as it always has: both are on here.
  await view.getByRole('switch', { name: 'Show Red' }).click()
  await stays(1, { red: true, blue: true, green: true, ink: true }, 'with both layers on')
  await view.getByRole('button', { name: 'Duplicate', exact: true }).click()
  await field(2).waitFor()
  await stays(2, { red: true, blue: true, green: true, ink: true }, 'the copy looks the same')
  await answer(2, '')
  await shows(2, { red: true, blue: true, green: true, ink: false }, 'an emptied copy')
  await stays(1, { red: true, blue: true, green: true, ink: true }, 'leaves the first page')
  await answer(2, 'Здравствуй')
  await pick(2)
  await page.keyboard.press('Delete')
  await stays(2, { red: true, blue: true, green: false, ink: true }, 'an answer and a deleted highlight on the copy')
  await answer(1, '')
  await stays(1, { red: true, blue: true, green: true, ink: false }, 'the first page changes alone')
  await stays(2, { red: true, blue: true, green: false, ink: true }, 'and the copy stays')
  assert.deepEqual([await field(1).inputValue(), await field(2).inputValue()], ['', 'Здравствуй'])
  console.log('Answers, comments, layers and copied pages all show right together.')
} finally {
  await done(browser, logs)
}
