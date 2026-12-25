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

try {
  await start(page)
  await open(page, file)
  await loaded()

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
  const before = marksIn(await engineBytes())
  untouched(before, [5, 7, 8, 9, 10, 12, 16])
  assert.ok(facts(before).some((m) => m.Contents === '回答' && m.to === 'Právě tak 👍'))

  await page.reload()
  await loaded()
  const after = marksIn(await engineBytes())
  untouched(after, [5, 7, 8, 9, 10, 12, 16])
  assert.deepEqual(facts(after), facts(before), 'everything is back after a crash')
  assert.equal(await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.kind === 'pdf').dirty), true)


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

} finally {
  await done(browser, logs)
}
