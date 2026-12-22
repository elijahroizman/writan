// Changed comments in a PDF outlive a crash, from the journal of edits alone and from a copy of the
// file. A deleted one stays out of copies of the page, and changing one asks before it breaks a signature.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { commentsPdf, marksIn, untouched } from '../gen/comments-pdf.mjs'
import { launch, start, open, done, signedPdf, TMP } from './harness.mjs'

mkdirSync(TMP, { recursive: true })
const file = join(TMP, 'comments-kept.pdf')
writeFileSync(file, commentsPdf, 'latin1')
const signed = join(TMP, 'comments-signed.pdf')
const signedText = signedPdf(true, '<< /Type /Annot /Subtype /Text /F 28 /Rect [100 700 120 720] /T (Ada) /Contents (Signed and noted) >>')
writeFileSync(signed, signedText, 'latin1')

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
const button = (name) => card.getByRole('button', { name, exact: true })
const loaded = () => view.locator('.annot-hit').first().waitFor()
const pick = async (label) => {
  await page.keyboard.press('Escape')
  await card.waitFor({ state: 'detached' })
  await view.getByRole('button', { name: label }).focus()
  await page.keyboard.press('Enter')
  await card.waitFor()
}
const engineBytes = async () => Uint8Array.from(await page.evaluate(async () => [...new Uint8Array(await [...window.__pdfEngines].at(-1).call('save', []))]))
const count = (name, store) =>
  page.evaluate(
    ([name, store]) =>
      new Promise((resolve) => {
        const req = indexedDB.open(name, 1)
        // Not made yet: leave it to the app.
        req.onupgradeneeded = () => req.transaction.abort()
        req.onerror = () => resolve(0)
        req.onsuccess = () => {
          const all = req.result.transaction(store, 'readonly').objectStore(store).getAll()
          all.onsuccess = () => {
            resolve(all.result.length)
            req.result.close()
          }
        }
      }),
    [name, store],
  )
const journal = async (want) => {
  for (let tries = 0; tries < 100; tries++) {
    if ((await count('writan-recovery-wal', 'ops')) === want) return
    await page.waitForTimeout(100)
  }
  assert.equal(await count('writan-recovery-wal', 'ops'), want, 'edits in the journal')
}
const undo = () => view.getByRole('button', { name: /^Undo/ }).click()
/** What each mark says and is called, without the numbers and names a new copy gets. */
const facts = (marks) => {
  const byNum = new Map(marks)
  return [...marks.values()].map(({ Contents, T, M, CreationDate, RC, F, Rect, Subtype, IRT }) => ({ Contents, T, M, CreationDate, RC, F, Rect, Subtype, to: IRT && byNum.get(parseInt(IRT))?.Contents }))
}
const spy = () =>
  page.evaluate(() => {
    const engine = [...window.__pdfEngines].at(-1)
    const call = engine.call.bind(engine)
    window.__saves = 0
    engine.call = (method, ...rest) => {
      if (method === 'save') window.__saves++
      return call(method, ...rest)
    }
  })

try {
  await start(page)
  await open(page, file)
  await loaded()
  await spy()

  // Each change is a few hundred bytes in the journal, never a copy of the file.
  await pick(/^Note by Ada: Is this right/)
  await button('Edit comment').click()
  await box.fill('Právě tak 👍')
  await page.keyboard.press('Control+Enter')
  await journal(1)
  await button('Reply').click()
  await box.fill('回答')
  await page.keyboard.press('Control+Enter')
  await journal(2)
  await card.getByRole('group', { name: 'Reply by Grace' }).getByRole('button', { name: 'Delete reply', exact: true }).click()
  await journal(3)
  // Taken away and put back, then changed again: the journal knows it as the same mark.
  await pick('Note by Ada: Leave me')
  await button('Delete comment').click()
  await journal(4)
  await undo()
  await journal(5)
  await pick('Note by Ada: Leave me')
  await button('Edit comment').click()
  await box.fill('Left')
  await page.keyboard.press('Control+Enter')
  await journal(6)
  // A comment taken off a highlight.
  await pick(/^Highlight by Ada/)
  await button('Delete comment and its reply').click()
  await journal(7)
  assert.equal(await page.evaluate(() => window.__saves), 0, 'no copy of the file was made')
  const before = marksIn(await engineBytes())
  untouched(before, [5, 7, 8, 9, 10, 12, 16])
  assert.ok(facts(before).some((m) => m.Contents === '回答' && m.to === 'Právě tak 👍'))

  await page.reload()
  await loaded()
  const after = marksIn(await engineBytes())
  untouched(after, [5, 7, 8, 9, 10, 12, 16])
  assert.deepEqual(facts(after), facts(before), 'everything is back after a crash')
  assert.equal(await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.kind === 'pdf').dirty), true)

  // Undoing a deletion the recovered copy no longer has can't go in the journal: a copy is kept.
  await pick('Note by Ada: At the bottom')
  await button('Delete comment').click()
  await page.waitForTimeout(300)
  await undo()
  await view.getByRole('button', { name: 'Note by Ada: At the bottom' }).waitFor()
  assert.deepEqual(facts(marksIn(await engineBytes())), facts(before))
  await page.waitForTimeout(1500)
  await page.reload()
  await loaded()
  assert.deepEqual(facts(marksIn(await engineBytes())), facts(before), 'and after a second one')

  // Copies of the page, and pages taken out into a file, leave a deleted comment behind.
  await pick('Note by Ada: Left')
  await button('Delete comment').click()
  await view.getByRole('button', { name: 'Note by Ada: Left' }).waitFor({ state: 'detached' })
  const key = Number(await view.locator('.text-layer').first().getAttribute('data-key'))
  const copy = await page.evaluate(async (key) => {
    const engine = [...window.__pdfEngines].at(-1)
    const out = new Uint8Array(await engine.call('extract', [[key]]))
    const { pages } = await engine.call('duplicate', [key])
    const second = await engine.call('annotations', [pages[1].key])
    const flat = new Uint8Array(await engine.call('flatten', []))
    return { out: [...out], second: second.map((a) => a.raw.contents), saved: [...new Uint8Array(await engine.call('save', []))], flat: flat.length }
  }, key)
  for (const bytes of [copy.out, copy.saved]) assert.ok(!Buffer.from(bytes).includes('(Left)') && !Buffer.from(bytes).includes('WritanRemoved'))
  assert.ok(!copy.second.includes('Left') && copy.second.includes('At the bottom'))
  assert.ok(copy.flat > 0)

  // A signed file asks first, and Cancel leaves it as it was.
  await open(page, signed)
  await loaded()
  await pick('Note by Ada: Signed and noted')
  await button('Edit comment').click()
  await box.fill('Changed after signing')
  await page.keyboard.press('Control+Enter')
  await card.getByText('Changed after signing').waitFor()
  await page.evaluate(() => void window.__workspace.useWorkspace.getState().save(window.__workspace.useWorkspace.getState().activeId))
  const ask = page.getByRole('alertdialog')
  await ask.waitFor()
  assert.match(await ask.textContent(), /signature/i)
  await ask.getByRole('button', { name: 'Cancel', exact: true }).click()
  assert.equal(await page.evaluate((p) => window.__fake.files.has(p), signed), false)
  await undo()
  await card.getByText('Signed and noted').waitFor()
  await page.waitForFunction(() => {
    const s = window.__workspace.useWorkspace.getState()
    return !s.tabs.find((t) => t.id === s.activeId).dirty
  })

  console.log('Changed comments survive a crash, stay out of copies once deleted, and ask before breaking a signature.')
} finally {
  await done(browser, logs)
}
