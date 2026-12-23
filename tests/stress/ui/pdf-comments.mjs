// Changing the comments in a PDF: editing, answering and deleting them from the card beside a mark,
// with the mouse and the keyboard. What's saved has to be what other readers expect, the marks
// nobody touched have to come out as they went in, and undo has to bring everything back.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { init as initPdfium } from '@embedpdf/pdfium'
import { commentsPdf as pdf, IN_LIST, marksIn, nums, ORIGINAL, untouched } from '../gen/comments-pdf.mjs'
import { launch, start, open, done, giveName, TMP } from './harness.mjs'

mkdirSync(TMP, { recursive: true })
const file = join(TMP, 'comments.pdf')
writeFileSync(file, pdf, 'latin1')

/** The same file, encrypted with a password only for its owner: one that doesn't let comments be changed, and one that lets everything. */
const closed = join(TMP, 'comments-closed.pdf')
const encrypted = join(TMP, 'comments-encrypted.pdf')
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

// ── In the app

const EDITED = 'Čeština Привет Ελλάδα 日本語 한국어 العربية עברית 👩🏽‍💻🎉\n(two) \\lines'
const { browser, page, logs } = await launch({
  scale: 2,
  init: () => {
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } }))
  },
})
const view = page.locator('.view[data-active="true"]')
const card = view.locator('.annot-note')
const clickAt = async (x, y) => {
  const paper = view.locator('.page[data-page-number="1"]')
  await paper.scrollIntoViewIfNeeded()
  const box = await paper.boundingBox()
  await page.mouse.click(box.x + (x * box.width) / 612, box.y + ((792 - y) * box.width) / 612)
}
/** Open a mark's card, whatever was open before. */
const pick = async (x, y, words) => {
  await page.keyboard.press('Escape')
  await card.waitFor({ state: 'detached' })
  await view.locator('.page[data-page-number="1"]').evaluate((el, top) => {
    const box = el.closest('.pdf-container')
    box.scrollTop = Math.max(0, el.offsetTop + top * el.clientHeight - box.clientHeight / 2)
  }, (792 - y) / 792)
  await page.waitForTimeout(150)
  await clickAt(x, y)
  await card.getByText(words).first().waitFor()
}
const texts = () => card.locator('.annot-note-text').allTextContents()
const says = async (want, why) => {
  let now
  for (let tries = 0; tries < 60; tries++) {
    now = await texts()
    if (JSON.stringify(now) === JSON.stringify(want)) return
    await page.waitForTimeout(50)
  }
  assert.deepEqual(now, want, why)
}
const dirty = () => page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.id === window.__workspace.useWorkspace.getState().activeId).dirty)
const becomes = (want) =>
  page.waitForFunction((d) => {
    const s = window.__workspace.useWorkspace.getState()
    return s.tabs.find((t) => t.id === s.activeId).dirty === d
  }, want)
const save = async (path) => {
  await page.evaluate(() => {
    const s = window.__workspace.useWorkspace.getState()
    return s.save(s.activeId)
  })
  await becomes(false)
  return Uint8Array.from(await page.evaluate((p) => [...window.__fake.files.get(p)], path))
}
const engineBytes = async () => Uint8Array.from(await page.evaluate(async () => [...new Uint8Array(await [...window.__pdfEngines].at(-1).call('save', []))]))
/** Takes the document's bytes, as a save does, without saving them. */
const engineSettled = () => page.evaluate(async () => void (await window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId).getBytes()))
const undo = async () => {
  await view.getByRole('button', { name: /^Undo/ }).click()
  await page.waitForTimeout(100)
}
const redo = async () => {
  await view.getByRole('button', { name: /^Redo/ }).click()
  await page.waitForTimeout(100)
}
const button = (name, exact = true) => card.getByRole('button', { name, exact })
const shot = async (name) => process.env.SHOTS && (await page.screenshot({ path: join(process.env.SHOTS, `${name}.png`) }))

