// One part's history: right-click a Word paragraph, a slide or a range of cells, pick History,
// and the right-hand panel shows that part's changes across saved versions. Restoring one puts
// back just that part, as a change undo takes back. Hovering a paragraph says who last changed
// it. The fake bridge keeps versions in memory the way src-tauri/src/history.rs does.
import assert from 'node:assert/strict'
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import JSZip from 'jszip'
import { launch, start, open, done, TMP } from './harness.mjs'

const dir = join(TMP, 'part-history')
mkdirSync(dir, { recursive: true })
const mod = process.platform === 'darwin' ? 'Meta' : 'Control'

/** A Word document of `paras`, written the way another app would: no paragraph ids. */
async function docx(paras) {
  const zip = new JSZip()
  zip.file('[Content_Types].xml', '<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>')
  zip.file('_rels/.rels', '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>')
  zip.file('word/document.xml', `<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>${paras.map((t) => `<w:p><w:r><w:t xml:space="preserve">${t}</w:t></w:r></w:p>`).join('')}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr></w:body></w:document>`)
  return zip.generateAsync({ type: 'nodebuffer' })
}

const PLAN = join(dir, 'Plan.docx')
writeFileSync(PLAN, await docx(['Opening plan', 'We open in May.', 'Bring snacks.']))

// A presentation saved twice: then slide 1's title and slide 2's figure changed.
const DECK = join(dir, 'Deck.pptx')
const tour = readFileSync(fileURLToPath(new URL('../../../scripts/tour/Spring Launch.pptx', import.meta.url)))
async function edited(edits) {
  const zip = await JSZip.loadAsync(tour)
  for (const [part, from, to] of edits) zip.file(part, (await zip.file(part).async('string')).replace(from, to))
  return zip.generateAsync({ type: 'nodebuffer' })
}
const decks = [tour, await edited([['ppt/slides/slide1.xml', 'Spring Launch Plan', 'Summer Launch Plan'], ['ppt/slides/slide2.xml', 'Up 38%', 'Up 41%']])]
writeFileSync(DECK, decks.at(-1))

// A workbook saved twice: then Food went up and Rent was renamed.
const BOOK = join(dir, 'Budget.xlsx')
async function workbook(rows) {
  const zip = new JSZip()
  const cell = (v, r, c) => {
    const ref = `${String.fromCharCode(65 + c)}${r + 1}`
    return typeof v === 'number' ? `<c r="${ref}"><v>${v}</v></c>` : `<c r="${ref}" t="inlineStr"><is><t>${v}</t></is></c>`
  }
  zip.file('[Content_Types].xml', '<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>')
  zip.file('_rels/.rels', '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>')
  zip.file('xl/workbook.xml', '<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Budget" sheetId="1" r:id="rId1"/></sheets></workbook>')
  zip.file('xl/_rels/workbook.xml.rels', '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>')
  zip.file('xl/worksheets/sheet1.xml', `<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>${rows.map((row, r) => `<row r="${r + 1}">${row.map((v, c) => cell(v, r, c)).join('')}</row>`).join('')}</sheetData></worksheet>`)
  return zip.generateAsync({ type: 'nodebuffer' })
}
const books = [await workbook([['Rent', 1200], ['Food', 300]]), await workbook([['Housing', 1200], ['Food', 350]])]
writeFileSync(BOOK, books.at(-1))

const seed = {
  [DECK]: decks.map((b) => b.toString('base64')),
  [BOOK]: books.map((b) => b.toString('base64')),
}

/** Runs in the page after the fake bridge: version history on top of it, seeded with `seed`. */
function fakeHistory(seed) {
  const store = new Map()
  const now = Date.now()
  for (const [path, list] of Object.entries(seed)) {
    store.set(path, list.map((b64, i) => ({ version: { id: `${path}#${i}`, hash: String(i), time: now - (list.length - i) * 3_600_000, size: 1, source: i ? 'save' : 'original' }, bytes: Uint8Array.from(atob(b64), (ch) => ch.charCodeAt(0)) })).reverse())
  }
  window.__history = { store }
  const inner = window.__TAURI_INTERNALS__.invoke
  window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
    if (cmd === 'write_file' && opts?.headers?.['x-history']) {
      const path = decodeURIComponent(opts.headers['x-path'])
      const list = store.get(path) ?? []
      list.unshift({ version: { id: `${path}#${Date.now()}-${list.length}`, hash: '', time: Date.now(), size: args.length, source: 'save' }, bytes: new Uint8Array(args) })
      store.set(path, list)
    }
    const list = store.get(args?.path) ?? []
    switch (cmd) {
      case 'history_list':
        return list.map((v) => ({ ...v.version }))
      case 'history_read':
        return list.find((v) => v.version.id === args.id).bytes.slice().buffer
    }
    return inner(cmd, args, opts)
  }
}

