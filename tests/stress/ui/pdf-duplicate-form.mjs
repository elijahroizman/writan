// A duplicated page's form fields work like the ones they were copied from: each shows the answer
// typed in it, on screen and in the saved file, belongs to the form, and leaves the other alone. Its
// comments keep their own popups.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { init as initPdfium } from '@embedpdf/pdfium'
import { makePdf, mark, marksIn } from '../gen/comments-pdf.mjs'
import { launch, start, open, done, TMP } from './harness.mjs'

const { decodeString, entries, get, parse, refOf } = await import('../../../src/editors/pdf/engine/relink.ts')

const widget = (y, body) => `<< /Type /Annot /Subtype /Widget /F 4 /P 3 0 R /Rect [72 ${y} 300 ${y + 20}] ${body} >>`
const on = '<< /Type /XObject /Subtype /Form /BBox [0 0 20 20] /Length 14 >>\nstream\n0 0 20 20 re f\nendstream'
const off = '<< /Type /XObject /Subtype /Form /BBox [0 0 20 20] /Length 0 >>\nstream\n\nendstream'
const button = (x, name) => `<< /Type /Annot /Subtype /Widget /F 4 /P 3 0 R /Parent 9 0 R /AS /Off /Rect [${x} 400 ${x + 20} 420] /AP << /N << /${name} 12 0 R /Off 13 0 R >> >> >>`
const pdf = makePdf([
  '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R 8 0 R 9 0 R] /DR << /Font << /H 4 0 R >> >> /DA (/H 12 Tf 0 g) >> >>',
  '<< /Type /Pages /Kids [3 0 R 14 0 R] /Count 2 >>',
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [5 0 R 7 0 R 8 0 R 10 0 R 11 0 R 15 0 R 16 0 R] >>',
  '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
  // A field and where it shows in one object, as most files have it, and in two.
  widget(700, '/FT /Tx /T (Together) /DA (/H 12 Tf 0 g)'),
  '<< /FT /Tx /T (Apart) /DA (/H 12 Tf 0 g) /Kids [7 0 R] >>',
  widget(600, '/Parent 6 0 R'),
  widget(500, '/FT /Tx /T (Answered) /V (was here) /DA (/H 12 Tf 0 g)'),
  '<< /FT /Btn /Ff 49152 /T (Pick) /V /Off /Kids [10 0 R 11 0 R] >>',
  button(72, 'A'),
  button(172, 'B'),
  on,
  off,
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [17 0 R 18 0 R] >>',
  mark('Text', [500, 700, 520, 720], '/F 28 /T (Ada) /Contents (With a form) /Popup 16 0 R'),
  mark('Popup', [612, 600, 792, 720], '/Parent 15 0 R'),
  mark('Text', [500, 700, 520, 720], '/F 28 /T (Ada) /Contents (Without one) /Popup 18 0 R'),
  mark('Popup', [612, 600, 792, 720], '/Parent 17 0 R'),
])
mkdirSync(TMP, { recursive: true })
const file = join(TMP, 'duplicate-form.pdf')
writeFileSync(file, pdf, 'latin1')

