// Home's Recent cards show a preview drawn while each file was open (src/lib/previews). It is
// kept across reloads without being drawn again, and goes when the file leaves Recent: removed
// from Recent, aged out under "Keep recent files", or with the whole history cleared.
import { resolve } from 'node:path'
import { launch, start, open, check, done } from './harness.mjs'

const SAMPLES = resolve(import.meta.dirname, '../samples')
const md = resolve(SAMPLES, 'S1-markdown-latin1.md')
const docx = resolve(SAMPLES, 'S2-docx-css-font-names.docx')
const encrypted = resolve(SAMPLES, '../corpus/files/irs-fw9-password.pdf')

const { browser, page, logs } = await launch({ init: () => {
  localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false } }))
} })

/** Read the stored preview metadata without loading the pictures into Node. */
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
            res(Object.fromEntries(r.result.map((p) => [p.path, { type: p.type, size: p.bytes.byteLength, width: p.width, at: p.at, stamp: p.stamp }])))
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

  await open(page, encrypted)
  await page.getByPlaceholder('Password', { exact: true }).fill('corpus')
  await page.getByRole('button', { name: 'Unlock' }).click()
  await page.locator('.password-box').waitFor({ state: 'detached' })
  check('an unlocked PDF cannot produce a thumbnail', await page.evaluate(async () => {
    const w = window.__workspace
    return (await w.getEditor(w.useWorkspace.getState().activeId).preview()) === null
  }))

  await page.evaluate((path) => {
    const ws = window.__workspace.useWorkspace.getState()
    return ws.closeTab(ws.tabs.find((t) => t.path === path).id)
  }, md)
  await open(page, md)
  const saved = (await until((s) => s[md], 'the saved Markdown preview'))[md]
  await page.evaluate(() => {
    const w = window.__workspace
    w.getEditor(w.useWorkspace.getState().activeId).viewMode('write')
  })
  await page.locator('.view[data-active=true] .cm-content').click()
  await page.keyboard.insertText('Discard this preview text')
  await page.waitForFunction(() => {
    const ws = window.__workspace.useWorkspace.getState()
    return ws.tabs.find((t) => t.id === ws.activeId)?.dirty
  })
  // Give the old edit-triggered capture time to run before discarding.
  await page.waitForTimeout(4000)
  await page.evaluate(() => void window.__workspace.useWorkspace.getState().closeTab())
  await page.getByRole('button', { name: 'Don’t Save' }).click()
  await page.waitForFunction((path) => !window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === path), md)
  check('discarding edits keeps the saved thumbnail', (await stored())[md]?.at === saved.at)

  // Save As over a different recent file with a cached preview. The destination's image must be redrawn.
  const dest = resolve(SAMPLES, 'S2-markdown-crlf.md')
  await open(page, dest)
  const oldDest = (await until((s) => s[dest], 'the destination preview'))[dest]
  await page.evaluate(() => window.__workspace.useWorkspace.getState().closeTab())
  await open(page, md)
  // Let the source reuse its cached preview before Save As.
  await page.waitForTimeout(2000)
  const wrote = await page.evaluate((path) => window.__workspace.useWorkspace.getState().save(undefined, { to: path }), dest)
  check('Save As overwrote the destination', wrote)
  const replaced = (await until((s) => s[dest] && s[dest].stamp !== oldDest.stamp, 'the replacement preview'))[dest]
  check('Save As redraws the destination thumbnail', replaced.at !== oldDest.at)
  check('the unlocked PDF stays out of the preview cache', !(await stored())[encrypted])
} catch (err) {
  check('home previews', false, err.message)
} finally {
  await done(browser, logs)
}