try {
  await start(page)
  await open(page, file)
  await view.locator('.page[data-page-number="1"][data-loaded="true"]').waitFor()
  await view.locator('.annot-hit').first().waitFor()

  // Looking at the page gives nothing a name.
  untouched(marksIn(await engineBytes()), [])

  // Edit, with letters from every alphabet.
  await pick(510, 710, 'Is this right?')
  await shot('note')
  await says(['Is this right?\nPlease check.', 'Yes, checked.', 'Thanks!', 'Accepted set by Ada'], 'a line break shows as one')
  assert.equal(await card.getByRole('button', { name: /^Edit/ }).count(), 3, 'a review mark can’t be edited')
  await button('Edit comment').click()
  const box = card.locator('textarea')
  assert.equal(await box.evaluate((el) => el === document.activeElement), true)
  await box.fill(EDITED)
  await shot('editing')
  await page.keyboard.press('Control+Enter')
  await says([EDITED, 'Yes, checked.', 'Thanks!', 'Accepted set by Ada'], 'the edited text shows')
  assert.equal(await dirty(), true)
  assert.equal(await page.evaluate(() => document.activeElement.getAttribute('aria-label')), 'Edit comment', 'the focus is back on the pencil')

  let marks = marksIn(await engineBytes())
  untouched(marks, [5])
  const { Contents, M, ...rest } = marks.get(5)
  const { Contents: _c, M: wasM, RC: _r, ...was } = ORIGINAL.get(5)
  assert.equal(Contents, EDITED.replace('\n', '\r'))
  assert.match(M, /^D:\d{14}[+-]\d\d'\d\d'$/)
  assert.notEqual(M, wasM)
  assert.deepEqual(rest, was, 'only the text and its date changed, and the old formatted text went')

  // Undo puts back the formatted text and the date too.
  await undo()
  await says(['Is this right?\nPlease check.', 'Yes, checked.', 'Thanks!', 'Accepted set by Ada'], 'undo')
  await becomes(false)
  untouched(marksIn(await engineBytes()), [])
  await redo()
  await says([EDITED, 'Yes, checked.', 'Thanks!', 'Accepted set by Ada'], 'redo')

  // Escape drops what's typed, and leaving the box keeps it.
  await button('Edit comment').click()
  await box.fill('not this')
  await page.keyboard.press('Escape')
  await box.waitFor({ state: 'detached' })
  await says([EDITED, 'Yes, checked.', 'Thanks!', 'Accepted set by Ada'], 'Escape')

  // The first reply asks for a name, and a save meanwhile leaves the focus in the question.
  await button('Reply').click()
  const name = page.getByRole('textbox', { name: 'Your name' })
  await name.waitFor()
  await engineSettled()
  assert.equal(await name.evaluate((el) => el === document.activeElement), true, 'a save took the focus')
  await giveName(page, 'Eli Tester')
  await box.waitFor()
  assert.equal(await box.evaluate((el) => el === document.activeElement), true, 'the box has the focus after the question')
  await box.fill('An answer 🙂')
  await shot('replying')
  await button('Reply').click()
  await says([EDITED, 'Yes, checked.', 'An answer 🙂', 'Thanks!', 'Accepted set by Ada'], 'the reply shows')
  assert.ok((await card.locator('.annot-note-author').allTextContents()).includes('Eli Tester'))

  marks = marksIn(await engineBytes())
  untouched(marks, [5])
  const added = [...marks].filter(([n, m]) => !ORIGINAL.has(n) && m.Contents !== IN_LIST.Contents)
  assert.equal(added.length, 2, `a reply and its popup: ${JSON.stringify(added)}`)
  const [[replyNum, reply], [popupNum, popup]] = added
  assert.equal(reply.Subtype, '/Text')
  assert.equal(reply.Contents, 'An answer 🙂')
  assert.equal(reply.T, 'Eli Tester')
  assert.equal(reply.IRT.trim(), '5 0 R')
  assert.equal(reply.RT, '/R')
  assert.equal(reply.F, '28')
  assert.equal(reply.Name, '/Comment')
  assert.equal(reply.CreationDate, reply.M)
  assert.ok(reply.NM)
  assert.equal(reply.Popup.trim(), `${popupNum} 0 R`)
  assert.equal(popup.Subtype, '/Popup')
  assert.equal(popup.Parent.trim(), `${replyNum} 0 R`)

  // Deleting a reply keeps what others said to it, and takes the review mark on it.
  await card.getByRole('group', { name: 'Reply by Grace' }).getByRole('button', { name: 'Delete reply', exact: true }).click()
  await says([EDITED, 'Thanks!', 'An answer 🙂'], 'the reply to it stays')
  marks = marksIn(await engineBytes())
  untouched(marks, [5, 7, 8, 9])
  assert.ok(!marks.has(7) && !marks.has(9))
  assert.equal(marks.get(8).IRT.trim(), '5 0 R')
  await undo()
  untouched(marksIn(await engineBytes()), [5])
  await redo()

  // Deleting the note takes everything under it, and its popups. Nothing of it stays in the file.
  await button('Delete comment and its 2 replies').click()
  await card.waitFor({ state: 'detached' })
  let bytes = await engineBytes()
  marks = marksIn(bytes)
  untouched(marks, [5, 6, 7, 8, 9])
  assert.deepEqual([...marks.keys()].filter((n) => ORIGINAL.has(n)), nums.filter((n) => n > 9))
  assert.equal(marks.size, nums.length - 5 + 1)
  assert.ok(!Buffer.from(bytes).includes('Thanks!') && !Buffer.from(bytes).includes('WritanRemoved'))
  await undo()
  await undo()
  await undo()
  await undo()
  await becomes(false)
  untouched(marksIn(await engineBytes()), [])

  // A highlight stays when its comment goes. The Delete key takes it all.
  await pick(150, 710, 'Shorten this')
  await button('Delete comment and its reply').click()
  await card.waitFor({ state: 'detached' })
  await view.locator('.annot-selection').waitFor()
  marks = marksIn(await engineBytes())
  untouched(marks, [10, 12])
  assert.ok(!marks.has(12))
  assert.equal(marks.get(10).Contents, undefined)
  assert.equal(marks.get(10).QuadPoints, ORIGINAL.get(10).QuadPoints)
  await undo()
  await says(['Shorten this', 'How much?'], 'undo brings both back')
  await view.locator('.annot-selection').focus()
  await page.keyboard.press('Delete')
  await card.waitFor({ state: 'detached' })
  marks = marksIn(await engineBytes())
  untouched(marks, [10, 11, 12])
  assert.ok(![10, 11, 12].some((n) => marks.has(n)))
  await page.keyboard.press('Control+z')
  await becomes(false)
  untouched(marksIn(await engineBytes()), [])

  // What the file locks. A note that's locked in place can still be edited, and answered.
  await pick(110, 610, 'Locked in place')
  assert.deepEqual([await button('Edit comment').count(), await button('Delete comment').count(), await button('Reply').count()], [1, 0, 1])
  await page.keyboard.press('Delete')
  await page.getByText('is locked in the PDF').waitFor()
  await page.getByRole('button', { name: 'OK' }).click()
  await pick(210, 610, 'Locked words')
  assert.deepEqual([await button('Edit comment').count(), await button('Delete comment').count(), await button('Reply').count()], [0, 1, 1])
  await pick(310, 610, 'Only to read')
  assert.deepEqual([await button('Edit comment').count(), await button('Delete comment').count(), await button('Reply').count()], [0, 0, 0])
  await card.getByRole('img', { name: 'This comment is locked' }).waitFor()
  await shot('locked')

  // A mark kept in the page's list itself, not as an object of its own.
  await pick(510, 410, 'In the list (itself)')
  await button('Delete comment').click()
  await card.waitFor({ state: 'detached' })
  bytes = await engineBytes()
  untouched(marksIn(bytes), [], false)
  assert.ok(!Buffer.from(bytes).includes('In the list'))
  await undo()
  assert.ok(Buffer.from(await engineBytes()).includes('In the list'))
  await becomes(false)

  // Near the bottom of the page there's room for the card, and for the box in it.
  await pick(510, 70, 'At the bottom')
  await button('Reply').click()
  await box.waitFor()
  await shot('bottom')
  const room = await card.evaluate((el) => {
    const [a, b] = [el.getBoundingClientRect(), el.closest('.page').getBoundingClientRect()]
    return a.top >= b.top && a.bottom <= b.bottom && el.scrollHeight <= el.clientHeight + 1
  })
  assert.ok(room, 'the whole card fits on the page')
  await page.keyboard.press('Escape')

  // From the keyboard alone: Tab to the mark, Return to open it, Tab to its buttons, Escape back out.
  await page.keyboard.press('Escape')
  await card.waitFor({ state: 'detached' })
  const spoken = 'Note by Ada: Leave me'
  await view.getByRole('button', { name: spoken }).focus()
  await page.keyboard.press('Enter')
  await card.getByText('Leave me').waitFor()
  await page.keyboard.press('Tab')
  const focused = () => page.evaluate(() => document.activeElement.getAttribute('aria-label'))
  if ((await focused()) === 'Comment') await page.keyboard.press('Tab')
  assert.equal(await focused(), 'Edit comment')
  await page.keyboard.press('Enter')
  await box.waitFor()
  await page.keyboard.press('End')
  await page.keyboard.type(' alone')
  await page.keyboard.press('Tab')
  await page.keyboard.press('Enter')
  await says(['Leave me alone'], 'Save from the keyboard')
  await page.keyboard.press('Escape')
  await card.waitFor({ state: 'detached' })
  assert.equal(await focused(), 'Note by Ada: Leave me alone', 'the focus is back on the mark')

  // Saving takes in what's still being written, and the saved file reads the same.
  await page.keyboard.press('Enter')
  await button('Reply').click()
  await box.fill('Written while saving')
  bytes = await save(file)
  marks = marksIn(bytes)
  untouched(marks, [16])
  assert.equal(marks.get(16).Contents, 'Leave me alone')
  assert.equal([...marks.values()].find((m) => m.IRT?.trim() === '16 0 R').Contents, 'Written while saving')
  await says(['Leave me alone', 'Written while saving'], 'the card shows it')
  // After a save, undo still works, and the next save has it.
  await undo()
  await says(['Leave me alone'], 'undo after a save')
  assert.equal(await dirty(), true)
  marks = marksIn(await save(file))
  assert.equal(marks.size, nums.length + 1)

  // Closing the tab while writing counts as a change.
  await button('Edit comment').click()
  await box.fill('Half a thought')
  await page.evaluate(() => {
    const s = window.__workspace.useWorkspace.getState()
    void s.closeTab(s.activeId)
  })
  const ask = page.getByRole('alertdialog')
  await ask.waitFor()
  await ask.getByRole('button', { name: 'Cancel' }).click()
  await says(['Half a thought'], 'what was being written is kept')
  await undo()
  await becomes(false)
  await page.evaluate(() => {
    const s = window.__workspace.useWorkspace.getState()
    return s.closeTab(s.activeId)
  })

  // A file that doesn't let comments be changed.
  await open(page, closed)
  await view.locator('.page[data-page-number="1"][data-loaded="true"]').waitFor()
  await view.locator('.annot-hit').first().waitFor()
  await pick(410, 610, 'Leave me')
  await card.getByText('doesn’t allow its comments to be changed').waitFor()
  assert.equal(await card.getByRole('button').count(), 0)
  await shot('closed')
  await page.keyboard.press('Delete')
  await page.getByText('doesn’t allow its marks and comments').waitFor()
  await page.getByRole('button', { name: 'OK' }).click()
  assert.equal(await dirty(), false)

  // Encrypted, a deleted comment still goes from the file, and the rest can still be read.
  await open(page, encrypted)
  await view.locator('.page[data-page-number="1"][data-loaded="true"]').waitFor()
  await view.locator('.annot-hit').first().waitFor()
  await pick(410, 610, 'Leave me')
  await button('Delete comment').click()
  await card.waitFor({ state: 'detached' })
  bytes = await engineBytes()
  assert.ok(Buffer.from(bytes).includes('/Encrypt'))
  marks = marksIn(bytes)
  assert.equal(marks.size, nums.length)
  assert.ok(!marks.has(16) && !Buffer.from(bytes).includes('WritanRemoved'))
  const words = await page.evaluate(async (bytes) => {
    const engine = [...window.__pdfEngines].at(-1)
    const { pages } = await engine.call('open', [Uint8Array.from(bytes).buffer, ''])
    return (await engine.call('annotations', [pages[0].key])).map((a) => a.raw.contents)
  }, [...bytes])
  assert.ok(words.includes('Yes, checked.') && !words.includes('Leave me'))

  console.log('Comments can be edited, answered and deleted, and only they change in the file.')
} finally {
  await done(browser, logs)
}
