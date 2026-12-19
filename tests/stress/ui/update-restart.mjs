// Install and restart (src/App.tsx keepForRestart) comes back where it was, the way crash recovery
// does: no save-or-discard question, and after the restart the same tabs, the same tab in front,
// split view and the unsaved edits, untitled documents included. This is the Windows path, where
// the installer exits the app as soon as it starts. The reload stands in for the new version.
// ENGINE=webkit node tests/stress/ui/update-restart.mjs
import { join, resolve } from 'node:path'
import { launch, start, open, tabs, check, done, shot, TMP } from './harness.mjs'

const samples = resolve(import.meta.dirname, '../samples')
const text = join(samples, 'S1-text-utf16le-bom.txt')
const left = join(samples, 'L1-layout-check.docx')
const right = join(samples, 'S2-empty.docx')

const { browser, page, logs } = await launch({ init: () => {
  Object.defineProperty(navigator, 'platform', { value: 'Win32' })
  localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 3, kinds: {} } }))
  const bridge = window.__TAURI_INTERNALS__
  const invoke = bridge.invoke
  bridge.invoke = async (cmd, args, ...rest) => {
    if (cmd === 'check_update') return { rid: 41, version: '99.0.0', body: 'Update notes', currentVersion: '1.0.0', rawJson: {} }
    if (cmd === 'plugin:updater|download') return 42
    if (cmd === 'plugin:updater|install') {
      // What the new version will find, read the moment the installer takes over.
      window.atInstall = { session: JSON.parse(localStorage.getItem('workspace.session')), dialogs: document.querySelectorAll('.dialog').length }
      return new Promise(() => {})
    }
    return invoke(cmd, args, ...rest)
  }
} })
const ws = (fn, arg) => page.evaluate(([f, a]) => new Function('ws', 'a', `return (${f})(ws, a)`)(window.__workspace.useWorkspace.getState(), a), [fn.toString(), arg])
const editor = page.locator('.view[data-active=true] .cm-content')
const stored = () => page.evaluate(() => new Promise((resolve, reject) => {
  const req = indexedDB.open('writan-recovery', 1)
  req.onupgradeneeded = () => req.result.createObjectStore('docs', { keyPath: 'id' })
  req.onerror = () => reject(req.error)
  req.onsuccess = () => {
    const all = req.result.transaction('docs', 'readonly').objectStore('docs').getAll()
    all.onsuccess = () => {
      resolve(all.result.map((d) => ({ id: d.id, path: d.path, text: new TextDecoder(d.bytes[0] === 0xff ? 'utf-16le' : 'utf-8').decode(d.bytes) })))
      req.result.close()
    }
  }
}))
const show = async (id) => {
  await ws((w, i) => w.activate(i), id)
  await page.waitForFunction((i) => !!window.__workspace.getEditor(i), id)
  await editor.waitFor()
  return editor.textContent()
}

try {
  await page.clock.install()
  await start(page)
  await page.clock.fastForward(15_000)
  await page.waitForFunction(() => window.__updates.useUpdate.getState().phase === 'ready', null, { timeout: 30_000 })
  await open(page, [text, left, right])
  // Typed just before Install and restart: no recovery timer runs for either edit.
  await page.clock.pauseAt(await page.evaluate(() => Date.now() + 1000))
  const [file, docA, docB] = await tabs(page)
  await show(file.id)
  await editor.click()
  await page.keyboard.press('Control+End')
  await page.keyboard.insertText('UPDATE FILE MARKER')
  await ws((w) => w.newDocument('txt'))
  await editor.waitFor()
  await editor.click()
  await page.keyboard.insertText('UPDATE UNTITLED MARKER')
  const untitled = (await tabs(page)).find((t) => t.path === null)
  // Split view with the second Word document in front.
  await ws((w, i) => w.activate(i), docA.id)
  await ws((w, i) => w.splitWith(i), docB.id)
  await page.waitForFunction(([a, b]) => {
    const s = window.__workspace.useWorkspace.getState()
    return s.split?.[0] === a && s.split?.[1] === b && s.activeId === b
  }, [docA.id, docB.id])
  check('setup: two unsaved tabs, split view, the right side in front', (await tabs(page)).filter((t) => t.dirty).length === 2)
  check('setup: nothing copied for recovery yet', (await stored()).length === 0)

  await page.evaluate(() => window.__fake.emit('menu', 'install-update'))
  await page.waitForFunction(() => !!window.atInstall)
  const at = await page.evaluate(() => window.atInstall)
  check('Install and restart asks nothing', at.dialogs === 0 && (await page.locator('.dialog').count()) === 0)
  check('no save-or-discard, so nothing was written to disk', await page.evaluate(() => window.__fake.writes.length === 0))
  const docs = await stored()
  check('both unsaved tabs are kept for recovery before the installer starts', docs.length === 2 && docs.some((d) => d.path === text && d.text.includes('UPDATE FILE MARKER')) && docs.some((d) => d.path === null && d.text.includes('UPDATE UNTITLED MARKER')), JSON.stringify(docs.map((d) => [d.path, d.text.slice(-30)])))
  check('the session keeps split view and the tab in front', at.session.activeTab === docB.id && at.session.split?.tabs?.[0] === docA.id && at.session.split?.tabs?.[1] === docB.id, JSON.stringify(at.session))

  // The new version starts.
  await page.clock.resume()
  await page.reload()
  await page.waitForFunction(() => window.__workspace?.useWorkspace.getState().tabs.length === 4, null, { timeout: 15000 })
  await page.waitForTimeout(500)
  const after = await tabs(page)
  const state = await page.evaluate(() => {
    const s = window.__workspace.useWorkspace.getState()
    return { activeId: s.activeId, split: s.split }
  })
  const byPath = (p) => after.find((t) => t.path === p)
  check('the same tabs come back in the same order', after.map((t) => t.path).join('|') === [text, left, right, null].join('|'), JSON.stringify(after))
  check('split view comes back', state.split?.[0] === byPath(left)?.id && state.split?.[1] === byPath(right)?.id, JSON.stringify(state))
  check('the same tab is in front', state.activeId === byPath(right)?.id)
  await page.locator('.view[data-active=true]').waitFor()
  await shot(page, join(TMP, `update-restart-${process.env.ENGINE ?? 'chromium'}.png`))
  const back = after.find((t) => t.path === null)
  check('the untitled document comes back unsaved', !!back?.dirty && back.title === untitled.title && (await show(back.id)).includes('UPDATE UNTITLED MARKER'))
  check('the file comes back with its unsaved edits', !!byPath(text)?.dirty && (await show(byPath(text).id)).includes('UPDATE FILE MARKER'))
} finally {
  await done(browser, logs)
}