const { browser, page, logs } = await launch({ init: `(${fakeHistory})(${JSON.stringify(seed)})` })
const panel = page.getByRole('complementary', { name: 'History' })
const slider = panel.getByRole('slider')
const restore = panel.getByRole('button', { name: 'Restore' })
const versions = (path) => page.evaluate((path) => window.__history.store.get(path)?.length ?? 0, path)
const shot = async (name) => process.env.SHOTS && page.screenshot({ path: `${process.env.SHOTS}/${name}.png` })
/** Clicks the middle of the first span on the page holding `text`. */
const spanBox = async (text) => (await page.locator('.docx-page-content span', { hasText: text }).first().boundingBox())

try {
  await start(page)

  // ── Word: a paragraph is followed from save to save, by the id saving gives it.
  await open(page, PLAN)
  await page.locator('.docx-page').first().waitFor()
  const paragraphs = () => page.evaluate(() => JSON.parse(window.__docxEditor.doc.paragraphs()).map((p) => p.text))
  const save = async (n) => {
    await page.keyboard.press(`${mod}+s`)
    await page.waitForFunction(([p, n]) => window.__history.store.get(p)?.length === n, [PLAN, n])
  }
  const snacks = await spanBox('Bring snacks.')
  await page.mouse.click(snacks.x + snacks.width - 1, snacks.y + snacks.height / 2)
  await page.keyboard.press('End')
  await page.keyboard.type(' And water.')
  await save(1)
  const may = await spanBox('We open in May.')
  await page.mouse.click(may.x + may.width - 1, may.y + may.height / 2)
  await page.keyboard.press('End')
  for (let i = 0; i < 4; i++) await page.keyboard.press('Backspace')
  await page.keyboard.type('June.')
  await save(2)
  assert.deepEqual(await paragraphs(), ['Opening plan', 'We open in June.', 'Bring snacks. And water.'])

  // Right-click the paragraph: History opens its timeline in the right-hand panel.
  const june = await spanBox('We open in June.')
  await page.mouse.click(june.x + 10, june.y + june.height / 2, { button: 'right' })
  await page.getByRole('menuitem', { name: 'History' }).click()
  await panel.waitFor()
  await page.waitForFunction(() => document.querySelector('[aria-label^="Changes to this paragraph"]')?.getAttribute('aria-valuemax') === '2')
  // The newest change is how it is now, so there's nothing to restore.
  assert.equal(await slider.getAttribute('aria-valuenow'), '2')
  assert.equal(await restore.isDisabled(), true)
  await shot('paragraph-latest')

  // ← goes back to the first save, which said May: that word comes back, June goes.
  await slider.focus()
  await page.keyboard.press('ArrowLeft')
  await panel.locator('.ph-was', { hasText: 'May.' }).waitFor()
  assert.equal(await panel.locator('.ph-now').innerText(), 'June.')
  await shot('paragraph-older')
  await restore.click()
  await page.waitForFunction(() => JSON.parse(window.__docxEditor.doc.paragraphs())[1].text === 'We open in May.')
  // Only that paragraph went back.
  assert.deepEqual(await paragraphs(), ['Opening plan', 'We open in May.', 'Bring snacks. And water.'])
  assert.equal(await restore.isDisabled(), true)
  // Undo takes it back: the keyboard is back in the document.
  await page.keyboard.press(`${mod}+z`)
  await page.waitForFunction(() => JSON.parse(window.__docxEditor.doc.paragraphs())[1].text === 'We open in June.')
  assert.deepEqual(await paragraphs(), ['Opening plan', 'We open in June.', 'Bring snacks. And water.'])
  // A save while it's open shows on the timeline.
  await page.keyboard.press('End')
  await page.keyboard.type(' Soon.')
  await save(3)
  await page.waitForFunction(() => document.querySelector('[aria-label^="Changes to this paragraph"]')?.getAttribute('aria-valuemax') === '3')
  await page.keyboard.press('Escape')
  await panel.waitFor({ state: 'detached' }).catch(async () => {
    await panel.getByRole('button', { name: 'Close (Esc)' }).click()
    await panel.waitFor({ state: 'detached' })
  })

  // Resting the pointer on a paragraph says who last changed it: this one is as it was in the
  // oldest version kept.
  const water = await spanBox('Bring snacks. And water.')
  await page.mouse.move(water.x + 20, water.y + water.height / 2)
  await page.mouse.move(water.x + 22, water.y + water.height / 2)
  const tip = page.locator('.ph-hover')
  await tip.waitFor()
  assert.match(await tip.innerText(), /^Unchanged since today at /)
  await shot('paragraph-hover')
  await page.mouse.move(water.x + 120, water.y + 200)
  await tip.waitFor({ state: 'detached' })
  // A paragraph changed since the last save says so.
  const opening = await spanBox('Opening plan')
  await page.mouse.click(opening.x + opening.width - 1, opening.y + opening.height / 2)
  await page.keyboard.press('End')
  await page.keyboard.type('!')
  await page.mouse.move(opening.x + 10, opening.y + opening.height / 2)
  await page.mouse.move(opening.x + 12, opening.y + opening.height / 2)
  await tip.waitFor()
  assert.equal(await tip.innerText(), 'You changed this, not saved yet')

  // ── PowerPoint: a slide's history, restored without touching the other slides.
  await open(page, DECK)
  await page.locator('.slide-item').first().waitFor()
  const thumbText = (i) => page.locator('.slide-item').nth(i).innerText()
  await page.waitForFunction(() => document.querySelector('.slide-item .slide-surface')?.textContent.includes('Summer'))
  await page.locator('.slide-item').first().click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'History' }).click()
  await panel.waitFor()
  await page.waitForFunction(() => document.querySelector('[aria-label^="Changes to this slide"]')?.getAttribute('aria-valuemax') === '2')
  await slider.focus()
  await page.keyboard.press('ArrowLeft')
  await panel.locator('.ph-slide .slide-surface', { hasText: 'Spring Launch Plan' }).waitFor()
  await shot('slide-older')
  await restore.click()
  await page.waitForFunction(() => document.querySelector('.slide-item .slide-surface')?.textContent.includes('Spring Launch Plan'))
  assert.match(await thumbText(1), /Up 41%/, 'the other slide stays as it is')
  await page.keyboard.press(`${mod}+z`)
  await page.waitForFunction(() => document.querySelector('.slide-item .slide-surface')?.textContent.includes('Summer'))
  await panel.getByRole('button', { name: 'Close (Esc)' }).click()

  // An unreadable second slide in a saved version must not block the first slide's history.
  const damaged = await JSZip.loadAsync(decks.at(-1))
  damaged.file('ppt/slides/slide2.xml', '<broken')
  const result = await page.evaluate((bytes) => {
    const { module, doc } = window.__slides
    const part = doc.slideId(0)
    return { current: doc.slideHash(part), saved: module.slideState(bytes, part), restore: doc.restoreSlide(bytes, part) }
  }, await damaged.generateAsync({ type: 'uint8array' }))
  assert.ok(result.current)
  assert.equal(result.saved, result.current)
  assert.equal(result.restore, 'same')

  // ── Excel: a range's history, restored without touching the cells around it.
  await open(page, BOOK)
  await page.locator('.sheet-grid .sg-cells').waitFor()
  const cellAt = (text) => page.locator('.sheet-grid .sg-cells span', { hasText: new RegExp(`^${text}$`) })
  const food = await cellAt('350').boundingBox()
  await page.mouse.click(food.x + food.width / 2, food.y + food.height / 2)
  await page.mouse.click(food.x + food.width / 2, food.y + food.height / 2, { button: 'right' })
  await page.getByRole('menuitem', { name: 'History' }).click()
  await panel.waitFor()
  await page.waitForFunction(() => document.querySelector('[aria-label^="Changes to this range"]')?.getAttribute('aria-valuemax') === '2')
  await slider.focus()
  await page.keyboard.press('ArrowLeft')
  await panel.locator('.ph-cells td[data-differs]', { hasText: '300' }).waitFor()
  await shot('range-older')
  await restore.click()
  await cellAt('300').waitFor()
  assert.equal(await cellAt('Housing').count(), 1, 'a cell outside the range stays')
  await page.keyboard.press(`${mod}+z`)
  await cellAt('350').waitFor()
  assert.equal(await versions(BOOK), 2)
} finally {
  await done(browser, logs)
}
