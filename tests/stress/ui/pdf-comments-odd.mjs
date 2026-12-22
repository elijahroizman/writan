// Comments in PDFs that aren't put together the usual way: names used twice, replies that go round
// in a circle or to another page, popups that repeat the text, a turned page, and marks kept in the
// page's list itself. Each edit has to reach the right mark, and nothing else may change.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { makePdf, mark, marksIn } from '../gen/comments-pdf.mjs'
import { launch, start, open, done, TMP } from './harness.mjs'

const link = '<< /Type /Annot /Subtype /Link /Rect [10 10 60 20] /Border [0 0 0] /A << /S /URI /URI (https://example.com) >> >>'
const text = (x, y, body) => mark('Text', [x, y, x + 20, y + 20], `/F 28 /T (Ada) ${body}`)
const pdf = makePdf([
  '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [16 0 R] /DR << /Font << /H 17 0 R >> >> /DA (/H 12 Tf 0 g) >> >>',
  '<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>',
  `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Rotate 90 /Annots [5 0 R 6 0 R 7 0 R 8 0 R 9 0 R 10 0 R 11 0 R 12 0 R 13 0 R 18 0 R ${link}] >>`,
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [14 0 R 15 0 R 19 0 R] >>',
  // 5 and 6 have the same name, and 7 replies to the second.
  text(100, 700, '/NM (same) /Contents (First)'),
  text(200, 700, '/NM (same) /Contents (Second)'),
  text(200, 700, '/Contents (To the second) /IRT 6 0 R'),
  // Two that reply to each other.
  text(100, 600, '/Contents (Round) /IRT 9 0 R'),
  text(200, 600, '/Contents (And round) /IRT 8 0 R'),
  mark('Highlight', [100, 500, 200, 520], '/F 4 /T (Ada) /Contents (Words) /C [1 1 0] /QuadPoints [100 520 200 520 100 500 200 500] /Popup 11 0 R'),
  mark('Popup', [612, 400, 792, 520], '/Contents (Words) /T (Ada) /Parent 10 0 R'),
  text(300, 600, '/Contents (To the next page) /IRT 14 0 R'),
  mark('Square', [300, 300, 400, 400], '/F 4 /T (Ada) /Contents (A box) /C [1 0 0] /M (D:20260301100000Z)'),
  text(100, 700, '/Contents (On the next page)'),
  text(300, 700, '/Contents (Nobody touches this)'),
  '<< /FT /Tx /T (Name) /V () /DA (/H 12 Tf 0 g) /Kids [18 0 R 19 0 R] >>',
  '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
  '<< /Type /Annot /Subtype /Widget /Parent 16 0 R /Rect [300 200 500 220] /F 4 /P 3 0 R >>',
  '<< /Type /Annot /Subtype /Widget /Parent 16 0 R /Rect [300 200 500 220] /F 4 /P 4 0 R >>',
])
mkdirSync(TMP, { recursive: true })
const file = join(TMP, 'comments-odd.pdf')
writeFileSync(file, pdf, 'latin1')
const was = [0, 1].map((i) => marksIn(Uint8Array.from(Buffer.from(pdf, 'latin1')), i))

const { browser, page, logs } = await launch({
  scale: 1,
  init: () => {
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } }))
    localStorage.setItem('workspace.name', 'Eli Tester')
  },
})
const view = page.locator('.view[data-active="true"]')
const card = view.locator('.annot-note')
const box = card.locator('textarea')
const marked = (name) => view.locator('.page[data-page-number="1"]').getByRole('button', { name, exact: true })
const pick = async (name) => {
  await page.keyboard.press('Escape')
  await card.waitFor({ state: 'detached' })
  await marked(name).focus()
  await page.keyboard.press('Enter')
  await card.waitFor()
}
const texts = () => card.locator('.annot-note-text').allTextContents()
const saved = async () => {
  const bytes = Uint8Array.from(await page.evaluate(async () => [...new Uint8Array(await [...window.__pdfEngines].at(-1).call('save', []))]))
  return [marksIn(bytes), marksIn(bytes, 1)]
}
/** Every mark in the file but `touched` is as it was, on both pages. */
const untouched = (now, touched) => {
  for (const i of [0, 1]) for (const [n, m] of was[i]) if (!touched.includes(n)) assert.deepEqual(now[i].get(n), m, `mark ${n} changed`)
}
const undo = async () => {
  await view.getByRole('button', { name: /^Undo/ }).click()
  await page.waitForTimeout(150)
}
const edit = async (name, words) => {
  await pick(name)
  await card.getByRole('button', { name: 'Edit comment' }).click()
  await box.fill(words)
  await page.keyboard.press('Control+Enter')
}

