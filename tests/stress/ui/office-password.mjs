// Office files protected with a password: each asks for it, and what's saved, kept in the version
// history or kept for a crash is protected with it too, with nothing of the document in the clear.
import assert from 'node:assert/strict'
import { resolve } from 'node:path'
import { launch, start, open, done, settled, giveName } from './harness.mjs'

const sample = (name) => resolve(import.meta.dirname, `../samples/${name}`)
const XLSX = sample('S2-password.xlsx')

const { browser, page, logs } = await launch({
  init: () => {
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } }))
    // Every save is kept as a version, and a version can be read back.
    const versions = []
    const inner = window.__TAURI_INTERNALS__.invoke
    window.__versions = versions
    window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
      if (cmd === 'write_file' && opts?.headers?.['x-history']) versions.unshift({ version: { id: String(versions.length), hash: '', time: Date.now(), size: args.length, source: 'save' }, bytes: new Uint8Array(args) })
      if (cmd === 'history_delete') return void versions.splice(versions.findIndex((v) => v.version.id === args.id), 1)
      if (cmd === 'history_list') return versions.map((v) => v.version)
      if (cmd === 'history_read') return versions.find((v) => v.version.id === args.id).bytes.slice().buffer
      return inner(cmd, args, opts)
    }
  },
})

const view = page.locator('.view[data-active="true"]')
const field = view.getByLabel('Password', { exact: true })
const unlock = async (password) => {
  await field.fill(password)
  await view.getByRole('button', { name: 'Unlock' }).click()
}
/** `Sheet1!A(row)` as the open workbook has it. */
const cell = (row) => page.evaluate((row) => window.__sheets.doc.cell(0, row, 0), row)
const type = (row, text) => page.evaluate(([row, text]) => window.__sheets.run({ cmd: 'input', sheet: 0, row, col: 0, text }), [row, text])
const ready = (name) => page.waitForFunction((name) => window[name] && !document.querySelector('.view[data-active="true"] .center-state .dialog'), name)
/** What crash recovery and Home's previews have stored: each value as text, with bytes as Latin-1. */
const storage = () =>
  page.evaluate(async () => {
    const out = {}
    for (const { name } of await indexedDB.databases()) {
      const db = await new Promise((ok) => (indexedDB.open(name).onsuccess = (e) => ok(e.target.result)))
      for (const store of db.objectStoreNames) {
        const rows = await new Promise((ok) => (db.transaction(store).objectStore(store).getAll().onsuccess = (e) => ok(e.target.result)))
        out[store] = rows.map((row) => JSON.stringify(row, (_, v) => (v instanceof Uint8Array || v instanceof ArrayBuffer ? new TextDecoder('latin1').decode(v) : v)))
      }
      db.close()
    }
    return out
  })
const isProtected = (bytes) => bytes.startsWith('\u00d0\u00cf\u0011\u00e0') && bytes.includes('E\0n\0c\0r\0y\0p\0t\0e\0d\0P\0a\0c\0k\0a\0g\0e\0')
const lastWrite = () => page.evaluate(() => new TextDecoder('latin1').decode(window.__fake.files.get(window.__fake.writes.at(-1).path)))

await start(page)

// ── Asking for it
for (const [name, password, engine] of [
  ['S2-password.docx', 'user', '__docxEditor'],
  ['protected-2007.docx', 'writan', '__docxEditor'],
  ['S2-password.pptx', 'user', '__slides'],
  ['S2-password.xlsx', 'user', '__sheets'],
]) {
  await open(page, sample(name))
  await field.waitFor()
  assert.equal(await view.getByRole('alert').count(), 0, `${name} doesn't say a password was wrong before one is typed`)
  await unlock('wrong')
  await view.getByRole('alert').waitFor()
  await unlock(password)
  await ready(engine)
  await settled(() => page.evaluate((e) => !!window[e], engine), Boolean)
  console.log(`PASS  ${name} opens with its password`)
}

// ── What a crash leaves
await type(4, 'KEPTEDIT')
await type(5, 'LATEREDIT')
const kept = await settled(storage, (s) => s.docs?.length === 1 && s.ops?.length > 0)
assert.equal(kept.docs.length, 1)
assert.ok(kept.docs[0].includes('E\\u0000n\\u0000c\\u0000r\\u0000y\\u0000p\\u0000t\\u0000e\\u0000d\\u0000P'), 'the snapshot is a protected file')
for (const [store, rows] of Object.entries(kept)) for (const row of rows) assert.ok(!/KEPTEDIT|LATEREDIT|worksheet|"password"/.test(row), `nothing of the document is in the clear in ${store}`)
assert.ok(kept.ops.every((row) => row.includes('"op":"sealed:')), 'each edit is encrypted')

