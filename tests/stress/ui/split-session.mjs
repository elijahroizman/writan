// Split view comes back after a restart (#26). The session keeps each pane's file. A document split
// with itself comes back as one tab. A reload stands in for the restart: localStorage persists.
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

  // The same document in both panes comes back as one tab, with the changes made in the copy.
  await page.evaluate(() => (window.__docxEditor = undefined))
  await ws((w, id) => w.activate(id), await tabOf(docx))
  await ws((w, id) => w.splitWith(id), await tabOf(docx))
  check('setup: one document twice', (await state()).tabs.length === 3)
  // The copy's editor is the one that gets ready now.
  await page.waitForFunction(() => window.__docxEditor, null, { timeout: 30000 })
  const copy = (await state()).split?.[1]
  await page.evaluate(() => window.__docxEditor.run({ cmd: 'insertText', text: 'RIGHT_PANE_ONLY ' }))
  const marker = 'RIGHT_PANE_ONLY'
  check('setup: the edit is in the copy only', (await wordText(copy)).includes(marker) && !(await wordText((await state()).split[0])).includes(marker))
  check('setup: recovery stores the copy’s changes', await recoveryWhen((docs) => docs.some((d) => d.id === copy)), JSON.stringify(await recoveryDocs()))
  await savedWhen((s) => s && !('split' in s) && s.paths.filter((p) => p.endsWith('Contract.docx')).length === 2, 'the session leaves out a document split with itself')
  restored = await reload(2)
  check('a document split with itself comes back as one tab with no split', restored.split === null && restored.tabs.filter((t) => t.path === docx).length === 1, JSON.stringify(restored))
  const single = await tabOf(docx)
  check('that tab is in front', restored.active === single)
  let recoveredText = ''
  for (const end = Date.now() + 30000; Date.now() < end && !recoveredText.includes(marker); await page.waitForTimeout(250)) {
    recoveredText = await wordText(single).catch(() => '')
  }
  check('the tab gets back the changes made in the copy', recoveredText.includes(marker), recoveredText.slice(0, 200))
  const dirtyOf = (id) => page.evaluate((t) => window.__workspace.useWorkspace.getState().tabs.find((x) => x.id === t)?.dirty, id)
  check('the tab is unsaved', (await dirtyOf(single)) === true)
  // Throw the changes away so the next restarts start clean, then open the file again.
  await page.evaluate((id) => {
    const w = window.__workspace.useWorkspace
    w.setState({ tabs: w.getState().tabs.map((t) => (t.id === id ? { ...t, dirty: false, recovered: false } : t)) })
  }, single)
  await ws((w, id) => w.closeTab(id), single)
  check('closing the tab drops its stored changes', await recoveryWhen((docs) => docs.length === 0), JSON.stringify(await recoveryDocs()))
  await open(page, docx)

  // A session that names the same file for both panes still opens one tab.
  await page.evaluate((path) => {
    const s = JSON.parse(localStorage.getItem('workspace.session'))
    localStorage.setItem('workspace.session', JSON.stringify({ ...s, active: path, split: { paths: [path, path], focus: 1, ratio: 0.6 } }))
  }, docx)
  restored = await reload(2)
  check('a saved split of one file twice opens that file once, unsplit', restored.split === null && restored.tabs.filter((t) => t.path === docx).length === 1 && restored.activePath === docx, JSON.stringify(restored))

  // A duplicated Word tab beside a PDF: the session can't tell the copies apart by file, so it leaves
  // the split out, and the restart opens the tabs without one.
  const original = await tabOf(docx)
  await ws((w, id) => w.activate(id), original)
  // The only Word editor open is the original's.
  await page.waitForFunction((id) => window.__docxEditor && window.__workspace.getEditor(id), original, { timeout: 30000 })
  await page.evaluate(() => window.__docxEditor.run({ cmd: 'insertText', text: 'ORIGINAL_COPY ' }))
  await page.evaluate(() => (window.__docxEditor = undefined))
  await ws((w, id) => w.duplicateTab(id), original)
  await page.waitForFunction((p) => window.__workspace.useWorkspace.getState().tabs.filter((t) => t.path === p).length === 2, docx, { timeout: 15000 })
  const duplicate = (await state()).tabs.filter((t) => t.path === docx && t.id !== original)[0].id
  await ws((w, id) => w.activate(id), duplicate)
  // The duplicate's editor is the one that gets ready now.
  await page.waitForFunction((id) => window.__docxEditor && window.__workspace.getEditor(id), duplicate, { timeout: 30000 })
  await page.evaluate(() => window.__docxEditor.run({ cmd: 'insertText', text: 'DUPLICATE_COPY ' }))
  await ws((w, id) => w.splitWith(id), await tabOf(pdf))
  const dupState = await state()
  check('setup: the duplicate beside the PDF', dupState.split?.[0] === duplicate && dupState.splitPaths?.[1] === pdf, JSON.stringify(dupState))
  check('setup: the copies differ', (await wordText(duplicate)).includes('DUPLICATE_COPY') && !(await wordText(original)).includes('DUPLICATE_COPY'))
  await savedWhen((s) => s && !('split' in s) && s.paths.filter((p) => p.endsWith('Contract.docx')).length === 2, 'the session leaves out a split whose file is open in two tabs')
  await page.reload()
  await restoredSession()
  restored = await state()
  check('a duplicated Word tab beside a PDF comes back with no split', restored.split === null, JSON.stringify(restored))
  // Throw the changes away and start again from one tab per file.
  await page.evaluate(() => {
    const w = window.__workspace.useWorkspace
    w.setState({ tabs: w.getState().tabs.map((t) => ({ ...t, dirty: false, recovered: false })) })
  })
  for (const t of (await state()).tabs.filter((x) => x.path === docx)) await ws((w, id) => w.closeTab(id), t.id)
  check('closing the copies drops their stored changes', await recoveryWhen((docs) => docs.length === 0), JSON.stringify(await recoveryDocs()))
  await open(page, docx)

  // A pane whose file is gone: the other pane opens on its own.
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
