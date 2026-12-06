// Home's Recent cards show a preview drawn while each file was open (src/lib/previews). It is
// kept across reloads without being drawn again, and goes when the file leaves Recent: removed
// from Recent, aged out under "Keep recent files", or with the whole history cleared.
import { resolve } from 'node:path'
import { launch, start, open, check, done } from './harness.mjs'

const SAMPLES = resolve(import.meta.dirname, '../samples')
const md = resolve(SAMPLES, 'S1-markdown-latin1.md')
const docx = resolve(SAMPLES, 'S2-docx-css-font-names.docx')

const { browser, page, logs } = await launch()

/** What the preview store holds: path → { type, size, at }. */
const stored = () =>
  page.evaluate(
    () =>
      new Promise((res, rej) => {
        const q = indexedDB.open('writan-previews', 1)
        q.onupgradeneeded = () => q.result.createObjectStore('previews', { keyPath: 'path' })
        q.onerror = () => rej(q.error)
        q.onsuccess = () => {
          const r = q.result.transaction('previews').objectStore('previews').getAll()
          r.onsuccess = () => {
            q.result.close()
            res(Object.fromEntries(r.result.map((p) => [p.path, { type: p.type, size: p.bytes.byteLength, width: p.width, at: p.at }])))
          }
        }
      }),
  )
async function until(test, what, timeout = 15000) {
  const end = Date.now() + timeout
  for (;;) {
    const s = await stored()
    if (test(s)) return s
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}: ${JSON.stringify(s)}`)
    await page.waitForTimeout(250)
  }
}
const home = async () => {
  await page.locator('.tab-home').click()
  await page.locator('.home').waitFor()
}

try {
  await start(page)
  await open(page, md)
  await page.locator('.view[data-active=true] .cm-content').waitFor({ state: 'attached' })
  await open(page, docx)
  await page.waitForFunction(() => !!window.__docxEditor, null, { timeout: 15000 })

  const first = await until((s) => s[md] && s[docx], 'both previews')
  check('a preview is drawn for each open file', !!first[md] && !!first[docx])
  check('previews are small pictures', Object.values(first).every((p) => /^image\/(webp|jpeg)$/.test(p.type) && p.size < 60_000 && p.width <= 320), Object.values(first).map((p) => `${p.type} ${p.size} B`).join(', '))

  await home()
  await page.locator('.rt-shot img').nth(1).waitFor()
  check('Home shows both previews', (await page.locator('.rt-shot img').count()) === 2)

  // Reload: the session reopens both files, which haven't changed, so nothing is drawn again.
  await page.reload()
  await page.waitForFunction(() => window.__workspace?.useWorkspace.getState().tabs.length === 2, null, { timeout: 15000 })
  await page.waitForTimeout(4000)
  const after = await stored()
  check('previews survive a reload', !!after[md] && !!after[docx])
  check('an unchanged file is not drawn again', after[md]?.at === first[md].at && after[docx]?.at === first[docx].at)
  await home()
  await page.locator('.rt-shot img').nth(1).waitFor()
  check('Home shows them after the reload', (await page.locator('.rt-shot img').count()) === 2)

  // Aged out: the Word file was last opened long ago, so launch forgets it, and its preview.
  await page.evaluate(async (p) => {
    const ws = window.__workspace.useWorkspace.getState()
    await ws.closeTab(ws.tabs.find((t) => t.path === p).id)
    const recents = JSON.parse(localStorage.getItem('workspace.recents')).map((r) => (r.path === p ? { ...r, openedAt: 1 } : r))
    localStorage.setItem('workspace.recents', JSON.stringify(recents))
  }, docx)
  await page.reload()
  await page.waitForFunction(() => !!window.__workspace)
  await until((s) => !s[docx], 'the aged-out preview to go')
  check('a file that ages out of Recent loses its preview', !(await stored())[docx])

  // Removed from Recent with the card's menu.
  await home()
  await page.getByRole('button', { name: 'More for S1-markdown-latin1.md' }).click()
  await page.getByRole('menuitem', { name: 'Remove from Recent' }).click()
  await until((s) => !s[md], 'the removed preview to go')
  check('Remove from Recent removes the preview', !(await stored())[md])

  // Cleared with the rest of the history (Settings › General and the command palette).
  await open(page, docx)
  await until((s) => !!s[docx], 'a new preview')
  await page.evaluate(() => window.__workspace.useWorkspace.getState().clearRecents())
  await until((s) => Object.keys(s).length === 0, 'the store to empty')
  check('clearing recent files removes every preview', Object.keys(await stored()).length === 0)
} catch (err) {
  check('home previews', false, err.message)
} finally {
  await done(browser, logs)
}
