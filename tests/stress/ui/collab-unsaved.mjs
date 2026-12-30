// Sharing doesn't need a file, or a saved one: everyone starts from what's in the document, and the
// session's file keeps it. So neither a crash nor closing it without saving loses anything.
//
// The host's page does what the app's does (`shareAsApp` in harness.mjs). Build its relay first:
//   cd src-tauri && cargo build -p collab-relay
// SHOTS=dir saves screenshots.
import { copyFileSync, existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { launch, start, open, check, done, giveName, settled, shareAsApp, shot, startRelay, tabs } from './harness.mjs'

const dir = mkdtempSync(join(tmpdir(), 'writan-collab-unsaved-'))
process.once('exit', () => rmSync(dir, { recursive: true, force: true }))
const sample = (name) => fileURLToPath(new URL(`../samples/${name}`, import.meta.url))
const args = ['--files', join(dir, 'collab'), '--commands']
let relay = await startRelay(args)
const { port } = relay
const init = () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } }))
const [a, b] = await Promise.all([launch({ init }), launch({ tauri: false })])
await shareAsApp(a.context, a.page, () => relay)

const text = (page) => page.evaluate(() => document.querySelector('.view[data-active="true"] .docx-pages')?.innerText ?? '')
const type = (page, words) => page.evaluate((text) => window.__docxEditor.run({ cmd: 'insertText', text }), words)
const has = (page, words) => settled(() => text(page), (t) => t.includes(words)).then((t) => t.includes(words))
const share = (page) => page.evaluate(() => window.__collab.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId] ?? null)
const live = (page) => settled(() => share(page), (s) => s?.status === 'live' && !s.message).then((s) => s?.status === 'live' && !s.message)
const named = (page, name) => page.getByRole('dialog', { name: 'What’s your name?' }).waitFor({ timeout: 1500 }).then(() => giveName(page, name), () => {})
const pic = (page, name) => (process.env.SHOTS ? shot(page, join(process.env.SHOTS, `unsaved-${name}.png`)) : undefined)
/** The guest is back. It would try again by itself, but less and less often. */
const back = async () => {
  await b.page.evaluate(() => window.__collabTest.reconnect(window.__workspace.useWorkspace.getState().activeId))
  return live(b.page)
}
/** Stops the host and its relay dead, and starts them again. */
async function restart() {
  await relay.kill()
  const went = a.page.reload()
  relay = await startRelay(args, { port })
  await went
  await a.page.waitForFunction(() => window.__workspace)
}
async function shareIt() {
  await a.page.getByRole('button', { name: 'Share', exact: true }).click()
  await a.page.getByRole('dialog', { name: 'Share' }).getByRole('button', { name: 'Share', exact: true }).click()
  await named(a.page, 'Mia')
  await live(a.page)
  await a.page.keyboard.press('Escape')
}
async function closeUnsaved() {
  void a.page.evaluate(() => window.__workspace.useWorkspace.getState().closeTab())
  const said = await a.page.locator('.dialog').innerText()
  await a.page.getByRole('button', { name: 'Don’t Save' }).click()
  await settled(() => tabs(a.page), (t) => !t.length)
  return said
}