await page.reload()
await page.waitForFunction(() => window.__workspace)
await field.waitFor()
await unlock('wrong')
await view.getByRole('alert').waitFor()
await unlock('user')
await ready('__sheets')
assert.ok((await settled(() => cell(5), (c) => c.includes('LATEREDIT'))).includes('LATEREDIT'), 'the edits come back')
assert.ok((await cell(4)).includes('KEPTEDIT'))
console.log('PASS  unsaved edits come back after the password, and are stored encrypted')

// ── Saving
const save = (opts) => page.evaluate((opts) => window.__workspace.useWorkspace.getState().save(undefined, opts), opts)
assert.equal(await save(), true)
assert.ok(isProtected(await lastWrite()), 'the file keeps its password')
assert.deepEqual(await page.evaluate(() => window.__versions.map((v) => v.bytes[0])), [0xd0], 'and so does its version')
await settled(storage, (s) => !s.docs.length && !s.ops.length)

await page.evaluate(() => window.__workspace.useWorkspace.getState().revert())
await settled(() => page.evaluate(() => window.__sheets?.doc.cell(0, 5, 0)).catch(() => null), (c) => c?.includes('LATEREDIT'))
assert.ok((await cell(5)).includes('LATEREDIT'), 'reloading it doesn’t ask again')
assert.equal(await field.count(), 0)

// A copy under another name, opened anew.
await page.evaluate(() => (window.__fake.savePath = '/out/copy.xlsx'))
assert.equal(await save({ saveAs: true }), true)
assert.ok(isProtected(await lastWrite()), 'Save As keeps the password')
await page.evaluate(() => window.__workspace.useWorkspace.getState().closeTab())
await open(page, '/out/copy.xlsx')
await field.waitFor()
await unlock('user')
await ready('__sheets')
assert.ok((await settled(() => cell(4), (c) => c.includes('KEPTEDIT'))).includes('KEPTEDIT'), 'what was saved opens with the password')
console.log('PASS  saving keeps the password')

// ── Its history
await type(4, 'NEWEREDIT')
assert.equal(await save(), true)
await page.evaluate(() => window.__fake.emit('menu', 'version-history'))
const history = page.getByRole('dialog', { name: /^Version history/ })
await history.waitFor()
const shows = (text) => page.waitForFunction((text) => document.querySelector('.vh-canvas')?.textContent.includes(text), text)
await shows('NEWEREDIT')
await page.keyboard.press('End')
await page.keyboard.press('ArrowLeft')
await shows('KEPTEDIT')
await history.getByRole('button', { name: 'Restore' }).click()
await page.getByRole('dialog', { name: /Restore this version/ }).getByRole('button', { name: 'Restore' }).click()
assert.ok((await settled(() => page.evaluate(() => window.__sheets?.doc.cell(0, 4, 0) ?? ''), (c) => c.includes('KEPTEDIT'))).includes('KEPTEDIT'), 'an earlier version comes back')
assert.ok(isProtected(await lastWrite()), 'and is protected as the file is')
await page.keyboard.press('Escape')
await history.waitFor({ state: 'detached' })

// Reloaded from disk before the password is typed, after a crash: the edits are gone for good. Nor
// can a version from before it had a password take its place.
await type(4, 'DROPPEDEDIT')
await settled(storage, (s) => s.ops?.length > 0)
const onDisk = await page.evaluate(() => [...window.__fake.files.get('/out/copy.xlsx')])
await page.reload()
await page.waitForFunction(() => window.__workspace)
await field.waitFor()
await page.evaluate((bytes) => {
  const { useWorkspace } = window.__workspace
  const ws = useWorkspace.getState()
  window.__fake.files.set('/out/copy.xlsx', new Uint8Array(bytes))
  useWorkspace.setState({ tabs: ws.tabs.map((t) => (t.id === ws.activeId ? { ...t, path: '/out/copy.xlsx', dirty: false } : t)) })
  void ws.restoreVersion(ws.activeId, new TextEncoder().encode('PK'), 'Restored')
}, onDisk)
await page.getByText('Type it in its tab, then restore the version.').waitFor()
await page.keyboard.press('Enter')
await page.evaluate(() => window.__workspace.useWorkspace.getState().revert())
await field.waitFor()
await unlock('user')
await ready('__sheets')
await page.waitForTimeout(300)
assert.ok(!(await cell(4)).includes('DROPPEDEDIT'), 'reloading before the password is typed drops the edits')
console.log('PASS  its version history opens with the same password, and only once it’s typed')

