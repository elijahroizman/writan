// Split view comes back after a restart (#26). The session keeps each pane's file and tab id, and
// restoring gives the panes those ids again. A reload stands in for the restart: localStorage persists.
// ENGINE=webkit node tests/stress/ui/split-session.mjs
import { copyFileSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, check, done, TMP } from './harness.mjs'

const dir = mkdtempSync(join(tmpdir(), 'writan-split-session-'))
const docx = join(dir, 'Contract.docx')
const pdf = join(dir, 'Lease.pdf')
copyFileSync(resolve(import.meta.dirname, '../samples/tracked-contract.docx'), docx)
copyFileSync(resolve(import.meta.dirname, '../../../scripts/tour/Lease.pdf'), pdf)
const firstRatio = 0.3333333333333333

const { browser, page, logs } = await launch()
const ws = (fn, arg) => page.evaluate(([f, a]) => new Function('ws', 'a', `return (${f})(ws, a)`)(window.__workspace.useWorkspace.getState(), a), [fn.toString(), arg])
const state = () =>
  page.evaluate(() => {
    const w = window.__workspace.useWorkspace.getState()
    const path = (id) => w.tabs.find((t) => t.id === id)?.path ?? null
    return { tabs: w.tabs.map((t) => ({ id: t.id, path: t.path })), active: w.activeId, activePath: path(w.activeId), split: w.split, splitPaths: w.split?.map(path) ?? null, ratio: w.splitRatio }
  })
const tabOf = async (path) => (await state()).tabs.find((t) => t.path === path)?.id
const saved = () => page.evaluate(() => JSON.parse(localStorage.getItem('workspace.session') ?? 'null'))
const savedWhen = (test, what) =>
  page
    .waitForFunction(new Function('s', `return (${test})(JSON.parse(localStorage.getItem('workspace.session') ?? 'null'))`), null, { timeout: 5000 })
    .then(() => true, async () => (check(what, false, JSON.stringify(await saved())), false))
// Both panes have their file read and an editor on it.
const panesShown = () =>
  page
    .waitForFunction(() => {
      const w = window.__workspace.useWorkspace.getState()
      return !!w.split && w.split.every((id) => !w.tabs.find((t) => t.id === id)?.deferred && !!window.__workspace.getEditor(id))
    }, null, { timeout: 30000 })
    .then(() => true, () => false)
// Tabs, split view and unsaved changes are all back.
const restoredSession = () => page.waitForFunction(() => window.__workspace?.isSessionRestored(), null, { timeout: 30000 })
const reload = async (count) => {
  await page.reload()
  await restoredSession()
  await page.waitForFunction((n) => window.__workspace.useWorkspace.getState().tabs.length === n, count, { timeout: 15000 })
  return state()
}
// The ids and files of the unsaved changes stored for crash recovery. Reads only a store the app made.
const recoveryDocs = () =>
  page.evaluate(
    () =>
      new Promise((resolve) => {
        const req = indexedDB.open('writan-recovery', 1)
        req.onupgradeneeded = () => req.transaction.abort()
        req.onerror = () => resolve([])
        req.onsuccess = () => {
          const db = req.result
          if (!db.objectStoreNames.contains('docs')) return db.close(), resolve([])
          const get = db.transaction('docs', 'readonly').objectStore('docs').getAll()
          get.onsuccess = () => (db.close(), resolve(get.result.map((d) => ({ id: d.id, path: d.path }))))
          get.onerror = () => (db.close(), resolve([]))
        }
      }),
  )
const recoveryWhen = async (test) => {
  for (const end = Date.now() + 15000; Date.now() < end; await page.waitForTimeout(150)) if (test(await recoveryDocs())) return true
  return false
}
// A Word tab's body text, from what its editor would save.
const wordText = async (id) => {
  const bytes = await page.evaluate(async (tab) => [...(await window.__workspace.getEditor(tab).getBytes())], id)
  const xml = await (await JSZip.loadAsync(Uint8Array.from(bytes))).file('word/document.xml').async('string')
  return [...xml.matchAll(/<w:t(?: [^>]*)?>([^<]*)<\/w:t>/g)].map((m) => m[1]).join('')
}