try {
  await start(page)
  await open(page, file)
  await view.locator('.page[data-page-number="1"][data-loaded="true"]').waitFor()
  await marked('Note by Ada: First').waitFor()
  untouched(await saved(), [])

  // Two with one name are two comments, each with its own replies.
  await pick('Note by Ada: First')
  assert.deepEqual(await texts(), ['First'])
  await pick('Note by Ada: Second')
  assert.deepEqual(await texts(), ['Second', 'To the second'])
  await edit('Note by Ada: Second', 'Second, changed')
  await card.getByText('Second, changed').waitFor()
  let now = await saved()
  untouched(now, [6])
  assert.deepEqual([now[0].get(6).Contents, now[0].get(6).NM], ['Second, changed', 'same'])
  await pick('Note by Ada: First')
  await card.getByRole('button', { name: 'Delete comment' }).click()
  await card.waitFor({ state: 'detached' })
  now = await saved()
  untouched(now, [5, 6])
  assert.ok(!now[0].has(5))
  await undo()
  await undo()
  untouched(await saved(), [])

  // Ones that reply to each other can be reached from the keyboard, as one conversation.
  await pick('Note by Ada: Round')
  assert.deepEqual(await texts(), ['Round', 'And round'])

  // A popup that repeats a comment isn't another one.
  assert.equal(await view.getByRole('button', { name: /Words/ }).count(), 1)
  await edit('Highlight by Ada: Words', 'Fewer words')
  await card.getByText('Fewer words').waitFor()
  now = await saved()
  untouched(now, [10])
  await undo()

  // Moved before the card has the new text, a mark keeps the new text.
  await pick('Mark by Ada: A box')
  const key = Number(await view.locator('.page[data-page-number="1"] .text-layer').getAttribute('data-key'))
  await page.evaluate(async (key) => {
    const engine = [...window.__pdfEngines].at(-1)
    const box = (await engine.call('annotations', [key])).find((a) => a.raw.contents === 'A box')
    await engine.call('setNote', [key, { id: box.id, num: box.num }, { contents: 'A new box', modified: 'D:20270101000000Z' }])
    await engine.call('updateAnnotation', [key, { ...box.raw, rect: { ...box.raw.rect, origin: { x: 10, y: 10 } } }])
  }, key)
  now = await saved()
  untouched(now, [13])
  assert.deepEqual([now[0].get(13).Contents, now[0].get(13).M], ['A new box', 'D:20270101000000Z'])
  assert.notEqual(now[0].get(13).Rect, was[0].get(13).Rect)

  // Typing letters that need a font reads every page the field is on, and changes only the field.
  const field = view.locator('.page[data-page-number="1"] .form-field').first()
  await page.keyboard.press('Escape')
  await field.focus()
  await page.keyboard.type('Привет')
  await page.keyboard.press('Tab')
  await page.waitForFunction(() => {
    const s = window.__workspace.useWorkspace.getState()
    return s.tabs.find((t) => t.id === s.activeId).dirty
  })
  await page.evaluate(async () => {
    const engine = [...window.__pdfEngines].at(-1)
    while (engine.drawing) await engine.drawing
  })
  now = await saved()
  untouched(now, [13, 18, 19])

  // A reply on a page that's turned lies where its mark does.
  await pick('Note by Ada: First')
  await card.getByRole('button', { name: 'Reply' }).click()
  await box.fill('On its side')
  await page.keyboard.press('Control+Enter')
  await card.getByText('On its side').waitFor()
  now = await saved()
  const reply = [...now[0].values()].find((m) => m.Contents === 'On its side')
  assert.equal(reply.Rect, was[0].get(5).Rect)
  assert.equal(parseInt(reply.IRT), 5)
  console.log('Comments in unusual PDFs change where they should, and nowhere else.')
} finally {
  await done(browser, logs)
}