/** Two pages: `Both` on each of them, its list of boxes an object of its own, and a note whose popup is in page 1's list itself. */
const across = makePdf([
  '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 9 0 R] /DR << /Font << /H 10 0 R >> >> /DA (/H 12 Tf 0 g) >> >>',
  '<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>',
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [6 0 R 11 0 R << /Type /Annot /Subtype /Popup /Rect [612 600 792 720] /Parent 11 0 R >>] >>',
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [7 0 R 9 0 R] >>',
  '<< /FT /Tx /T (Both) /DA (/H 12 Tf 0 g) /Kids 8 0 R >>',
  widget(700, '/Parent 5 0 R'),
  widget(700, '/Parent 5 0 R'),
  '[6 0 R 7 0 R]',
  widget(600, '/FT /Tx /T (Second page) /V (a secret) /DA (/H 12 Tf 0 g)'),
  '<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>',
  mark('Text', [500, 700, 520, 720], '/F 28 /T (Ada) /Contents (Popup in the list)'),
])
/** One page whose field is one object with its box, which PDFium copies by itself. */
const simple = makePdf([
  '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] /DR << /Font << /H 5 0 R >> >> /DA (/H 12 Tf 0 g) >> >>',
  '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R] >>',
  widget(700, '/FT /Tx /T (Name) /DA (/H 12 Tf 0 g)'),
  '<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>',
])
/** The same, but its form also has a `Name_2` that's on no page. */
const ghost = makePdf([
  '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 6 0 R] /DR << /Font << /H 5 0 R >> >> /DA (/H 12 Tf 0 g) >> >>',
  '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R] >>',
  widget(700, '/FT /Tx /T (Name) /DA (/H 12 Tf 0 g)'),
  '<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>',
  widget(700, '/FT /Tx /T (Name_2) /V (on no page) /DA (/H 12 Tf 0 g)'),
])
/** Its field sits under one that has no name. */
const nameless = makePdf([
  '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] /DR << /Font << /H 5 0 R >> >> /DA (/H 12 Tf 0 g) >> >>',
  '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [6 0 R] >>',
  '<< /FT /Tx /DA (/H 12 Tf 0 g) /Kids [6 0 R] >>',
  '<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>',
  widget(700, '/T (Kid) /Parent 4 0 R'),
])
/** A check box on two pages. */
const box = (on) => `<< /Type /Annot /Subtype /Widget /F 4 /P ${on} 0 R /Parent 5 0 R /AS /Off /Rect [72 700 92 720] /AP << /N << /Yes 8 0 R /Off 9 0 R >> >> >>`
const spanning = makePdf([
  '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R] >> >>',
  '<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>',
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [6 0 R] >>',
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [7 0 R] >>',
  '<< /FT /Btn /T (Tick) /V /Off /Kids [6 0 R 7 0 R] >>',
  box(3),
  box(4),
  on,
  off,
])
const plain = makePdf(['<< /Type /Catalog /Pages 2 0 R >>', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>'])
/** The page's text is in a font only the page tree names, in an object of its own or in place. */
const inherits = (own) => {
  const text = 'BT /T 40 Tf 72 300 Td (MMMMMM) Tj ET'
  return makePdf([
    '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R] /DR << /Font << /H 7 0 R >> >> /DA (/H 12 Tf 0 g) >> >>',
    `<< /Type /Pages /Kids [3 0 R] /Count 1 /Resources ${own ? '8 0 R' : '<< /Font << /T 7 0 R >> >>'} >>`,
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Annots [6 0 R 9 0 R] >>',
    `<< /Length ${text.length} >>\nstream\n${text}\nendstream`,
    '<< /FT /Tx /T (Apart) /DA (/H 12 Tf 0 g) /Kids [6 0 R] >>',
    widget(700, '/Parent 5 0 R'),
    '<< /Type /Font /Subtype /Type1 /BaseFont /Courier-Bold >>',
    '<< /Font << /T 7 0 R >> >>',
    mark('Highlight', [72, 500, 272, 520], '/F 4 /T (Ada) /Contents (No drawing) /C [1 1 0] /QuadPoints [72 520 272 520 72 500 272 500]'),
  ])
}
const simpleFile = join(TMP, 'duplicate-simple.pdf')
writeFileSync(simpleFile, simple, 'latin1')

/** The form's fields by name, with their answers and how many boxes each has, and whether a page has every box. */
function formOf(bytes) {
  const p = parse(bytes)
  const form = p.resolve(get(p.catalog, 'AcroForm'))
  const onPages = new Set(p.pages().flatMap((n) => p.listOf(get(p.dictOf(n), 'Annots'))))
  const out = {}
  for (const n of p.listOf(get(form, 'Fields'))) {
    const d = p.dictOf(n)
    const kids = get(d, 'Kids') ? p.listOf(get(d, 'Kids')) : [n]
    out[p.nameOf(n)] = [decodeString(get(d, 'V')?.text.trim() ?? '()'), kids.length, kids.every((k) => onPages.has(k))]
  }
  const under = {}
  for (const n of onPages) {
    const d = p.dictOf(n)
    if (get(d, 'Parent') && get(d, 'T')) under[p.nameOf(n)] = decodeString(get(d, 'V')?.text.trim() ?? '()')
  }
  return { fields: out, under, fonts: [...entries(p.resolve(get(p.resolve(get(form, 'DR')) ?? { text: '<<>>', mask: '<<>>' }, 'Font')) ?? { text: '<<>>', mask: '<<>>' }).keys()] }
}

const { browser, page, logs } = await launch({
  scale: 1,
  init: () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } })),
})
const view = page.locator('.view[data-active="true"]')
const on1 = (n) => view.locator(`.page[data-page-number="${n}"]`)
const duplicate = async (n, pages) => {
  // Adding a page scrolls to it, which can come after the jump: go again until it stays.
  const there = view.locator('.block, section', { hasText: `Page ${n}` }).first()
  for (let tries = 0; tries < 10; tries++) {
    await view.getByLabel('Page number').fill(String(n))
    await page.keyboard.press('Enter')
    await page.waitForTimeout(300)
    if (await there.count()) break
  }
  await there.waitFor()
  await view.getByRole('button', { name: 'Duplicate', exact: true }).click()
  await view.locator('.canvas-bar').getByText(`/ ${pages}`, { exact: true }).waitFor()
}
const type = async (n, nth, words) => {
  const field = on1(n).locator('input.form-field.text').nth(nth)
  await field.focus()
  await page.keyboard.press('Control+a')
  await page.keyboard.type(words)
  await page.keyboard.press('Tab')
}
/** What the fields on a page hold, and how much each text field has drawn in it. */
const fields = (n) =>
  page.evaluate(async (n) => {
    const engine = [...window.__pdfEngines].at(-1)
    while (engine.drawing) await engine.drawing
    const key = Number(document.querySelector(`.view[data-active="true"] .page[data-page-number="${n}"] .text-layer`).dataset.key)
    const out = {}
    for (const a of (await engine.call('annotations', [key])).filter((a) => a.field)) {
      const drawn = await engine.call('render', [key, 2, a.box])
      const canvas = new OffscreenCanvas(drawn.width, drawn.height)
      const g = canvas.getContext('2d')
      for (const band of drawn.bands) band.image ? g.drawImage(band.image, 0, band.y) : g.putImageData(new ImageData(new Uint8ClampedArray(band.data), drawn.width, band.height), 0, band.y)
      const px = g.getImageData(0, 0, drawn.width, drawn.height).data
      let ink = 0
      for (let i = 0; i < px.length; i += 4) if (px[i] < 100 && px[i + 3] > 100) ink++
      const { name, value, kind, checked } = a.field
      if (kind === 'radio') (out[name] ??= []).push([checked, ink > 0])
      else out[name] = [value, ink > 0]
    }
    return out
  }, n)