try {
  await start(page)
  await open(page, [docx, pdf])
  await ws((w, id) => w.activate(id), await tabOf(docx))
  await ws((w, id) => w.splitWith(id), await tabOf(pdf))
  await ws((w, r) => w.setSplitRatio(r), firstRatio)
  check('setup: Word beside PDF', JSON.stringify((await state()).splitPaths) === JSON.stringify([docx, pdf]))
  if (await savedWhen((s) => s?.split?.paths?.[1]?.endsWith('Lease.pdf') && s.split.ratio === 0.3333333333333333, 'the session keeps split view by file')) {
    const s = (await saved()).split
    check('the session keeps the panes by file, the focused pane and the ratio', s.paths[0] === docx && s.paths[1] === pdf && s.focus === 1 && s.ratio === firstRatio, JSON.stringify(s))
  }

  let restored = await reload(2)
  check('a restart puts split view back with the same files', JSON.stringify(restored.splitPaths) === JSON.stringify([docx, pdf]), JSON.stringify(restored))
  check('the pane that had focus has it again', restored.activePath === pdf && restored.split?.[1] === restored.active)
  check('the divider stays where it was', restored.ratio === firstRatio, String(restored.ratio))
  check('both panes load, not only the one in front', await panesShown())
  check('the split view is drawn', (await page.locator('.views[data-split]').count()) === 1)
  await page.screenshot({ path: join(TMP, `split-session-${process.env.ENGINE ?? 'chromium'}.png`) })

  // Leaving split view forgets it.
  await ws((w) => w.splitWith(null))
  await savedWhen((s) => s && !('split' in s), 'leaving split view drops it from the session')
  restored = await reload(2)
  check('after leaving split view a restart opens one pane', restored.split === null, JSON.stringify(restored))

  // The same document in both panes: the copy is made again.
  await ws((w, id) => w.activate(id), await tabOf(docx))
  await ws((w, id) => w.splitWith(id), await tabOf(docx))
  await ws((w) => w.setSplitRatio(0.6))
  check('setup: one document twice', (await state()).tabs.length === 3)
  await savedWhen((s) => s?.split?.paths?.[0] === s?.split?.paths?.[1] && s?.split?.paths?.[0]?.endsWith('Contract.docx'), 'the session keeps a document split with itself')
  restored = await reload(3)
  const [left, right] = restored.split ?? []
  check('a document split with itself comes back as two tabs on the same file', !!left && !!right && left !== right && restored.splitPaths?.every((p) => p === docx), JSON.stringify(restored))
  check('only one copy is made', restored.tabs.filter((t) => t.path === docx).length === 2, JSON.stringify(restored.tabs))
  check('the copy has the focus it had', restored.active === right)
  check('the ratio is kept with the copy', restored.ratio === 0.6, String(restored.ratio))
  check('both copies load', await panesShown())
  // Restoring didn't double the copies on the next restart.
  restored = await reload(3)
  check('a second restart keeps one copy', restored.tabs.filter((t) => t.path === docx).length === 2 && restored.split?.length === 2, JSON.stringify(restored))

  // Unsaved changes made only in the copy come back in the copy, not the first pane on that file.
  await ws((w) => w.splitWith(null))
  await ws((w, id) => w.closeTab(id), restored.split[1])
  await page.evaluate(() => (window.__docxEditor = undefined))
  await ws((w, id) => w.activate(id), await tabOf(docx))
  await ws((w, id) => w.splitWith(id), await tabOf(docx))
  // The copy's editor is the one that gets ready now.
  await page.waitForFunction(() => window.__docxEditor, null, { timeout: 30000 })
  const copy = (await state()).split?.[1]
  await page.evaluate(() => window.__docxEditor.run({ cmd: 'insertText', text: 'RIGHT_PANE_ONLY ' }))
  const marker = 'RIGHT_PANE_ONLY'
  check('setup: the edit is in the copy only', (await wordText(copy)).includes(marker) && !(await wordText((await state()).split[0])).includes(marker))
  check('setup: recovery stores the copy’s changes', await recoveryWhen((docs) => docs.some((d) => d.id === copy)), JSON.stringify(await recoveryDocs()))
  check('the session keeps the panes’ tab ids', (await saved())?.split?.tabs?.[1] === copy, JSON.stringify(await saved()))
  restored = await reload(3)
  check('after a crash the split comes back on one document twice', restored.splitPaths?.every((p) => p === docx) && restored.split?.length === 2, JSON.stringify(restored))
  check('both copies load after the crash', await panesShown())
  const [leftText, rightText] = await Promise.all(restored.split.map(wordText))
  check('the right pane gets back the changes made in it', rightText.includes(marker), rightText.slice(0, 200))
  check('the left pane stays as the file is', !leftText.includes(marker), leftText.slice(0, 200))
  const dirtyOf = (id) => page.evaluate((t) => window.__workspace.useWorkspace.getState().tabs.find((x) => x.id === t)?.dirty, id)
  check('only the right pane is unsaved', (await dirtyOf(restored.split[1])) === true && (await dirtyOf(restored.split[0])) === false)
  check('the pane that had the changes has focus', restored.active === restored.split[1])
  check('the copy keeps its tab id, so recovery and the session agree on it', restored.split[1] === copy, JSON.stringify(restored.split))

  // A restart that stops before recovery can write anything still finds the right pane on the next
  // restart. For one page load, every write to the recovery stores fails, as when the app is closed
  // before they commit.
  await page.addInitScript(() => {
    if (localStorage.getItem('test.blockRecoveryWrites') !== '1') return
    localStorage.removeItem('test.blockRecoveryWrites')
    for (const name of ['put', 'add', 'delete', 'clear']) {
      const write = IDBObjectStore.prototype[name]
      IDBObjectStore.prototype[name] = function (...args) {
        if (this.transaction.db.name.startsWith('writan-recovery')) throw new DOMException('Blocked by the test', 'AbortError')
        return write.apply(this, args)
      }
    }
  })
  await page.evaluate(() => localStorage.setItem('test.blockRecoveryWrites', '1'))
  const beforeBlocked = JSON.stringify(await recoveryDocs())
  restored = await reload(3)
  check('with recovery writes failing, the right pane still gets its changes back', (await panesShown()) && (await wordText(restored.split[1])).includes(marker))
  await savedWhen((s) => s?.split?.tabs?.length === 2, 'the session keeps the panes’ tab ids again')
  check('setup: nothing was written to recovery during that restart', JSON.stringify(await recoveryDocs()) === beforeBlocked, JSON.stringify(await recoveryDocs()))
  check('the session names the panes as recovery stores them', JSON.stringify((await saved())?.split?.tabs) === JSON.stringify(restored.split) && restored.split[1] === copy, JSON.stringify((await saved())?.split))
  restored = await reload(3)
  check('both copies load after the second restart', await panesShown())
  const [leftAgain, rightAgain] = await Promise.all(restored.split.map(wordText))
  check('after a second restart the changes are still in the right pane', rightAgain.includes(marker), rightAgain.slice(0, 200))
  check('and still not in the left pane', !leftAgain.includes(marker), leftAgain.slice(0, 200))
  // Throw the changes away so the next restarts start clean.
  await page.evaluate((id) => {
    const w = window.__workspace.useWorkspace
    w.setState({ tabs: w.getState().tabs.map((t) => (t.id === id ? { ...t, dirty: false, recovered: false } : t)) })
  }, restored.split[1])

  // A pane whose file is gone: the other pane opens on its own.
  await ws((w, id) => w.closeTab(id), restored.split[1])
  check('closing the copy drops its stored changes', await recoveryWhen((docs) => docs.length === 0), JSON.stringify(await recoveryDocs()))
  await ws((w, id) => w.activate(id), await tabOf(docx))
  await ws((w, id) => w.splitWith(id), await tabOf(pdf))
  await savedWhen((s) => s?.split?.paths?.[1]?.endsWith('Lease.pdf'), 'the session keeps Word beside PDF again')
  rmSync(pdf)
  restored = await reload(1)
  check('with one pane’s file gone, the other opens alone', restored.split === null && restored.tabs.length === 1 && restored.activePath === docx, JSON.stringify(restored))
  await savedWhen((s) => s && !('split' in s) && s.paths.length === 1, 'the session forgets the broken split')
  check('the missing file shows no error', (await page.locator('.dialog').count()) === 0)

  // Both panes' files gone: back to Home.
  copyFileSync(resolve(import.meta.dirname, '../../../scripts/tour/Lease.pdf'), pdf)
  await open(page, pdf)
  await ws((w, id) => w.activate(id), await tabOf(docx))
  await ws((w, id) => w.splitWith(id), await tabOf(pdf))
  await savedWhen((s) => s?.split?.paths?.length === 2, 'the session keeps the split once more')
  rmSync(pdf)
  rmSync(docx)
  await page.reload()
  await restoredSession()
  restored = await state()
  check('with both files gone, Home shows and nothing is split', restored.tabs.length === 0 && restored.split === null && restored.active === 'home', JSON.stringify(restored))
} finally {
  rmSync(dir, { recursive: true, force: true })
  await done(browser, logs)
}
