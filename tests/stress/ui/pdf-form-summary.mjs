// The PDF Form section's "filled" count and Next empty. The count comes from the worker's
// formFields, which reads only the widgets: it must give each page the same fields, groups and
// filled states as the page's annotations do, keep counting a field's widgets and a radio
// group's buttons once, follow edits, page deletion, undo and moves, and Next empty must stop
// where it did when it read every page's annotations.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, done, TMP } from './harness.mjs'

/**
 * Four pages. Page 1: text fields (filled, blank, missing value), check boxes, two buttons of
 * the "Color" radio group, a combo and a list box, a push button, two read-only fields (one by
 * its field flag, one by its widget flag), a field with an empty name, which PDFium doesn't take
 * as a field, a link and a highlight. Page 2: the
 * third "Color" button, a "Name" widget, a signature field and "Orphan", a filled field the
 * /AcroForm doesn't list. Page 3, turned a quarter: another "Name" widget and a blank "Delta".
 * Page 4: nothing.
 */
function buildFormPdf() {
  const objects = []
  const add = (body) => {
    objects.push(body)
    return objects.length
  }
  add('') // 1 catalog
  add('') // 2 pages
  const font = add('<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>')
  const stream = (s) => `<< /Length ${s.length} >>\nstream\n${s}\nendstream`
  const off = add(stream('0 0 16 16 re S'))
  const on = add(stream('0 0 16 16 re S 3 3 10 10 re f'))
  const pages = [add(''), add(''), add(''), add('')]
  const contents = pages.map((_, i) => add(stream(`BT /F1 14 Tf 72 740 Td (Form page ${i + 1}) Tj ET`)))
  const annots = [[], [], [], []]
  const fields = []
  const widget = (p, body, listed = true) => {
    const n = add(`<< /Type /Annot /Subtype /Widget ${body} /P ${pages[p]} 0 R >>`)
    annots[p].push(n)
    if (listed) fields.push(n)
    return n
  }
  const rect = (y, x = 72, w = 200, h = 20) => `/Rect [${x} ${y} ${x + w} ${y + h}]`
  const da = '/DA (/F1 10 Tf 0 g)'
  widget(0, `/FT /Tx /T (Alpha) /V (Hello) ${da} ${rect(700)} /F 4`)
  widget(0, `/FT /Tx /T (Beta) /V (   ) ${da} ${rect(670)} /F 4`)
  widget(0, `/FT /Tx /T (Gamma) ${da} ${rect(640)} /F 4`)
  widget(0, `/FT /Btn /T (Agree) /V /Yes /AS /Yes /AP << /N << /Yes ${on} 0 R /Off ${off} 0 R >> >> ${rect(610, 72, 16, 16)} /F 4`)
  widget(0, `/FT /Btn /T (News) /V /Off /AS /Off /AP << /N << /Yes ${on} 0 R /Off ${off} 0 R >> >> ${rect(580, 72, 16, 16)} /F 4`)
  const color = add('')
  fields.push(color)
  const colorKids = [
    [0, 'Red', 550],
    [0, 'Green', 520],
    [1, 'Blue', 700],
  ].map(([p, name, y]) => {
    const n = add(`<< /Type /Annot /Subtype /Widget /Parent ${color} 0 R /AS ${name === 'Green' ? '/Green' : '/Off'} /AP << /N << /${name} ${on} 0 R /Off ${off} 0 R >> >> ${rect(y, 300, 16, 16)} /P ${pages[p]} 0 R /F 4 >>`)
    annots[p].push(n)
    return n
  })
  objects[color - 1] = `<< /FT /Btn /Ff 49152 /T (Color) /V /Green /Kids [${colorKids.map((k) => `${k} 0 R`).join(' ')}] >>`
  widget(0, `/FT /Ch /Ff 131072 /T (Country) /V (Canada) /Opt [(Canada) (Mexico) (Peru)] ${da} ${rect(490)} /F 4`)
  widget(0, `/FT /Ch /T (Topics) /Opt [(Art) (Math) (Music)] ${da} ${rect(420, 72, 200, 60)} /F 4`)
  widget(0, `/FT /Btn /Ff 65536 /T (Reset) ${rect(390, 72, 60, 20)} /F 4`)
  widget(0, `/FT /Tx /Ff 1 /T (Locked) /V (Fixed) ${da} ${rect(360)} /F 4`)
  widget(0, `/FT /Tx /T (Frozen) ${da} ${rect(330)} /F 68`)
  widget(0, `/FT /Tx /T () ${da} ${rect(300)} /F 4`)
  annots[0].push(add(`<< /Type /Annot /Subtype /Link ${rect(100)} /Border [0 0 0] /A << /S /URI /URI (https://example.com/) >> >>`))
  annots[0].push(add(`<< /Type /Annot /Subtype /Highlight ${rect(738, 70, 120, 18)} /C [1 1 0] /QuadPoints [70 756 190 756 70 738 190 738] /F 4 >>`))
  const name = add('')
  fields.push(name)
  const nameKids = [1, 2].map((p) => {
    const n = add(`<< /Type /Annot /Subtype /Widget /Parent ${name} 0 R ${rect(600)} /P ${pages[p]} 0 R /F 4 >>`)
    annots[p].push(n)
    return n
  })
  objects[name - 1] = `<< /FT /Tx /T (Name) /V () ${da} /Kids [${nameKids.map((k) => `${k} 0 R`).join(' ')}] >>`
  widget(1, `/FT /Sig /T (Sig) ${rect(500, 72, 200, 40)} /F 4`)
  widget(1, `/FT /Tx /T (Orphan) /V (Here) ${da} ${rect(440)} /F 4`, false)
  widget(2, `/FT /Tx /T (Delta) ${da} ${rect(560)} /F 4`)
  annots[2].push(add(`<< /Type /Annot /Subtype /Highlight ${rect(738, 70, 120, 18)} /C [1 1 0] /QuadPoints [70 756 190 756 70 738 190 738] /F 4 >>`))
  pages.forEach((p, i) => {
    objects[p - 1] = `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792]${i === 2 ? ' /Rotate 90' : ''} /Resources << /Font << /F1 ${font} 0 R >> >> /Contents ${contents[i]} 0 R${annots[i].length ? ` /Annots [${annots[i].map((a) => `${a} 0 R`).join(' ')}]` : ''} >>`
  })
  objects[1] = `<< /Type /Pages /Kids [${pages.map((p) => `${p} 0 R`).join(' ')}] /Count ${pages.length} >>`
  objects[0] = `<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [${fields.map((f) => `${f} 0 R`).join(' ')}] /NeedAppearances true /DA (/F1 10 Tf 0 g) /DR << /Font << /F1 ${font} 0 R >> >> >> >>`
  let out = '%PDF-1.7\n'
  const offsets = objects.map((body, i) => {
    const at = out.length
    out += `${i + 1} 0 obj\n${body}\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('')}`
  out += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return Buffer.from(out, 'latin1')
}

mkdirSync(TMP, { recursive: true })
const FILE = join(TMP, 'form-summary.pdf')
writeFileSync(FILE, buildFormPdf())

const { browser, page, logs } = await launch({ tauri: true, viewport: { width: 1400, height: 1000 } })

const count = () => page.evaluate(() => document.querySelector('.view[data-active="true"] .block-count')?.textContent ?? '')
const waitCount = async (text, why) => {
  try {
    await page.waitForFunction((t) => document.querySelector('.view[data-active="true"] .block-count')?.textContent === t, text, { timeout: 15_000 })
  } catch {
    assert.fail(`${why}: the Form section shows "${await count()}", expected "${text}"`)
  }
}
const nextEmpty = async () => {
  await page.getByRole('button', { name: 'Next empty', exact: true }).click()
  await page.waitForFunction(() => document.activeElement?.classList.contains('form-field'), null, { timeout: 10_000 })
  return page.evaluate(() => ({
    label: document.activeElement.getAttribute('aria-label'),
    page: Number(document.activeElement.closest('.page')?.getAttribute('data-page-number')),
  }))
}
const goToPage = async (n) => {
  const input = page.locator('input[aria-label="Page number"]')
  await input.click()
  await input.fill(String(n))
  await input.press('Enter')
  await page.waitForFunction((v) => document.querySelector('input[aria-label="Page number"]')?.value === v, String(n))
}

/**
 * Each page's fields from formFields, and as the editor read them from the page's annotations
 * before formFields existed. Reading the annotations first gives an unnamed widget the id both
 * then report.
 */
const bothReadings = () =>
  page.evaluate(async () => {
    const engine = [...window.__pdfEngines].at(-1)
    // Turning no pages answers with every page.
    const keys = (await engine.call('rotate', [[], 0])).map((p) => p.key)
    const fromAnnotations = []
    for (const key of keys) {
      const list = await engine.call('annotations', [key])
      fromAnnotations.push(
        list.flatMap((a) => {
          const f = a.field
          if (!f || f.readOnly || f.kind === 'button' || f.kind === 'other' || f.kind === 'signature') return []
          const filled = f.kind === 'checkbox' || f.kind === 'radio' ? f.checked : f.kind === 'combo' || f.kind === 'list' ? f.options.some((o) => o.selected) : !!f.value.trim()
          return [{ group: f.name || a.id, filled, box: a.box }]
        }),
      )
    }
    const fromWorker = []
    while (fromWorker.length < keys.length) fromWorker.push(...(await engine.call('formFields', [keys.slice(fromWorker.length)])))
    const groups = new Map()
    for (const fields of fromAnnotations) for (const f of fields) groups.set(f.group, (groups.get(f.group) ?? false) || f.filled)
    return { keys, fromAnnotations, fromWorker, summary: `${[...groups.values()].filter(Boolean).length} of ${groups.size} filled` }
  })

try {
  await start(page)
  await page.evaluate(() => {
    const s = window.__workspace.useWorkspace.getState()
    if (!s.rightOpen.pdf) s.toggleRight('pdf')
  })
  await open(page, FILE)
  await page.waitForSelector('.view[data-active="true"] .page[data-page-number="1"] .form-field', { timeout: 20_000 })

  // Filled: Alpha, Agree, Color (Green), Country, Orphan. Empty: Beta (spaces), Gamma, News,
  // Topics, Name (on pages 2 and 3, counted once) and Delta. Not counted: Reset, Locked, Frozen,
  // Sig and the field with no name.
  await waitCount('5 of 11 filled', 'opening the form')
  const read = await bothReadings()
  assert.deepEqual(read.fromWorker, read.fromAnnotations, 'formFields must give each page the fields and boxes its annotations give')
  assert.equal(read.summary, '5 of 11 filled', 'the count must match the one read from annotations')
  assert.deepEqual(
    read.fromWorker.map((fields) => fields.length),
    [9, 3, 2, 0],
    'each widget counts on its page, the radio group once per button',
  )
  console.log('PASS: formFields matches the annotations on every page')

  // Next empty stops at the first empty field after the current page, and at a radio button
  // not picked, as before.
  assert.deepEqual(await nextEmpty(), { label: 'Beta', page: 1 }, 'Next empty from page 1')
  await goToPage(3)
  assert.deepEqual(await nextEmpty(), { label: 'Name', page: 3 }, 'Next empty from page 3')
  await goToPage(4)
  assert.deepEqual(await nextEmpty(), { label: 'Beta', page: 1 }, 'Next empty from the last page goes round to the first')
  console.log('PASS: Next empty')

  // Filling fields recounts: text, a check box, a list, and a radio group already counted.
  await page.keyboard.type('Answered')
  await page.keyboard.press('Enter')
  await waitCount('6 of 11 filled', 'after typing into Beta')
  await page.locator('.form-field[aria-label="News"]').click()
  await waitCount('7 of 11 filled', 'after ticking News')
  await page.locator('.form-field[aria-label="Topics"]').selectOption({ label: 'Math' })
  await waitCount('8 of 11 filled', 'after picking a topic')
  await page.locator('.form-field[aria-label="Color"]').first().click()
  await page.waitForFunction(() => document.querySelector('.form-field[aria-label="Color"]')?.getAttribute('aria-pressed') === 'true')
  assert.equal(await count(), '8 of 11 filled', 'picking another button of an answered radio group')
  await page.locator('.form-field[aria-label="Agree"]').click()
  await waitCount('7 of 11 filled', 'after unticking Agree')
  const edited = await bothReadings()
  assert.deepEqual(edited.fromWorker, edited.fromAnnotations, 'formFields must follow edits')
  assert.equal(edited.summary, '7 of 11 filled')
  console.log('PASS: edits recount')

  // Deleting page 3 takes Delta, but Name still has its widget on page 2. Undo brings Delta back,
  // and moving a page changes nothing.
  await goToPage(3)
  await page.getByRole('button', { name: 'Delete', exact: true }).click()
  await page.locator('.canvas-bar').getByText('/ 3', { exact: true }).waitFor({ timeout: 10_000 })
  await waitCount('7 of 10 filled', 'after deleting page 3')
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+z' : 'Control+z')
  await page.locator('.canvas-bar').getByText('/ 4', { exact: true }).waitFor({ timeout: 10_000 })
  await waitCount('7 of 11 filled', 'after undoing the deletion')
  await goToPage(1)
  await page.getByRole('button', { name: 'Move down', exact: true }).click()
  await page.waitForFunction(() => document.querySelector('.view[data-active="true"] .page[data-page-number="2"] .form-field[aria-label="Alpha"]'), null, { timeout: 10_000 })
  await page.waitForTimeout(300)
  assert.equal(await count(), '7 of 11 filled', 'after moving page 1 down')
  console.log('PASS: page deletion, undo and moves')

  // Turned and turned back, a page shows an answer where its field is again.
  await page.locator('.page[data-page-number="2"]').first().evaluate((el) => el.scrollIntoView({ block: 'start' }))
  await goToPage(2)
  const alpha = page.locator('.view[data-active="true"] .page[data-page-number="2"] .form-field[aria-label="Alpha"]')
  for (const turn of ['Rotate right', 'Rotate left']) {
    await page.getByRole('button', { name: turn, exact: true }).click()
    await page.waitForTimeout(600)
  }
  const inkAtAlpha = () => page.evaluate(() => {
    const sheet = document.querySelector('.view[data-active="true"] .page[data-page-number="2"]')
    const canvas = sheet.querySelector('canvas.page-base')
    const [on, box] = [canvas.getBoundingClientRect(), sheet.querySelector('.form-field[aria-label="Alpha"]').getBoundingClientRect()]
    const k = canvas.width / on.width
    const d = canvas.getContext('2d').getImageData((box.x - on.x) * k, (box.y - on.y) * k, box.width * k, box.height * k).data
    let dark = 0
    for (let i = 0; i < d.length; i += 4) if (d[i] + d[i + 1] + d[i + 2] < 300) dark++
    return dark
  })
  const hello = await inkAtAlpha()
  await alpha.fill('Hello again, and a good deal more')
  await alpha.blur()
  await page.waitForTimeout(600)
  const more = await inkAtAlpha()
  assert.ok(more > hello * 2, `a page turned and turned back shows a new answer (${hello} then ${more} dark pixels)`)
  console.log('PASS: turned and turned back')

  // A copy of the tab has these edits too, in no file: picking a button that's already picked, which
  // changes nothing, doesn't make it look saved.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().duplicateTab())
  await page.waitForFunction(() => window.__pdfEngines.size === 2)
  const dirty = () => page.evaluate(() => {
    const { tabs, activeId } = window.__workspace.useWorkspace.getState()
    return tabs.find((t) => t.id === activeId).dirty
  })
  assert.equal(await dirty(), true, 'the copy has unsaved changes')
  await page.locator('.view[data-active="true"] .form-field.toggle[aria-pressed="true"]').and(page.getByLabel('Color', { exact: true })).first().click()
  await page.waitForTimeout(500)
  assert.equal(await dirty(), true, 'and still has them after a click that changes nothing')
  console.log('PASS: a copy of the tab')
} finally {
  await done(browser, logs)
}