const until = async (n, want, why) => {
  let now
  for (let tries = 0; tries < 60; tries++) {
    now = await fields(n)
    if (JSON.stringify(now) === JSON.stringify(want)) return
    await page.waitForTimeout(100)
  }
  assert.deepEqual(now, want, why)
}

try {
  await start(page)
  await open(page, file)
  await on1(1).locator('.form-field').first().waitFor()
  await type(1, 0, 'before')
  await duplicate(1, 3)
  await on1(2).locator('.form-field').first().waitFor()

  const first = { Together: ['before', true], Apart: ['', false], Answered: ['was here', true], Pick: [[false, false], [false, false]] }
  const second = { Together_2: ['before', true], Apart_2: ['', false], Answered_2: ['was here', true], Pick_2: [[false, false], [false, false]] }
  await until(2, second, 'the copy starts with the answers there were')
  await type(2, 0, 'copy')
  // Letters that need a font are drawn on the copy, whose fields the first page has by other names.
  await type(2, 1, 'Привет')
  await on1(2).locator('.form-field.toggle').nth(1).click()
  Object.assign(second, { Together_2: ['copy', true], Apart_2: ['Привет', true], Pick_2: [[false, false], [true, true]] })
  await until(2, second, 'the copy shows what’s typed in it')
  await until(1, first, 'and the first page doesn’t')
  await type(1, 1, 'mine')
  first.Apart = ['mine', true]
  await until(1, first, 'nor the other way round')
  await until(2, second)

  // In the file, every field is in the form, with its answer and drawing.
  const bytes = Uint8Array.from(await page.evaluate(async () => [...new Uint8Array(await [...window.__pdfEngines].at(-1).call('save', []))]))
  const p = parse(bytes)
  const form = p.resolve(get(p.catalog, 'AcroForm'))
  const listed = p.listOf(get(form, 'Fields'))
  const answers = Object.fromEntries(listed.map((n) => [p.nameOf(n), get(p.dictOf(n), 'V')?.text.trim()]))
  const said = (name) => decodeString(answers[name] ?? '')
  assert.deepEqual(Object.keys(answers).sort(), ['Answered', 'Answered_2', 'Apart', 'Apart_2', 'Pick', 'Pick_2', 'Together', 'Together_2'])
  assert.deepEqual([said('Together'), said('Together_2'), said('Apart'), said('Apart_2'), said('Answered_2')], ['before', 'copy', 'mine', 'Привет', 'was here'])
  assert.equal(answers.Pick_2, '/B')
  const pages = p.pages()
  for (const [i, of] of [[0, listed.slice(0, 4)], [1, listed.slice(4)]]) {
    for (const n of p.listOf(get(p.dictOf(pages[i]), 'Annots'))) {
      const d = p.dictOf(n)
      if (!/\/Widget/.test(d.mask)) continue
      const parent = refOf(get(d, 'Parent'))
      assert.ok(of.includes(parent || n), `widget ${n} on page ${i + 1} is in the form`)
      if (parent) assert.ok(p.listOf(get(p.dictOf(parent), 'Kids')).includes(n), 'and its field knows it')
      assert.ok(get(d, 'AP') || parent === 0 || i === 0, 'and it’s drawn')
    }
  }

  // Undo takes the copy away with its fields; duplicating again works as before.
  for (let i = 0; i < 1; i++) await view.getByRole('button', { name: /^Undo/ }).click()
  await view.locator('.canvas-bar').getByText('/ 2', { exact: true }).waitFor()
  await until(1, first, 'the first page is as it was')
  await view.getByRole('button', { name: /^Redo/ }).click()
  await view.locator('.canvas-bar').getByText('/ 3', { exact: true }).waitFor()

  // Comments' popups are their own, on a page with a form and one without.
  await duplicate(3, 4)
  const now = Uint8Array.from(await page.evaluate(async () => [...new Uint8Array(await [...window.__pdfEngines].at(-1).call('save', []))]))
  for (const i of [0, 1, 2, 3]) {
    const marks = marksIn(now, i)
    const [note, mine] = [...marks].find(([, m]) => m.Subtype === '/Text')
    assert.equal(parseInt(marks.get(parseInt(mine.Popup)).Parent), note, `page ${i + 1}: the popup is this note’s`)
  }
  // Straight through the engine: each step on a freshly opened file, and what's saved at the end.
  const run = async (file, steps) =>
    Uint8Array.from(
      await page.evaluate(
        async ([file, others, steps]) => {
          const engine = [...window.__pdfEngines].at(-1)
          const bytes = (s) => Uint8Array.from(s, (c) => c.charCodeAt(0)).buffer
          let { pages } = await engine.call('open', [bytes(file), ''])
          let token
          for (const [method, at, extra] of steps) {
            const key = pages[at]?.key
            if (method === 'duplicate') pages = (await engine.call('duplicate', [key])).pages
            else if (method === 'delete') ({ pages, token } = await engine.call('deletePages', [[key]]))
            else if (method === 'restore') pages = await engine.call('restorePages', [token])
            else if (method === 'insert') pages = (await engine.call('insertPdfs', [at, [{ name: 'other.pdf', bytes: bytes(others[extra]) }]])).pages
            else if (method === 'type') {
              const field = (await engine.call('annotations', [key])).find((a) => a.field)
              await engine.call('setField', [key, field.raw, { text: extra }])
            }
          }
          return [...new Uint8Array(await engine.call('save', []))]
        },
        [file, { across, simple }, steps],
      ),
    )
  // Only the copied page's box comes along, and a popup in the list itself doesn't break the file.
  let saved = formOf(await run(across, [['duplicate', 0], ['type', 1, 'copy']]))
  assert.deepEqual(saved.fields, { Both: ['', 2, true], 'Second page': ['a secret', 1, true], Both_2: ['copy', 1, true] })
  saved = formOf(await run(plain, [['insert', 1, 'across']]))
  assert.deepEqual(saved.fields.Both, ['', 2, true])
  // A name the form has for a field that's on no page isn't used either.
  saved = formOf(await run(ghost, [['duplicate', 0], ['type', 1, 'copy'], ['duplicate', 0]]))
  assert.deepEqual(saved.fields, { Name: ['', 1, true], Name_2: ['on no page', 1, false], Name_3: ['copy', 1, true], Name_4: ['', 1, true] })
  // Fields brought back by an undo are in the form again, and the old ones aren't, however they're stored.
  saved = formOf(await run(across, [['type', 0, 'before'], ['delete', 0], ['restore'], ['type', 0, 'after'], ['duplicate', 0], ['type', 1, 'copy'], ['delete', 1], ['restore'], ['type', 1, 'copy after']]))
  assert.deepEqual(saved.fields, { Both: ['after', 2, true], 'Second page': ['a secret', 1, true], Both_2: ['copy after', 1, true] })
  // A box on another page that shows the same field follows one on a page that came back.
  const ticks = await page.evaluate(async (file) => {
    const engine = [...window.__pdfEngines].at(-1)
    let { pages } = await engine.call('open', [Uint8Array.from(file, (c) => c.charCodeAt(0)).buffer, ''])
    const { token } = await engine.call('deletePages', [[pages[1].key]])
    pages = await engine.call('restorePages', [token])
    const read = async () => {
      const out = []
      for (const { key } of pages) out.push((await engine.call('annotations', [key])).find((a) => a.field))
      return out
    }
    const [first] = await read()
    await engine.call('setField', [pages[0].key, first.raw, { checked: true }])
    await engine.call('drawField', [pages[0].key, first.raw])
    const saved = [...new Uint8Array(await engine.call('save', []))]
    return { checked: (await read()).map((a) => a.field.checked), saved }
  }, spanning)
  assert.deepEqual(ticks.checked, [true, true])
  assert.equal(Buffer.from(ticks.saved).toString('latin1').match(/\/AS\s*\/Yes/g).length, 2, 'both boxes are ticked in the file')
  saved = formOf(await run(nameless, [['duplicate', 0], ['type', 1, 'copy']]))
  assert.deepEqual(saved.under, { Kid: '', Kid_2: 'copy' })
  // A deleted page's answers stay out of the file.
  const kept = await run(across, [['type', 1, 'gone too'], ['delete', 1], ['duplicate', 0]])
  assert.deepEqual(Object.keys(formOf(kept).fields).sort(), ['Both', 'Both_2'])
  assert.ok(formOf(kept).fields.Both_2[2] && !Buffer.from(kept).includes('a secret'))
  // A copy of an inserted page keeps its form's fonts once the page it's from is gone.
  for (const from of ['simple', 'across']) {
    saved = formOf(await run(plain, [['insert', 1, from], ['duplicate', 1], ['delete', 1]]))
    assert.deepEqual(saved.fonts, ['H'], `${from}: its fonts are in the form`)
  }

  // What a page inherits comes along, copied or taken out into a file, also from an encrypted one.
  const lock = async (text) => {
    const pdfium = await initPdfium()
    pdfium.PDFiumExt_Init()
    const { wasmExports: x } = pdfium.pdfium
    const bytes = Buffer.from(text, 'latin1')
    const ptr = x.malloc(bytes.length)
    pdfium.pdfium.HEAPU8.set(bytes, ptr)
    const doc = pdfium.FPDF_LoadMemDocument(ptr, bytes.length, '')
    assert.ok(pdfium.EPDF_SetEncryption(doc, '', 'owner', 0xfffffffc))
    const writer = pdfium.PDFiumExt_OpenFileWriter()
    assert.ok(pdfium.PDFiumExt_SaveAsCopy(doc, writer))
    const size = pdfium.PDFiumExt_GetFileWriterSize(writer)
    const out = x.malloc(size)
    pdfium.PDFiumExt_GetFileWriterData(writer, out, size)
    return Buffer.from(pdfium.pdfium.HEAPU8.slice(out, out + size)).toString('latin1')
  }
  for (const own of [true, false]) {
    for (const file of [inherits(own), await lock(inherits(own))]) {
      const { drawn, saved: bytes } = await page.evaluate(async (file) => {
        const engine = [...window.__pdfEngines].at(-1)
        const open = async (bytes) => (await engine.call('open', [bytes, ''])).pages
        const ink = async (key) => {
          const { bands } = await engine.call('render', [key, 1, { x: 72, y: 450, w: 200, h: 60 }])
          let n = 0
          for (const band of bands) {
            const canvas = new OffscreenCanvas(200, band.height)
            const g = canvas.getContext('2d')
            band.image ? g.drawImage(band.image, 0, 0) : g.putImageData(new ImageData(new Uint8ClampedArray(band.data), 200, band.height), 0, 0)
            const px = g.getImageData(0, 0, 200, band.height).data
            for (let i = 0; i < px.length; i += 4) if (px[i] < 100 && px[i + 3] > 100) n++
          }
          return n
        }
        const bytes = Uint8Array.from(file, (c) => c.charCodeAt(0))
        const pages = await open(bytes.slice().buffer)
        const first = await ink(pages[0].key)
        const copy = (await engine.call('duplicate', [pages[0].key])).pages
        const second = await ink(copy[1].key)
        const saved = [...new Uint8Array(await engine.call('save', []))]
        const out = await engine.call('extract', [[copy[0].key]])
        return { drawn: [first, second, await ink((await open(out))[0].key)], saved }
      }, file)
      assert.ok(drawn[0] > 500 && drawn.every((n) => n === drawn[0]), `the text shows on the page, its copy and alone in a file: ${drawn}`)
      if (!file.includes('/Encrypt')) {
        const highlight = [...marksIn(Uint8Array.from(bytes), 1).values()].find((m) => m.Subtype === '/Highlight')
        assert.equal(highlight.AP, undefined, 'a copied mark without a drawing gets none')
      }
    }
  }

  // After a crash the copy's fields have the names they had, also when a save knew them before.
  await open(page, simpleFile)
  await on1(1).locator('.form-field').first().waitFor()
  await duplicate(1, 2)
  await page.evaluate(() => {
    const s = window.__workspace.useWorkspace.getState()
    return s.save(s.activeId)
  })
  await view.getByLabel('Page number').fill('2')
  await page.keyboard.press('Enter')
  await view.locator('.block, section', { hasText: 'Page 2' }).first().waitFor()
  await view.getByRole('button', { name: 'Delete', exact: true }).click()
  await view.locator('.canvas-bar').getByText('/ 1', { exact: true }).waitFor()
  await duplicate(1, 2)
  await on1(2).locator('.form-field').first().waitFor()
  await type(2, 0, 'typed on the copy')
  await until(2, { Name_2: ['typed on the copy', true] })
  await page.waitForTimeout(1500)
  await page.reload()
  await on1(2).locator('.form-field').first().waitFor()
  assert.equal(await page.getByText('PDF recovery was incomplete').count(), 0)
  await until(2, { Name_2: ['typed on the copy', true] }, 'the answer is back after a crash')
  await until(1, { Name: ['', false] })
  // Redo brings back the very page undo took away, with its answers: as it was saved, the tab has
  // nothing to save, and what's typed after that is kept, also through a crash.
  const redoFile = join(TMP, 'duplicate-redo.pdf')
  writeFileSync(redoFile, simple, 'latin1')
  const dirty = () =>
    page.evaluate(() => {
      const s = window.__workspace.useWorkspace.getState()
      return s.tabs.find((t) => t.id === s.activeId).dirty
    })
  const press = async (name, pages) => {
    await view.getByRole('button', { name }).click()
    await view.locator('.canvas-bar').getByText(`/ ${pages}`, { exact: true }).waitFor()
  }
  const jump = async (n) => {
    await view.getByLabel('Page number').fill(String(n))
    await page.keyboard.press('Enter')
    await view.locator('.block, section', { hasText: `Page ${n}` }).first().waitFor()
  }
  /** Saves, and returns the form in the file. */
  const saveForm = async (path) => {
    await page.evaluate(() => {
      const s = window.__workspace.useWorkspace.getState()
      return s.save(s.activeId)
    })
    return formOf(Uint8Array.from(await page.evaluate((p) => [...window.__fake.files.get(p)], path))).fields
  }
  await open(page, redoFile)
  await on1(1).locator('.form-field').first().waitFor()
  await view.locator('.canvas-bar').getByText('/ 1', { exact: true }).waitFor()
  await duplicate(1, 2)
  await on1(2).locator('.form-field').first().waitFor()
  await type(2, 0, 'old')
  await until(2, { Name_2: ['old', true] })
  assert.deepEqual(await saveForm(redoFile), { Name: ['', 1, true], Name_2: ['old', 1, true] })
  await press(/^Undo/, 1)
  await press(/^Redo/, 2)
  await on1(2).locator('.form-field').first().waitFor()
  await until(2, { Name_2: ['old', true] }, 'redo brings the answer back')
  // Deleting the first page and undoing that leaves both pages' fields working, in the file too.
  await jump(1)
  await view.getByRole('button', { name: 'Delete', exact: true }).click()
  await view.locator('.canvas-bar').getByText('/ 1', { exact: true }).waitFor()
  await press(/^Undo/, 2)
  await on1(1).locator('.form-field').first().waitFor()
  await type(1, 0, 'first')
  await type(2, 0, 'second')
  await until(1, { Name: ['first', true] })
  await until(2, { Name_2: ['second', true] })
  assert.deepEqual(await saveForm(redoFile), { Name: ['first', 1, true], Name_2: ['second', 1, true] })
  assert.equal(await dirty(), false)
  // Back past the duplicate, and to it again, though the page it's a copy of is another one by now.
  await press(/^Undo/, 1)
  await press(/^Redo/, 2)
  await on1(2).locator('.form-field').first().waitFor()
  await until(2, { Name_2: ['second', true] })
  await type(2, 0, 'after the redo')
  await until(2, { Name_2: ['after the redo', true] })
  await page.waitForTimeout(1800)
  await page.reload()
  await on1(2).locator('.form-field').first().waitFor()
  assert.equal(await page.getByText('PDF recovery was incomplete').count(), 0)
  await until(2, { Name_2: ['after the redo', true] }, 'the answer typed after the redo is back')
  await until(1, { Name: ['first', true] })

  // Many fields, and one without a drawing: showing the page adds an object, so a copy made again after
  // a crash has its fields under other numbers. Each answer comes back in the field it was typed in.
  const many = 20
  const crowded = join(TMP, 'duplicate-many.pdf')
  writeFileSync(crowded, makePdf([
    `<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [${Array.from({ length: many }, (_, i) => `${6 + i} 0 R`).join(' ')}] /DR << /Font << /H 4 0 R >> >> /DA (/H 12 Tf 0 g) >> >>`,
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [${Array.from({ length: many }, (_, i) => `${6 + i} 0 R`).join(' ')}] >>`,
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
    '<< /Type /XObject /Subtype /Form /BBox [0 0 228 20] /Length 0 >>\nstream\n\nendstream',
    ...Array.from({ length: many }, (_, i) => widget(740 - i * 30, `/FT /Tx /T (F${i}) /DA (/H 12 Tf 0 g) ${i ? '/AP << /N 5 0 R >>' : ''}`)),
  ]), 'latin1')
  await open(page, crowded)
  await on1(1).locator('.form-field').first().waitFor()
  await view.getByRole('button', { name: 'Duplicate', exact: true }).click()
  await on1(2).locator('.form-field').nth(4).waitFor()
  const typed = () => on1(2).locator('.form-field').evaluateAll((all) => all.filter((el) => el.value).map((el) => `${el.getAttribute('aria-label')}=${el.value}`))
  for (const i of [0, 4]) {
    await on1(2).locator('.form-field').nth(i).fill(`typed in ${i}`)
    await on1(2).locator('.form-field').nth(i).press('Tab')
  }
  await page.waitForTimeout(2500)
  await page.reload()
  await on1(2).locator('.form-field').first().waitFor()
  await page.waitForTimeout(800)
  assert.deepEqual(await typed(), ['F0_2=typed in 0', 'F4_2=typed in 4'], 'after a crash')
  console.log('Fields on a duplicated page show and keep their own answers.')
} finally {
  await done(browser, logs)
}