// ── Not where it would be kept without the password
await page.getByRole('button', { name: 'Share', exact: true }).click()
await page.getByRole('dialog', { name: /^Share/ }).getByRole('button', { name: /^(Save and )?Share$/ }).click()
await giveName(page, 'Ada')
await page.getByText('Documents with one can’t be shared').waitFor()
assert.deepEqual((await storage()).previews ?? [], [], 'Home has no preview of it')
console.log('PASS  it isn’t shared, and has no preview')

// ── Setting, changing and removing one
const ask = async () => {
  await page.evaluate(() => window.__fake.emit('menu', 'password'))
  const dialog = page.getByRole('dialog', { name: /password (for|of)/ })
  await dialog.waitFor()
  return dialog
}
const choose = async (dialog, password, again = password) => {
  await dialog.getByLabel('New password').fill(password)
  await dialog.getByLabel('Type it again').fill(again)
  await page.keyboard.press('Enter')
}
const written = (n) => page.waitForFunction((n) => window.__fake.writes.length > n, n)
const writes = () => page.evaluate(() => window.__fake.writes.length)

await page.keyboard.press('Escape')
await page.evaluate(() => (window.__versions.length = 0))
await open(page, sample('S1-xlsx-html-cells.xlsx'))
await page.waitForFunction(() => window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId))
await page.evaluate(() => (window.__fake.savePath = '/out/plain.xlsx'))
assert.equal(await save({ saveAs: true }), true)
assert.ok(!isProtected(await lastWrite()))

let dialog = await ask()
await choose(dialog, 'first', 'frist')
await dialog.getByRole('alert').waitFor()
let n = await writes()
await choose(dialog, 'first')
await written(n)
assert.ok(isProtected(await lastWrite()), 'setting a password saves the file with it')
// The version from before it.
await page.getByRole('alertdialog', { name: 'Delete the versions without a password?' }).getByRole('button', { name: 'Delete them' }).click()
assert.equal(await settled(() => page.evaluate(() => window.__versions.length), (n) => n === 1), 1, 'and only the version with it stays')

// Edited, so that what's kept for a crash has the first password when the second is set.
await type(4, 'BEFORECHANGE')
await settled(storage, (s) => s.ops?.length > 0)
n = await writes()
await page.evaluate(() => (window.__fake.writeDelay = 1500))
await choose(await ask(), 'second')
await page.waitForTimeout(300)
await type(5, 'WHILESAVING')
await written(n)
await page.evaluate(() => (window.__fake.writeDelay = 0))
// Nothing typed after it: the edit from during the save has to be kept under the new password by itself.
await page.waitForTimeout(2500)
await page.reload()
await page.waitForFunction(() => window.__workspace)
await field.waitFor()
await unlock('first')
await view.getByRole('alert').waitFor()
await unlock('second')
await ready('__sheets')
for (const [row, text] of [[4, 'BEFORECHANGE'], [5, 'WHILESAVING']]) assert.ok((await settled(() => cell(row), (c) => c.includes(text))).includes(text), `${text} comes back with the new password`)

// The reload emptied the test's disk, so it's saved as a new file.
await page.evaluate(() => (window.__fake.savePath = '/out/plain.xlsx'))
n = await writes()
await (await ask()).getByRole('button', { name: 'Remove password' }).click()
await written(n)
assert.ok(!isProtected(await lastWrite()), 'removing it saves the file without one')
await settled(storage, (s) => !s.docs.length)
await page.evaluate(() => (window.__fake.failWrite = 'The disk is full'))
await choose(await ask(), 'third')
await page.getByText('The disk is full').waitFor()
assert.equal(await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.id === window.__workspace.useWorkspace.getState().activeId).password), undefined, 'a save that fails sets nothing')
console.log('PASS  a password can be set, changed and removed')

await done(browser, logs)
