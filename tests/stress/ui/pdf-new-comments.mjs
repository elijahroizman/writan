// Starting comments in a PDF: on selected text, also when it runs on to the next page, and on a
// place on a page, whichever way that's turned. What's saved has to be what other readers expect.
// Undo takes one back whole, a crash loses none, and a file's signature, password and permissions count.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { init as initPdfium } from '@embedpdf/pdfium'
import { makePdf, marksIn } from '../gen/comments-pdf.mjs'
import { launch, start, open, crash, done, giveName, settled, signedPdf, TMP } from './harness.mjs'

const words = (s) => `<< /Length ${s.length} >>\nstream\n${s}\nendstream`
const line = (y, s) => `BT /F1 20 Tf 72 ${y} Td (${s}) Tj ET`
const pages = [0, 90, 180, 270].map((turn, i) => `<< /Type /Page /Parent 2 0 R /MediaBox [20 30 632 822] /Rotate ${turn} /Resources << /Font << /F1 3 0 R >> >> /Contents ${8 + i} 0 R >>`)
const pdf = makePdf([
  '<< /Type /Catalog /Pages 2 0 R >>',
  '<< /Type /Pages /Kids [4 0 R 5 0 R 6 0 R 7 0 R] /Count 4 >>',
  '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
  ...pages,
  words(`${line(700, 'Shorten this sentence')} ${line(670, 'and keep this one')}`),
  ...[1, 2, 3].map((n) => words(line(400, `Turned page ${n}`))),
])
mkdirSync(TMP, { recursive: true })
const file = join(TMP, 'new-comments.pdf')
writeFileSync(file, pdf, 'latin1')
const signed = join(TMP, 'new-comments-signed.pdf')
writeFileSync(signed, signedPdf(true), 'latin1')
/** Encrypted with a password for its owner: one that doesn't let comments be added, and one that lets everything. */
const [closed, encrypted] = [join(TMP, 'new-comments-closed.pdf'), join(TMP, 'new-comments-encrypted.pdf')]
for (const [path, permissions] of [[closed, 0xfffffffc & ~(1 << 5)], [encrypted, 0xfffffffc]]) {
  const pdfium = await initPdfium()
  pdfium.PDFiumExt_Init()
  const { wasmExports: x } = pdfium.pdfium
  const bytes = Buffer.from(pdf, 'latin1')
  const ptr = x.malloc(bytes.length)
  pdfium.pdfium.HEAPU8.set(bytes, ptr)
  const doc = pdfium.FPDF_LoadMemDocument(ptr, bytes.length, '')
  assert.ok(pdfium.EPDF_SetEncryption(doc, '', 'owner', permissions))
  const writer = pdfium.PDFiumExt_OpenFileWriter()
  assert.ok(pdfium.PDFiumExt_SaveAsCopy(doc, writer))
  const size = pdfium.PDFiumExt_GetFileWriterSize(writer)
  const out = x.malloc(size)
  pdfium.PDFiumExt_GetFileWriterData(writer, out, size)
  writeFileSync(path, pdfium.pdfium.HEAPU8.slice(out, out + size))
}

const { browser, page, logs } = await launch({
  init: () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } })),
})
const mac = process.platform === 'darwin'
const KEYS = mac ? 'Meta+Alt+a' : 'Control+Alt+m'
const view = page.locator('.view[data-active="true"]')
const card = view.locator('.annot-note')
const box = card.locator('textarea')
const pageEl = (n) => view.locator(`.page[data-page-number="${n}"]`)
/** A point on a page as it shows, in points from its top left. */
const at = async (n, x, y) => {
  const r = await pageEl(n).boundingBox()
  const k = r.width / (n % 2 ? 612 : 792)
  return [r.x + x * k, r.y + y * k]
}
const select = async (from, to) => {
  await page.mouse.move(...from)
  await page.mouse.down()
  await page.mouse.move((from[0] + to[0]) / 2, (from[1] + to[1]) / 2, { steps: 3 })
  await page.mouse.move(...to, { steps: 3 })
  await page.mouse.up()
}
const engineBytes = async () => Uint8Array.from(await page.evaluate(async () => [...new Uint8Array(await [...window.__pdfEngines].at(-1).call('save', []))]))
const read = (bytes, n) => [...marksIn(bytes, n - 1).entries()].map(([num, m]) => ({ num, ...m }))
const marksOn = async (n) => read(await engineBytes(), n)
const allMarks = async () => {
  const bytes = await engineBytes()
  return [1, 2, 3, 4].map((n) => read(bytes, n))
}
const press = (name) => view.getByRole('button', { name }).click()
const said = (want) => settled(() => card.locator('.annot-note-text').allTextContents(), (now) => JSON.stringify(now) === JSON.stringify(want))
const dirty = () => page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.id === window.__workspace.useWorkspace.getState().activeId).dirty)
const show = async (path) => {
  await open(page, path)
  await view.locator('.page[data-page-number="1"][data-loaded="true"]').waitFor()
  await view.locator('.page[data-page-number="1"] .text-layer[data-ready]').waitFor({ state: 'attached' })
}
const shot = async (name) => process.env.SHOTS && (await page.screenshot({ path: join(process.env.SHOTS, `${name}.png`) }))
const ISO = /^D:\d{14}[+-]\d\d'\d\d'$/

