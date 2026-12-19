// Install and restart (src/App.tsx keepForRestart) comes back where it was, the way crash recovery
// does: no save-or-discard question, and after the restart the same tabs, the same tab in front,
// split view and the unsaved edits, untitled documents included. It runs the three ways an update
// restarts (src/lib/updater.ts): the Windows installer, which exits the app as soon as it starts;
// the Mac bundle swap, then relaunch_in_place; and apt, dnf or pacman on Linux, then a relaunch.
// The page records what the new version will find at that moment, and a reload stands in for it.
// ENGINE=webkit node tests/stress/ui/update-restart.mjs
import { join, resolve } from 'node:path'
import { launch, start, open, tabs, check, done, shot, TMP } from './harness.mjs'

const samples = resolve(import.meta.dirname, '../samples')
const text = join(samples, 'S1-text-utf16le-bom.txt')
const left = join(samples, 'L1-layout-check.docx')
const right = join(samples, 'S2-docx-css-font-names.docx')

/** navigator.platform, and the call after which this copy is gone. */
const SYSTEMS = [
  { name: 'Windows', platform: 'Win32', exit: 'plugin:updater|install' },
  { name: 'macOS', platform: 'MacIntel', exit: 'relaunch_in_place' },
  { name: 'Linux', platform: 'Linux x86_64', exit: 'plugin:process|restart' },
]

async function run(system) {
  const { browser, page, logs } = await launch({ init: ([platform, exit]) => {
    Object.defineProperty(navigator, 'platform', { value: platform })
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 3, kinds: {} } }))
    const bridge = window.__TAURI_INTERNALS__
    const invoke = bridge.invoke
    bridge.invoke = async (cmd, args, ...rest) => {
      if (cmd === exit) {
        // What the new version will find, read the moment this copy goes.
        window.atExit = { session: JSON.parse(localStorage.getItem('workspace.session')), dialogs: document.querySelectorAll('.dialog').length }
        return new Promise(() => {})
      }
      if (cmd === 'check_update') return { rid: 41, version: '99.0.0', body: 'Update notes', currentVersion: '1.0.0', rawJson: {} }
      if (cmd === 'plugin:updater|download' || cmd === 'plugin:updater|install') return null
      if (cmd === 'release_notes') return { version: '99.0.0', name: 'Writan 99.0.0', notes: 'Notes', url: 'https://github.com/elijahroizman/writan/releases', publishedAt: null, releases: [], truncated: false }
      if (cmd === 'linux_package') return { format: 'deb', manager: true, repo: true }
      if (cmd === 'package_upgrade') return null
      return invoke(cmd, args, ...rest)
    }
  }, initArg: [system.platform, system.exit] })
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
    const order = (await tabs(page)).map((t) => t.path)
    check(`${system.name}: setup: two unsaved tabs, split view, the right side in front`, (await tabs(page)).filter((t) => t.dirty).length === 2)
    check(`${system.name}: setup: nothing copied for recovery yet`, (await stored()).length === 0)

    await page.evaluate(() => window.__fake.emit('menu', 'install-update'))
    await page.waitForFunction(() => !!window.atExit)
    const at = await page.evaluate(() => window.atExit)
    check(`${system.name}: Install and restart asks nothing`, at.dialogs === 0 && (await page.locator('.dialog').count()) === 0)
    check(`${system.name}: no save-or-discard, so nothing was written to disk`, await page.evaluate(() => window.__fake.writes.length === 0))
    const docs = await stored()
    check(`${system.name}: both unsaved tabs are kept for recovery before the installer starts`, docs.length === 2 && docs.some((d) => d.path === text && d.text.includes('UPDATE FILE MARKER')) && docs.some((d) => d.path === null && d.text.includes('UPDATE UNTITLED MARKER')), JSON.stringify(docs.map((d) => [d.path, d.text.slice(-30)])))
    check(`${system.name}: the session keeps split view and the tab in front`, at.session.activeTab === docB.id && at.session.split?.tabs?.[0] === docA.id && at.session.split?.tabs?.[1] === docB.id, JSON.stringify(at.session))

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
    check(`${system.name}: the same tabs come back in the same order`, after.map((t) => t.path).join('|') === order.join('|'), JSON.stringify(after))
    check(`${system.name}: split view comes back`, state.split?.[0] === byPath(left)?.id && state.split?.[1] === byPath(right)?.id, JSON.stringify(state))
    check(`${system.name}: the same tab is in front`, state.activeId === byPath(right)?.id)
    await page.locator('.view[data-pane=right] .word-page, .view[data-pane=right] [class*=page]').first().waitFor()
    await shot(page, join(TMP, `update-restart-${system.name}-${process.env.ENGINE ?? 'chromium'}.png`))
    const back = after.find((t) => t.path === null)
    check(`${system.name}: the untitled document comes back unsaved`, !!back?.dirty && back.title === untitled.title && (await show(back.id)).includes('UPDATE UNTITLED MARKER'))
    check(`${system.name}: the file comes back with its unsaved edits`, !!byPath(text)?.dirty && (await show(byPath(text).id)).includes('UPDATE FILE MARKER'))

    if (system.name === 'Windows') {
      // A Word document beside a copy of itself comes back split after an ordinary restart too.
      const doc = byPath(left).id
      await ws((w, i) => w.activate(i), doc)
      await ws((w, i) => w.splitWith(i), doc)
      await page.waitForFunction(() => window.__workspace.useWorkspace.getState().split)
      await page.waitForTimeout(300)
      await page.reload()
      await page.waitForFunction(() => window.__workspace?.useWorkspace.getState().split, null, { timeout: 15000 }).catch(() => {})
      const again = await page.evaluate(() => {
        const s = window.__workspace.useWorkspace.getState()
        return { split: s.split, activeId: s.activeId, paths: Object.fromEntries(s.tabs.map((t) => [t.id, t.path])) }
      })
      check(`${system.name}: a file split beside itself comes back split`, !!again.split && again.split[0] !== again.split[1] && again.split.every((id) => again.paths[id] === left) && again.split.includes(again.activeId), JSON.stringify(again))
    }
  } finally {
    await done(browser, logs)
  }
}

for (const system of SYSTEMS) await run(system)
