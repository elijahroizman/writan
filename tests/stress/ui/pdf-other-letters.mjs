// Letters PDFium has no font for (Czech, Cyrillic, Arabic, Hebrew, Chinese), typed into form
// fields and with the Text tool: they must show, on screen and in the saved file, with a subset of
// the font embedded. An emoji keeps its value, and a letter no font has gets a message. An answer
// counts before it's drawn, so closing the tab while a font is still loading asks about it.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { inflateSync } from 'node:zlib'
import { launch, start, open, dialogText, TMP } from './harness.mjs'

/** Two pages, the second turned: single-line, multiline, comb, turned and list fields, and one field shown on both pages. */
function buildPdf() {
  const objects = []
  const add = (body) => objects.push(body)
  const da = '/DA (/Helv 12 Tf 0 g)'
  const widget = (rest, [x, y, w, h], page = 3) => add(`<< /Type /Annot /Subtype /Widget ${rest} ${da} /Rect [${x} ${y} ${x + w} ${y + h}] /P ${page} 0 R /F 4 >>`)
  add('')
  add('<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>')
  add('')
  add('')
  const font = add('<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>')
  const one = [
    widget('/FT /Tx /T (Plain)', [72, 700, 200, 20]),
    widget('/FT /Tx /T (Name) /MK << /BC [0 0 0] >>', [72, 660, 200, 20]),
    widget('/FT /Tx /T (Notes) /Ff 4096', [72, 580, 120, 60]),
    widget('/FT /Tx /T (Comb) /Ff 16777216 /MaxLen 10', [72, 540, 200, 20]),
    widget('/FT /Tx /T (Turned) /MK << /R 90 >>', [400, 540, 20, 160]),
    widget(`/FT /Ch /T (City) /Ff 131072 /Opt [(Oslo) <FEFF010C00650073006B00FD>]`, [72, 500, 200, 20]),
    widget('/FT /Tx /T (Emoji)', [72, 460, 200, 20]),
    widget('/FT /Tx /T (Pin) /Ff 8192', [72, 380, 200, 20]),
  ]
  const shared = objects.length + 1
  add('')
  const kids = [widget(`/Parent ${shared} 0 R`, [72, 420, 200, 20]), widget(`/Parent ${shared} 0 R`, [72, 700, 200, 20], 4)]
  objects[shared - 1] = `<< /FT /Tx /T (Shared) /Kids [${kids.map((k) => `${k} 0 R`).join(' ')}] >>`
  objects[0] = `<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [${[...one, shared].map((n) => `${n} 0 R`).join(' ')}] ${da} /DR << /Font << /Helv ${font} 0 R >> >> >> >>`
  objects[2] = `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [${[...one, kids[0]].map((n) => `${n} 0 R`).join(' ')}] >>`
  objects[3] = `<< /Type /Page /Parent 2 0 R /Rotate 90 /MediaBox [0 0 612 792] /Annots [${kids[1]} 0 R] >>`
  let out = '%PDF-1.7\n'
  const offsets = objects.map((o, i) => {
    const at = out.length
    out += `${i + 1} 0 obj\n${o}\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('')}`
  return Buffer.from(`${out}trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`, 'latin1')
}

mkdirSync(TMP, { recursive: true })
const file = join(TMP, 'other-letters.pdf')
writeFileSync(file, buildPdf())

const init = () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 1, kinds: {} } }))
const { browser, page, logs } = await launch({ init, scale: 1, viewport: { width: 1400, height: 1000 } })

/** Dark pixels in a display-space box of a page, drawn by the document's own engine. Pages go by their object numbers. */
const ink = (index, [x, y, w, h]) =>
  page.evaluate(
    async ([index, box]) => {
      const engine = [...window.__pdfEngines].at(-1)
      const bitmap = await engine.call('render', [[3, 4][index], 2, box])
      const canvas = new OffscreenCanvas(bitmap.width, bitmap.height)
      const c = canvas.getContext('2d')
      for (const band of bitmap.bands) c.drawImage(band.image, 0, band.y)
      const d = c.getImageData(0, 0, bitmap.width, bitmap.height).data
      let dark = 0
      for (let i = 0; i < d.length; i += 4) if (d[i] + d[i + 1] + d[i + 2] < 300) dark++
      return dark
    },
    [index, { x, y, w, h }],
  )
