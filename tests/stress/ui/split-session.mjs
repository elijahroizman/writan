// Split view comes back after a restart (#26). The session keeps each pane's file, not its tab
// id, since ids change on every launch. A reload stands in for the restart: localStorage persists.
// ENGINE=webkit node tests/stress/ui/split-session.mjs
import { copyFileSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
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
const reload = async (count) => {
  await page.reload()
  await page.waitForFunction((n) => window.__workspace?.useWorkspace.getState().tabs.length === n, count, { timeout: 15000 })
  // Let the restore finish: split view goes back after the files open.
  await page.waitForTimeout(800)
  return state()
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

  // A pane whose file is gone: the other pane opens on its own.
  await ws((w, id) => w.closeTab(id), restored.split[1])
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
  await page.waitForFunction(() => window.__workspace?.useWorkspace.getState())
  await page.waitForTimeout(800)
  restored = await state()
  check('with both files gone, Home shows and nothing is split', restored.tabs.length === 0 && restored.split === null && restored.active === 'home', JSON.stringify(restored))
} finally {
  rmSync(dir, { recursive: true, force: true })
  await done(browser, logs)
}