try {
  await start(page)
  await show(file)

  // On a selection, from the keyboard. It's asked who signs it the first time.
  await select(await at(1, 53, 116), await at(1, 250, 116))
  await page.keyboard.press(KEYS)
  await page.getByRole('dialog', { name: 'What’s your name?' }).waitFor()
  await giveName(page, 'Eli Tester')
  await box.waitFor()
  assert.equal(await box.evaluate((el) => el === document.activeElement), true, 'the box has the focus')
  await shot('writing')
  // Nothing is in the PDF yet, and Escape leaves it so.
  await page.keyboard.press('Escape')
  await card.waitFor({ state: 'detached' })
  assert.deepEqual([await dirty(), (await marksOn(1)).length], [false, 0])

  await select(await at(1, 53, 116), await at(1, 250, 116))
  await page.keyboard.press(KEYS)
  await box.fill('Čeština 日本語 🙂\nToo long')
  await page.keyboard.press('Control+Enter')
  assert.deepEqual(await said(['Čeština 日本語 🙂\nToo long']), ['Čeština 日本語 🙂\nToo long'], 'its card shows it')
  await shot('written')
  let [mark, popup, ...more] = await marksOn(1)
  assert.deepEqual([mark.Subtype, mark.T, mark.Contents, mark.F, popup.Subtype, more.length], ['/Highlight', 'Eli Tester', 'Čeština 日本語 🙂\rToo long', '4', '/Popup', 0])
  assert.match(mark.M, ISO)
  assert.equal(mark.CreationDate, mark.M)
  assert.deepEqual([mark.Popup.trim(), popup.Parent.trim()], [`${popup.num} 0 R`, `${mark.num} 0 R`])
  assert.ok(mark.NM && mark.AP && mark.C && mark.QuadPoints, 'what other readers draw it by')
  // It takes a reply like any other.
  await card.getByRole('button', { name: 'Reply', exact: true }).click()
  await box.fill('Agreed')
  await page.keyboard.press('Control+Enter')
  assert.equal((await said(['Čeština 日本語 🙂\nToo long', 'Agreed'])).length, 2)
  assert.equal((await marksOn(1)).find((m) => m.Contents === 'Agreed').IRT.trim(), `${mark.num} 0 R`)
  await press(/^Undo/)
  await press(/^Undo/)
  await card.waitFor({ state: 'detached' })
  await settled(dirty, (d) => !d)
  assert.deepEqual([await dirty(), (await marksOn(1)).length], [false, 0], 'one undo takes the highlight and its comment')
  await press(/^Redo/)
  await settled(dirty, (d) => d)
  assert.deepEqual((await marksOn(1)).map((m) => m.Subtype), ['/Highlight', '/Popup'])
  await press(/^Undo/)

  // Text that goes on to the next page is highlighted there too, in the same step.
  await page.evaluate(() => window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId).zoom('out'))
  await view.getByRole('button', { name: 'Fit page' }).click()
  await page.evaluate(() => document.querySelector('.view[data-active="true"] .pdf-container').focus())
  await page.keyboard.press(mac ? 'Meta+a' : 'Control+a')
  await view.getByRole('button', { name: /^Add comment/ }).click()
  await box.fill('All of it')
  await card.getByRole('button', { name: 'Comment', exact: true }).click()
  await said(['All of it'])
  // The card shows once the first page has its mark. The other pages get theirs after it, one by one.
  const all = await settled(allMarks, (now) => now.every((m) => m.length))
  assert.deepEqual(all.map((m) => m.map((x) => [x.Subtype, x.Contents ?? null])), [[['/Highlight', 'All of it'], ['/Popup', null]], ...[1, 2, 3].map(() => [['/Highlight', '']])])
  await press(/^Undo/)
  await settled(async () => (await allMarks()).flat().length, (n) => n === 0)
  assert.equal(await dirty(), false)

  // On a place, on pages turned each way: the note shows where it was put.
  for (const n of [1, 2, 3, 4]) {
    await pageEl(n).scrollIntoViewIfNeeded()
    await pageEl(n).and(view.locator('[data-loaded="true"]')).waitFor()
    await page.keyboard.press(KEYS)
    await pageEl(n).locator('.tool-layer.place').waitFor()
    await page.mouse.click(...(await at(n, 200, 300)))
    await box.waitFor()
    assert.equal(await box.evaluate((el) => el === document.activeElement), true, 'the box has the focus')
    await page.keyboard.type(`Note ${n}`)
    if (n === 1) {
      // Clicking elsewhere keeps it, and leaves the tool.
      await page.mouse.click(...(await at(n, 400, 600)))
      await card.waitFor({ state: 'detached' })
    } else await page.keyboard.press('Control+Enter')
    const hit = pageEl(n).locator('.annot-hit, .annot-selection')
    await hit.waitFor()
    const [r, on] = [await hit.boundingBox(), await pageEl(n).boundingBox()]
    const k = (n % 2 ? 612 : 792) / on.width
    const lies = [(r.x - on.x) * k, (r.y - on.y) * k, r.width * k, r.height * k]
    assert.ok(lies.every((v, i) => Math.abs(v - [190, 290, 20, 20][i]) < 1), `page ${n}: ${lies}`)
    await shot(`note-${n}`)
    ;[mark, popup, ...more] = await marksOn(n)
    assert.deepEqual([mark.Subtype, mark.Name, mark.Contents, mark.T, mark.F, popup.Subtype, more.length], ['/Text', '/Comment', `Note ${n}`, 'Eli Tester', '28', '/Popup', 0])
    await page.keyboard.press('Escape')
  }

  // Undo and redo, then a crash: the journal alone brings them back.
  await press(/^Undo/)
  await settled(async () => (await marksOn(4)).length, (n) => n === 0)
  await press(/^Redo/)
  await settled(async () => (await marksOn(4)).length, (n) => n === 2)
  await crash(page)
  await view.locator('.page[data-loaded="true"]').first().waitFor()
  const back = await allMarks()
  assert.deepEqual(back.map((m) => m.map((x) => x.Contents ?? x.Subtype)), [1, 2, 3, 4].map((n) => [`Note ${n}`, '/Popup']))
  assert.equal(await dirty(), true)
  assert.ok(!logs.some((l) => /recovery WAL/.test(l)), logs.join('\n'))

  // Saving takes in what's still being written.
  await pageEl(1).scrollIntoViewIfNeeded()
  await page.keyboard.press(KEYS)
  await page.mouse.click(...(await at(1, 300, 200)))
  await box.fill('Written while saving')
  await page.evaluate(() => window.__workspace.useWorkspace.getState().save(window.__workspace.useWorkspace.getState().activeId))
  const saved = marksIn(Uint8Array.from(await page.evaluate((p) => [...window.__fake.files.get(p)], file)))
  assert.deepEqual([...saved.values()].filter((m) => m.Subtype === '/Text').map((m) => m.Contents), ['Note 1', 'Written while saving'])
  assert.equal(await dirty(), false)

  // A file that doesn't let comments be added says so, and nothing changes.
  await show(closed)
  await page.keyboard.press(KEYS)
  await page.getByText('doesn’t allow comments to be added').waitFor()
  await page.getByRole('button', { name: 'OK', exact: true }).click()
  assert.deepEqual([await view.locator('.tool-layer').count(), await dirty()], [0, false])

  // In an encrypted one it's encrypted too, and reads back.
  await show(encrypted)
  await page.keyboard.press(KEYS)
  await page.mouse.click(...(await at(1, 300, 200)))
  await box.fill('For your eyes')
  await page.keyboard.press('Control+Enter')
  await said(['For your eyes'])
  const bytes = await engineBytes()
  assert.ok(Buffer.from(bytes).includes('/Encrypt') && !Buffer.from(bytes).includes('For your eyes'))
  const contents = await page.evaluate(async (bytes) => {
    const engine = [...window.__pdfEngines].at(-1)
    const { pages } = await engine.call('open', [Uint8Array.from(bytes).buffer, ''])
    return (await engine.call('annotations', [pages[0].key])).map((a) => a.raw.contents)
  }, [...bytes])
  assert.ok(contents.includes('For your eyes'), JSON.stringify(contents))

  // One with a certificate signature asks first.
  await open(page, signed)
  await view.locator('.page[data-loaded="true"]').waitFor()
  await page.keyboard.press(KEYS)
  await page.mouse.click(...(await at(1, 300, 200)))
  await box.fill('On a signed page')
  await page.keyboard.press('Control+Enter')
  await said(['On a signed page'])
  await page.evaluate(() => void window.__workspace.useWorkspace.getState().save(window.__workspace.useWorkspace.getState().activeId))
  await page.getByRole('alertdialog').getByRole('button', { name: 'Cancel', exact: true }).click()
  assert.equal(await page.evaluate((p) => window.__fake.files.has(p), signed), false, 'the signed file isn’t touched')
  await press(/^Undo/)
  await settled(dirty, (d) => !d)
  assert.equal(await dirty(), false, 'undone, it’s the signed file again')

  console.log('Comments can be started on text and on a place, and are kept as other readers write them.')
} catch (err) {
  await shot('failed')
  throw err
} finally {
  await done(browser, logs)
}
