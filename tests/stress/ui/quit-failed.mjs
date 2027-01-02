// A quit that fails after its last question: Writan is still here, so what's unsaved is kept again
// (App.tsx `leave`, src/lib/recoveryQuit.ts). One that works still discards what the person said to.
import { fileURLToPath } from 'node:url'
import { launch, start, open, check, done } from './harness.mjs'

const DOCX = fileURLToPath(new URL('../../../scripts/tour/Library Update.docx', import.meta.url))
const MD = fileURLToPath(new URL('../README.md', import.meta.url))
const XLSX = fileURLToPath(new URL('../samples/L1-layout-check.xlsx', import.meta.url))

const { browser, page, logs } = await launch({
  init: () => {
    localStorage.getItem('workspace.folder') || localStorage.setItem('workspace.folder', JSON.stringify({ root: '/work', visible: true, expanded: [], recent: [] }))
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 1, kinds: {} } }))
    const real = window.__TAURI_INTERNALS__.invoke
    window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
      if (window.__stuck && (cmd === 'quit_app' || cmd === 'plugin:window|destroy')) {
        window.__tried = true
        throw 'It can’t close.'
      }
      return real(cmd, args, opts)
    }
  },
})
const rows = () => page.evaluate(async () => {
  const db = await new Promise((ok) => (indexedDB.open('writan-recovery').onsuccess = (e) => ok(e.target.result)))
  const all = await new Promise((ok) => (db.transaction('docs').objectStore('docs').getAll().onsuccess = (e) => ok(e.target.result)))
  db.close()
  return all.map((d) => d.title)
})
const kept = async (n) => {
  for (const until = Date.now() + 10_000; Date.now() < until; await page.waitForTimeout(100)) if ((await rows()).length === n) return true
  return false
}
const dialog = page.locator('.dialog')
const dontSave = async () => {
  await dialog.waitFor()
  await dialog.getByRole('button', { name: /Don.t save/ }).click()
}
const show = (kind) => page.evaluate((kind) => {
  const ws = window.__workspace.useWorkspace.getState()
  ws.activate(ws.tabs.find((t) => t.kind === kind).id)
}, kind)
const typeMd = async (text) => {
  await show('md')
  await page.evaluate(() => window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId).viewMode('write'))
  await page.locator('.view[data-active="true"] .cm-content').focus()
  await page.keyboard.press('Control+Home')
  await page.keyboard.type(text)
}
const edit = async (word) => {
  await page.evaluate((word) => {
    window.__docxEditor.run({ cmd: 'insertText', text: `${word} ` })
    window.__sheets.run({ cmd: 'input', sheet: 0, row: 40, col: word === 'EARLY' ? 0 : 1, text: word })
  }, word)
  await typeMd(`${word} `)
}
const ready = async () => {
  for (const kind of ['docx', 'xlsx', 'md']) {
    await page.waitForFunction((kind) => window.__workspace?.useWorkspace.getState().tabs.some((t) => t.kind === kind), kind)
    await show(kind)
    await page.waitForFunction((kind) => ({ docx: window.__docxEditor && !window.__docxEditor.progressive, xlsx: window.__sheets, md: document.querySelector('.view[data-active="true"] .cm-content') })[kind], kind)
  }
}
const content = () => page.evaluate(async () => {
  const { useWorkspace, getEditor } = window.__workspace
  const md = new TextDecoder().decode(await getEditor(useWorkspace.getState().tabs.find((t) => t.kind === 'md').id).getBytes())
  return { docx: JSON.stringify(window.__docxEditor.doc.text?.() ?? document.body.textContent), md, xlsx: `${window.__sheets.doc.cell(0, 40, 0)} ${window.__sheets.doc.cell(0, 40, 1)}` }
})

try {
  await start(page)
  for (const [how, leave] of [['Quit', ['menu', 'quit']], ['closing the window', ['tauri://close-requested', null]]]) {
    await open(page, [DOCX, XLSX, MD])
    await ready()
    await edit('EARLY')
    check(`${how}: the edits are kept`, await kept(3), JSON.stringify(await rows()))
    await page.evaluate((e) => {
      window.__stuck = true
      window.__tried = false
      window.__fake.emit(...e)
    }, leave)
    for (let i = 0; i < 3; i++) {
      await dontSave()
      await page.waitForTimeout(150)
    }
    await page.waitForFunction(() => window.__tried)
    await dialog.getByText('Writan couldn’t quit').waitFor()
    check(`${how}, which fails: it says so`, /can’t close/.test(await dialog.textContent()))
    await dialog.getByRole('button', { name: 'OK', exact: true }).click()
    check(`${how}, which fails: what's still unsaved is kept again, before anything is typed`, await kept(3), JSON.stringify(await rows()))
    const next = await page.evaluate(() => ['session', 'folder'].map((k) => JSON.parse(localStorage.getItem(`workspace.${k}`))))
    if (how === 'Quit') check(`${how}, which fails: the tabs and the folder are remembered again`, next[0].paths.length === 3 && next[1].root === '/work', JSON.stringify(next))
    else check(`${how}, which fails: the tabs are remembered again`, next[0].paths.length === 3, JSON.stringify(next))
    await edit('LATER')
    await page.waitForTimeout(2500)
    await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('md'))
    await page.evaluate(() => (window.__stuck = false))
    const paths = await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.length)
    await page.reload()
    await ready()
    await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.filter((t) => t.dirty).length >= 3, null, { timeout: 10_000 }).catch(() => {})
    await page.waitForTimeout(800)
    await show('docx')
    await page.waitForTimeout(300)
    const now = await content()
    for (const [kind, text] of Object.entries(now)) check(`${how}, which fails: a crash after it loses nothing (${kind})`, text.includes('EARLY') && text.includes('LATER'), kind === 'xlsx' ? text : undefined)
    check(`${how}: the tabs are all back`, paths >= 3 && (await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.length)) >= 3)

    // One that works.
    await page.evaluate((e) => {
      window.__left = false
      window.__fake.emit(...e)
    }, leave)
    for (let i = 0; i < 3; i++) {
      await dontSave()
      await page.waitForTimeout(150)
    }
    await page.waitForFunction(() => window.__fake.destroyed || window.__fake.calls.includes('quit_app'))
    await page.waitForTimeout(1500)
    check(`${how}, which works: what was discarded stays discarded`, !(await rows()).length, JSON.stringify(await rows()))
    await page.reload()
    await page.waitForFunction(() => window.__workspace)
    await page.evaluate(async () => {
      const ws = window.__workspace.useWorkspace
      for (const t of [...ws.getState().tabs]) await ws.getState().closeTab(t.id)
    })
  }
} catch (err) {
  check('run finished', false, String(err?.stack ?? err))
} finally {
  await done(browser, logs)
}