/** The box of a field in display points: [left, top, width, height]. */
const at = (x, y, w, h) => [x, 792 - y - h, w, h]
const PLACES = {
  Name: [0, at(72, 660, 200, 20)],
  Notes: [0, at(72, 580, 120, 60)],
  Comb: [0, at(72, 540, 200, 20)],
  Turned: [0, at(400, 540, 20, 160)],
  City: [0, at(72, 500, 200, 20)],
  Emoji: [0, at(72, 460, 200, 20)],
  Shared: [0, at(72, 420, 200, 20)],
  // The second page is turned a quarter, so its points swap.
  'Shared, page 2': [1, [700, 72, 20, 200]],
  'Text tool': [0, [320, 280, 200, 30]],
  'Text tool, turned page': [1, [320, 280, 200, 30]],
}

try {
  await start(page)
  await open(page, file)
  await page.waitForSelector('.pdf-pages canvas')
  const field = (name) => page.getByLabel(name, { exact: true }).first()
  const type = async (name, text) => {
    await field(name).fill(text)
    await field(name).blur()
  }
  const settled = (check, what) => page.waitForFunction(check, null, { timeout: 15000 }).catch(() => assert.fail(what))

  // Nothing but Latin loads neither the fonts nor the exporter.
  const loaded = []
  page.on('request', (r) => /NotoSans|Liberation|office_pdf|textDrawing/.test(r.url()) && loaded.push(r.url()))
  await type('Plain', 'Zoë “Smith” – €5')
  await page.waitForTimeout(500)
  assert.deepEqual(loaded, [], 'Latin text loads no fonts')

  await type('Name', 'Łukasz Čapek')
  await type('Notes', 'Иванов Пётр Сергеевич, улица Ленина')
  await type('Comb', 'Čšž')
  await type('Turned', 'Ωμέγα Čapek')
  await field('City').selectOption({ label: 'Český' })
  await type('Shared', 'Žofie')
  const onPage2 = page.locator('.page[data-page-number="2"]')
  await onPage2.evaluate((el) => el.scrollIntoView({ block: 'start' }))
  await settled(() => document.querySelector('.page[data-page-number="2"] .form-field')?.value === 'Žofie', 'a field on two pages shows its answer on both')
  await page.locator('.page[data-page-number="1"]').evaluate((el) => el.scrollIntoView({ block: 'start' }))
  // Answered on page 2, then on page 1: page 2 shows the new answer a moment later, and clicking its
  // field before or after that, without typing, doesn't bring the old one back.
  await onPage2.evaluate((el) => el.scrollIntoView({ block: 'center' }))
  const bothPages = await page.evaluate(async () => {
    const [one, two] = [1, 2].map((n) => document.querySelector(`.page[data-page-number="${n}"] .form-field[aria-label="Shared"]`))
    if (!one || !two) return 'not both in view'
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
    const answer = (el, text) => (el.focus(), (el.value = text), el.blur())
    const seen = []
    // The other page in view shows a new answer promptly.
    answer(one, 'Zdeňka')
    const from = performance.now()
    while (two.value !== 'Zdeňka' && performance.now() - from < 5000) await wait(10)
    seen.push(performance.now() - from < 900)
    for (const pause of [0, 2000]) {
      answer(two, 'Růžena')
      await wait(2000)
      answer(one, 'Żaneta')
      await wait(pause)
      two.focus()
      await wait(2000)
      two.blur()
      await wait(2000)
      seen.push(one.value, two.value)
    }
    return seen
  })
  assert.deepEqual(bothPages, [true, 'Żaneta', 'Żaneta', 'Żaneta', 'Żaneta'], 'looking at a field on another page doesn’t undo its answer')
  await type('Shared', 'Žofie')
  await page.locator('.page[data-page-number="1"]').evaluate((el) => el.scrollIntoView({ block: 'start' }))
  await page.waitForTimeout(1500)
  // Put in again, the same answer keeps its drawing, though PDFium has no font for it.
  const again = await page.evaluate(async () => {
    const engine = [...window.__pdfEngines].at(-1)
    const field = (await engine.call('annotations', [3])).find((a) => a.field?.name === 'Name')
    return engine.call('setField', [3, field.raw, { text: field.field.value }])
  })
  assert.equal(again, false, 'the same answer changes nothing')
  assert.ok((await ink(...PLACES.Name)) > 60, 'and still shows')
  // An answer is drawn over the picture of its page, only where its field is, and exactly as the whole page would be.
  // The whole page is drawn if a change comes while the one before is still being drawn. So each answer waits for the
  // last, and its letters, which are a second change, for the drawing without them.
  await page.evaluate(() => {
    const engine = [...window.__pdfEngines].at(-1)
    const call = engine.call
    window.__drawn = []
    let shown
    engine.call = async function (method, args, ...rest) {
      if (method === 'render' && args[0] === 3 && args[1] > 0.6) window.__drawn.push(args[2] ? 'field' : 'page')
      if (method === 'setField') shown = new Promise((resolve) => document.addEventListener('pagerendered', function on(e) {
        if (e.detail.key === 3) document.removeEventListener('pagerendered', on), resolve()
      }))
      if (method === 'drawText') await shown
      return call.call(this, method, args, ...rest)
    }
    window.__undrawn = async (name, text) => {
      const sheet = document.querySelector('.page[data-page-number="1"]')
      const value = (await call.call(engine, 'annotations', [3])).find((a) => a.field?.name === name).field.value
      if (value !== text || engine.drawingOn([3]) || sheet.dataset.loaded !== 'true') return 'on its way'
      const shown = sheet.querySelector('canvas.page-base')
      const scale = Number(getComputedStyle(sheet).getPropertyValue('--u')) * window.devicePixelRatio
      const bitmap = await call.call(engine, 'render', [3, scale, null])
      if (shown.width !== bitmap.width || shown.height !== bitmap.height) return 'another size'
      const whole = new OffscreenCanvas(bitmap.width, bitmap.height).getContext('2d')
      for (const band of bitmap.bands) whole.drawImage(band.image, 0, band.y)
      const [a, b] = [shown.getContext('2d'), whole].map((c) => c.getImageData(0, 0, shown.width, shown.height).data)
      return a.reduce((n, v, i) => n + (v !== b[i]), 0)
    }
  })
  const shows = async (name, text) => {
    const undrawn = await page.evaluate(async ([name, text]) => {
      const from = performance.now()
      for (;;) {
        const left = await window.__undrawn(name, text)
        if (!left || performance.now() - from > 15000) return left
        await new Promise((resolve) => setTimeout(resolve, 50))
      }
    }, [name, text])
    assert.equal(undrawn, 0, `“${text}” shows the same as in a drawing of the whole page`)
  }
  await shows('Shared', 'Žofie')
  await page.evaluate(() => void (window.__drawn.length = 0))
  for (const [name, text] of [['Notes', 'Smith, 7 Hill Road'], ['Notes', 'Чехов, улица Ленина'], ['Comb', 'Gjy']]) {
    await type(name, text)
    await shows(name, text)
  }
  await page.waitForTimeout(1000)
  const parts = await page.evaluate(() => {
    delete [...window.__pdfEngines].at(-1).call
    return [...new Set(window.__drawn)]
  })
  assert.deepEqual(parts, ['field'], 'an answer draws only its field')
  await type('Notes', 'Иванов Пётр Сергеевич, улица Ленина')
  await type('Comb', 'Čšž')
  // Latin letters again: neither page may keep the drawing made for the ones before.
  const drawnAs = () => Promise.all([ink(...PLACES.Shared), ink(...PLACES['Shared, page 2'])])
  const both = await drawnAs()
  await type('Shared', 'I')
  await page.waitForFunction(() => document.querySelector('.page[data-page-number="2"] .form-field')?.value === 'I')
  for (const [i, dark] of (await drawnAs()).entries()) assert.ok(dark > 0 && dark < both[i] / 3, `page ${i + 1} shows the new answer (${dark} of ${both[i]} dark pixels)`)
  await type('Shared', 'محمد علي דוד')
  for (const n of [1, 2]) {
    await page.getByRole('button', { name: 'Text', exact: true }).first().click()
    const sheet = page.locator(`.page[data-page-number="${n}"]`)
    await sheet.evaluate((el) => el.scrollIntoView({ block: 'start' }))
    const box = await sheet.boundingBox()
    const unit = box.width / (n === 1 ? 612 : 792)
    await page.mouse.click(box.x + 322 * unit, box.y + 295 * unit)
    await page.locator('.text-draft').waitFor()
    await page.waitForTimeout(100)
    await page.keyboard.insertText('Čapek Иванов')
    await page.keyboard.press('Escape')
    await page.locator('.text-draft').waitFor({ state: 'detached' })
  }
  await page.getByRole('button', { name: 'Select', exact: true }).first().click()
  // Undone and redone, a text box is drawn again.
  const note = PLACES['Text tool, turned page']
  const drawn = await ink(...note)
  const until = async (test, what) => {
    for (let i = 0; !test(await ink(...note)); i++) {
      assert.ok(i < 50, what)
      await page.waitForTimeout(100)
    }
  }
  await page.locator('.pdf-container').last().focus()
  await page.keyboard.press('ControlOrMeta+z')
  await until((dark) => dark === 0, 'undo takes the text box out')
  await page.keyboard.press('ControlOrMeta+Shift+z')
  await until((dark) => dark === drawn, 'redo draws it the same')
  assert.equal(await dialogText(page), null, 'every letter so far has a bundled font')

  // No font here has an emoji or this Chinese letter (the fake system_font has none).
  await type('Emoji', 'Zoë 😀山')
  await settled(() => document.querySelector('.dialog, [role=dialog], [role=alertdialog]'), 'a letter without a font gets a message')
  assert.match(await dialogText(page), /no font for “😀山”/)
  await page.getByRole('button', { name: 'OK' }).click()

  // A password keeps its emoji too, and still shows as dots.
  await type('Pin', '●●●')
  const PIN = [0, at(72, 380, 200, 20)]
  await page.waitForTimeout(500)
  const dots = await ink(...PIN)
  await type('Pin', 'a😀b')
  await page.waitForTimeout(500)
  const masked = await ink(...PIN)
  assert.ok(dots > 0 && masked === dots, `a password shows as dots (${masked} dark pixels, ${dots} for three)`)

  const measure = async () => Object.fromEntries(await Promise.all(Object.entries(PLACES).map(async ([name, [i, box]]) => [name, await ink(i, box)])))
  // A border without a width is a point wide.
  assert.ok((await ink(0, at(262, 658, 14, 24))) > 40, 'the field keeps its border')
  const before = await measure()
  for (const [name, dark] of Object.entries(before)) assert.ok(dark > 60, `${name} shows its text (${dark} dark pixels)`)

  await page.evaluate(() => {
    const w = window.__workspace.useWorkspace.getState()
    return w.save(w.activeId)
  })
  const saved = Buffer.from(await page.evaluate((f) => [...window.__fake.files.get(f)], file))
  writeFileSync(file.replace('.pdf', '-saved.pdf'), saved)
  const text = saved.toString('latin1')
  assert.ok(text.includes('+LiberationSans'), 'the font is embedded')
  assert.ok(text.includes('+NotoSansArabic'), 'the Arabic font is embedded')
  const sizes = [...text.matchAll(/\/Length1 (\d+)/g)].map((m) => Number(m[1]))
  assert.ok(sizes.length && sizes.every((n) => n < 40_000), `only the letters used are embedded (${sizes})`)
  assert.ok(saved.length < 200_000, `the file stays small (${saved.length})`)
  assert.ok(text.includes(Buffer.from('Zoë 😀', 'utf16le').swap16().toString('latin1')), 'the emoji keeps its value')
  assert.ok(text.includes(Buffer.from('a😀b', 'utf16le').swap16().toString('latin1')), 'and so does one in a password')
  // Readers find a drawing's fonts in its own resources: every form that sets a font has some.
  for (const m of text.matchAll(/<<([^]{0,2000}?)>>\s*stream\r?\n/g)) {
    if (!m[1].includes('/Subtype/Form') && !m[1].includes('/Subtype /Form')) continue
    const length = Number(/\/Length (\d+)/.exec(m[1])?.[1])
    const bytes = saved.subarray(m.index + m[0].length, m.index + m[0].length + length)
    const content = m[1].includes('FlateDecode') ? inflateSync(bytes).toString('latin1') : bytes.toString('latin1')
    if (/ Tf\b/.test(content)) assert.match(m[1], /\/Font/, 'a drawing with text has its fonts')
  }

  const flat = Buffer.from(await page.evaluate(async () => [...new Uint8Array(await [...window.__pdfEngines].at(-1).call('flatten', []))]))
  writeFileSync(file.replace('.pdf', '-flat.pdf'), flat)
  assert.ok(flat.includes('+LiberationSans'), 'the flattened copy has the fonts')

  // The same, read back from the file.
  await page.evaluate(() => {
    const w = window.__workspace.useWorkspace.getState()
    return w.closeTab(w.activeId)
  })
  await page.waitForFunction(() => window.__pdfEngines.size === 0)
  await open(page, file)
  await page.waitForSelector('.pdf-pages canvas')
  assert.deepEqual(await measure(), before, 'the saved file draws the same')

  // An answer counts as soon as it's in, before the font for it has loaded: closing the tab asks, and
  // what's kept for a crash has it. Saving waits for the drawing.
  const LATE = [0, at(72, 700, 200, 20)]
  await page.evaluate(() => {
    const engine = [...window.__pdfEngines].at(-1)
    const call = engine.call
    window.__draws = new Promise((resolve) => (window.__letDraw = resolve))
    engine.call = async function (method, ...rest) {
      if (method === 'drawText') await window.__draws
      return call.call(this, method, ...rest)
    }
    // Writan takes what's kept for a crash itself, a second after the last answer.
    const { useWorkspace, getEditor } = window.__workspace
    const editor = getEditor(useWorkspace.getState().activeId)
    const take = editor.takeRecoveryDelta
    window.__kept = ''
    editor.takeRecoveryDelta = () => {
      const delta = take()
      window.__kept += delta ?? ''
      return delta
    }
  })
  // Replaced before its drawing is in, an answer shown on two pages leaves nothing behind on either.
  await type('Shared', 'Žofie Čapková')
  await type('Shared', 'I')
  await type('Plain', 'Dvořáček')
  // Another answer doesn't wait for that font either.
  await type('Name', 'Šimůnek')
  // Meanwhile a field has its new answer, not the one from before, so clearing it counts.
  await type('Emoji', 'Ağa')
  await page.waitForTimeout(300)
  await field('Emoji').focus()
  await field('Emoji').blur()
  assert.equal(await field('Emoji').inputValue(), 'Ağa', 'a field keeps its answer while a font loads')
  await type('Emoji', '')
  const emoji = () => page.evaluate(async () => (await [...window.__pdfEngines].at(-1).call('annotations', [3])).find((a) => a.field?.name === 'Emoji').field.value)
  for (let i = 0; i < 50 && (await emoji()) !== ''; i++) await page.waitForTimeout(100)
  assert.equal(await emoji(), '', 'an answer cleared while a font loads is gone')
  await page.waitForTimeout(500)
  const state = await page.evaluate(() => {
    const { useWorkspace, getEditor } = window.__workspace
    const { tabs, activeId } = useWorkspace.getState()
    getEditor(activeId).takeRecoveryDelta()
    return { dirty: tabs.find((t) => t.id === activeId).dirty, kept: window.__kept, busy: getEditor(activeId).busy() }
  })
  assert.ok(state.dirty, 'an answer whose font is loading counts as a change')
  assert.match(state.kept, /Dvořáček/, 'and is kept in case of a crash')
  assert.match(state.kept, /Šimůnek/, 'and so is the next one')
  // The whole document, as crash recovery stores it, has the drawings too.
  await page.evaluate(() => {
    const { useWorkspace, getEditor } = window.__workspace
    window.__whole = null
    void getEditor(useWorkspace.getState().activeId).committedBytes().then((bytes) => (window.__whole = bytes.length), () => {})
  })
  await page.waitForTimeout(300)
  assert.equal(await page.evaluate(() => window.__whole), null, 'a copy for crash recovery waits for the drawings')
  assert.equal(state.busy, false, 'at once')
  // A new text box stays in view until its page shows it.
  await page.getByRole('button', { name: 'Text', exact: true }).first().click()
  const sheet = await page.locator('.page[data-page-number="1"]').boundingBox()
  await page.mouse.click(sheet.x + sheet.width / 2, sheet.y + sheet.height * 0.75)
  await page.locator('.text-draft').waitFor()
  await page.waitForTimeout(100)
  await page.keyboard.insertText('Čapek')
  await page.keyboard.press('Escape')
  await page.waitForTimeout(2500)
  assert.equal(await page.locator('.text-draft').count(), 1, 'a text box shows while its font loads')
  await page.evaluate(() => void window.__workspace.useWorkspace.getState().closeTab())
  const dialog = page.getByRole('alertdialog')
  await dialog.waitFor({ timeout: 10000 })
  await dialog.getByRole('button', { name: 'Save', exact: true }).click()
  await page.waitForTimeout(300)
  assert.equal(await page.evaluate(() => window.__pdfEngines.size), 1, 'saving waits for the drawing')
  await page.evaluate(() => window.__letDraw())
  await page.waitForFunction(() => window.__pdfEngines.size === 0)
  await open(page, file)
  await page.waitForSelector('.pdf-pages canvas')
  assert.ok((await ink(...LATE)) > 60, 'and has it')
  assert.ok((await ink(...PLACES.Name)) > 60, 'and the one after it')
  for (const name of ['Shared', 'Shared, page 2']) {
    const dark = await ink(...PLACES[name])
    assert.ok(dark > 0 && dark < 60, `${name} shows only its last answer (${dark} dark pixels)`)
  }

  // Nor does an answer get lost when its drawing fails.
  await page.evaluate(() => {
    const engine = [...window.__pdfEngines].at(-1)
    const call = engine.call
    engine.call = function (method, ...rest) {
      return method === 'drawField' ? Promise.reject(new Error('no drawing')) : call.call(this, method, ...rest)
    }
  })
  await type('Plain', 'Růžena')
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs[0].dirty)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().save(window.__workspace.useWorkspace.getState().activeId))
  const kept = Buffer.from(await page.evaluate((f) => [...window.__fake.files.get(f)], file))
  assert.ok(kept.includes(Buffer.from('Růžena', 'utf16le').swap16()), 'an answer that can’t be drawn is saved')
  assert.deepEqual(logs.filter((l) => /pageerror|Drawing text failed/.test(l)), [])
} finally {
  await browser.close()
}
console.log('Text in other alphabets shows in form fields, text boxes and the saved file.')