try {
  await Promise.all([a, b].map(({ page }) => start(page)))

  // ── One that has no file
  await a.page.getByRole('button', { name: /New document/ }).first().click()
  await a.page.waitForFunction(() => window.__docxEditor)
  await type(a.page, 'Typed before. ')
  const [{ title }] = await tabs(a.page)
  // Crash recovery has a copy from before it's shared, and nobody edits it before the crash.
  await a.page.evaluate(() => window.__writeRecovery())
  await shareIt()
  const [tab] = await tabs(a.page)
  check('a document without a file is shared as it is, without a question', (await live(a.page)) && tab.path === null && tab.dirty && tab.title === title, JSON.stringify(tab))
  await a.page.waitForTimeout(500)
  await restart()
  const early = await settled(() => tabs(a.page), ([t]) => t?.dirty)
  check('a crash right after brings it back once, still shared', (await live(a.page)) && (await has(a.page, 'Typed before.')) && early.length === 1 && early[0].title === title && early[0].dirty, JSON.stringify(early))
  await a.page.waitForTimeout(500)
  check('and without a question', (await a.page.locator('.dialog').count()) === 0)
  const { invite } = await share(a.page)
  await b.page.getByRole('button', { name: 'Join a shared document…' }).click()
  const dialog = b.page.getByRole('dialog', { name: 'Join a shared document' })
  await dialog.getByLabel('Code or link').fill(invite)
  await dialog.getByRole('button', { name: 'Join' }).click()
  await named(b.page, 'Tom')
  check('someone joins, and has what was typed', (await live(b.page)) && (await has(b.page, 'Typed before.')))
  await type(b.page, 'From Tom. ')
  await has(a.page, 'From Tom.')

  await a.page.evaluate(() => window.__writeRecovery())
  await restart()
  check('after another it’s back, and still shared', (await live(a.page)) && (await has(a.page, 'From Tom.')) && (await back()))
  const again = await tabs(a.page)
  check('once, under its own name', again.length === 1 && again[0].title === title && again[0].path === null && again[0].dirty, JSON.stringify(again))

  const said = await closeUnsaved()
  check('closing says that Writan keeps it', said.includes('Writan keeps it with everyone’s changes'), said)
  await type(b.page, 'Tom alone. ')
  await restart()
  await a.page.getByText(`Go on sharing “${title}”?`).waitFor()
  await pic(a.page, 'offer')
  await a.page.getByRole('button', { name: 'Not Now' }).click()
  await restart()
  await a.page.getByText(`Go on sharing “${title}”?`).waitFor()
  await a.page.getByRole('button', { name: 'Open', exact: true }).click()
  check('the next launch offers it, with what others did since', (await live(a.page)) && (await back()) && (await has(a.page, 'Tom alone.')) && (await has(a.page, 'Typed before.')))
  check('under its own name', (await tabs(a.page))[0].title === title, JSON.stringify(await tabs(a.page)))

  const file = join(dir, 'Saved at last.docx')
  await a.page.evaluate((to) => window.__workspace.useWorkspace.getState().save(undefined, { to }), file)
  await a.page.evaluate(() => window.__workspace.useWorkspace.getState().closeTab())
  await settled(() => tabs(a.page), (t) => !t.length)
  await open(a.page, file)
  const [saved] = await settled(() => tabs(a.page), ([t]) => t && !t.dirty)
  check('once saved, its file is what’s shared', (await live(a.page)) && (await has(a.page, 'Tom alone.')) && !saved.dirty, JSON.stringify(saved))
  await a.page.evaluate(() => window.__workspace.useWorkspace.getState().closeTab())
  await settled(() => tabs(a.page), (t) => !t.length)

  // ── One with edits its file doesn't have
  const plan = join(dir, 'Plan.docx')
  copyFileSync(sample('L1-layout-check.docx'), plan)
  const before = readFileSync(plan)
  await open(a.page, plan)
  await a.page.waitForFunction(() => window.__docxEditor)
  await type(a.page, 'Not saved yet. ')
  await a.page.evaluate(() => window.__writeRecovery())
  await shareIt()
  const [edited] = await tabs(a.page)
  check('sharing leaves the file alone, and the edits unsaved', (await live(a.page)) && edited.dirty && readFileSync(plan).equals(before), JSON.stringify(edited))
  await a.page.waitForTimeout(500)
  await restart()
  const crashed = await settled(() => tabs(a.page), ([t]) => t?.dirty)
  check('after a crash they’re there once, unsaved, and it’s shared', (await live(a.page)) && (await has(a.page, 'Not saved yet.')) && crashed.length === 1 && crashed[0].dirty, JSON.stringify(crashed))
  await closeUnsaved()
  await open(a.page, plan)
  const [reopened] = await settled(() => tabs(a.page), ([t]) => t?.dirty)
  check('and after closing it without saving as well', (await live(a.page)) && (await has(a.page, 'Not saved yet.')) && reopened.dirty, JSON.stringify(reopened))
  check('the file is still as it was', readFileSync(plan).equals(before))
  await closeUnsaved()

  // ── One from an older format, whose own file can't hold what's shared
  const old = join(dir, 'Old.doc')
  copyFileSync(sample('legacy.doc'), old)
  await open(a.page, old)
  await a.page.waitForFunction(() => window.__docxEditor)
  await shareIt()
  const [converted] = await settled(() => tabs(a.page), ([t]) => t?.path?.endsWith('.docx'))
  check('one converted from an older format gets its new file first', (await live(a.page)) && converted.path === join(dir, 'Old.docx') && existsSync(converted.path) && !converted.dirty, JSON.stringify(converted))
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}
a.logs.push(...b.logs)
await b.browser.close()
await done(a.browser, a.logs.filter((l) => !/ERR_CONNECTION_REFUSED|WebSocket/.test(l)))
