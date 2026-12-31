// What a paused document's file can be when it's opened again: as Writan saved it, also when Writan
// stopped in the middle of that, or changed by something else, saved elsewhere, moved or gone. No
// edit is lost in any of them, and Writan asks before it deletes a session that could have the last
// copy of one.
//
// The host's page does what the app's does (`shareAsApp` in harness.mjs). Build its relay first:
//   cd src-tauri && cargo build -p collab-relay
// SHOTS=dir saves screenshots.
import { copyFileSync, existsSync, mkdtempSync, readdirSync, renameSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { launch, start, open, check, done, giveName, settled, shareAsApp, shot, startRelay, tabs } from './harness.mjs'

const dir = mkdtempSync(join(tmpdir(), 'writan-collab-resume-file-'))
process.once('exit', () => rmSync(dir, { recursive: true, force: true }))
const sample = (name) => fileURLToPath(new URL(`../samples/${name}`, import.meta.url))
const args = ['--files', join(dir, 'collab'), '--commands']
let relay = await startRelay(args)
const { port } = relay
// Nothing saves by itself, so the test says when.
const init = () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } }))
const [a, b] = await Promise.all([launch({ init }), launch({ tauri: false })])
await shareAsApp(a.context, a.page, () => relay)

const text = (page) => page.evaluate(() => document.querySelector('.view[data-active="true"] .docx-pages')?.innerText ?? '')
const type = (page, words) => page.evaluate((text) => window.__docxEditor.run({ cmd: 'insertText', text }), words)
const has = (page, words) => settled(() => text(page), (t) => t.includes(words)).then((t) => t.includes(words))
const share = (page) => page.evaluate(() => window.__collab.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId] ?? null)
/** `giveName`, once the question is there. It's asked only once. */
const named = (page, name) => page.getByRole('dialog', { name: 'What’s your name?' }).waitFor({ timeout: 1500 }).then(() => giveName(page, name), () => {})
const live = (page) => settled(() => share(page), (s) => s?.status === 'live' && !s.message).then((s) => s?.status === 'live' && !s.message)
/** The guest is back. It would try again by itself, but less and less often. */
const back = async () => {
  await b.page.evaluate(() => window.__collabTest.reconnect(window.__workspace.useWorkspace.getState().activeId))
  return live(b.page)
}
const save = (page, opts) => page.evaluate((opts) => window.__workspace.useWorkspace.getState().save(undefined, opts), opts)
const close = (page) => page.evaluate(() => window.__workspace.useWorkspace.getState().closeTab())
const folders = () => readdirSync(join(dir, 'collab')).filter((n) => n.startsWith('host-'))
const banner = (page) => page.locator('.collab-banner').innerText().catch(() => '')
const pic = (page, name) => (process.env.SHOTS ? shot(page, join(process.env.SHOTS, `resume-${name}.png`)) : undefined)
/** Stops the host and its relay dead, and starts them again `days` later. */
async function restart(days = 0) {
  await relay.kill()
  await a.page.evaluate((days) => sessionStorage.setItem('days', days), days)
  const went = a.page.reload()
  relay = await startRelay(args, { port })
  await went
  await a.page.waitForFunction(() => window.__workspace)
}

try {
  await Promise.all([a, b].map(({ page }) => start(page)))
  const file = join(dir, 'Plan.docx')
  copyFileSync(sample('L1-layout-check.docx'), file)
  await open(a.page, file)
  await a.page.waitForFunction(() => window.__docxEditor)
  await a.page.getByRole('button', { name: 'Share', exact: true }).click()
  await a.page.getByRole('dialog', { name: 'Share' }).getByRole('button', { name: /Share$/ }).last().click()
  await named(a.page, 'Ada')
  await live(a.page)
  await a.page.keyboard.press('Escape')
  const { invite } = await share(a.page)
  await b.page.getByRole('button', { name: 'Join a shared document…' }).click()
  const dialog = b.page.getByRole('dialog', { name: 'Join a shared document' })
  await dialog.getByLabel('Code or link').fill(invite)
  await dialog.getByRole('button', { name: 'Join' }).click()
  await named(b.page, 'Bo')
  await live(b.page)

  // ── A crash at each point of a save
  for (const [at, words, clean] of [
    ['before', 'One. ', false],
    ['after', 'Two. ', true],
  ]) {
    await type(b.page, words)
    await has(a.page, words.trim())
    await a.page.evaluate((at) => (window.__native.hang = at), at)
    await a.page.evaluate(() => void window.__workspace.useWorkspace.getState().save())
    await a.page.waitForTimeout(400)
    await restart()
    check(`stopped ${at} the file was replaced: it goes on, with the change`, (await live(a.page)) && (await has(a.page, words.trim())))
    const [tab] = await settled(() => tabs(a.page), ([t]) => t.dirty !== clean)
    check(`and ${clean ? 'knows it’s saved' : 'is unsaved'}`, tab.dirty !== clean, JSON.stringify(tab))
    check('and saves without a question', (await save(a.page)) && !(await tabs(a.page))[0].dirty && (await a.page.locator('.dialog').count()) === 0)
    check('the guest is back', await back())
  }

  // ── Closed without saving
  await type(b.page, 'Unsaved. ')
  await has(a.page, 'Unsaved.')
  void close(a.page)
  await a.page.getByText('they’re back when you open it again').waitFor()
  await a.page.getByRole('button', { name: 'Don’t Save' }).click()
  await settled(() => tabs(a.page), (t) => !t.length)
  await open(a.page, file)
  check('what wasn’t saved is back when it’s opened again, unsaved', (await live(a.page)) && (await has(a.page, 'Unsaved.')) && (await settled(() => tabs(a.page), ([t]) => t.dirty))[0].dirty)

  // ── Renamed, with changes that aren't saved
  const rename = (path, name) => a.page.evaluate(([path, name]) => window.__workspace.useWorkspace.getState().rename({ path }, name), [path, name])
  const renamed = join(dir, 'Renamed.docx')
  await rename(file, 'Renamed')
  const [now] = await tabs(a.page)
  check('a shared document can be renamed', now.path === renamed && now.title === 'Renamed' && now.dirty && existsSync(renamed) && !existsSync(file), JSON.stringify(now))
  await restart()
  check('after a crash it goes on under its new name', (await live(a.page)) && (await has(a.page, 'Unsaved.')) && (await tabs(a.page))[0].path === renamed && (await back()))
  await save(a.page)
  // Noted, and then the file stays where it was.
  await a.page.evaluate(() => (window.__native.hang = 'before'))
  void rename(renamed, 'Plan').catch(() => {})
  await a.page.waitForTimeout(400)
  await restart()
  check('and when it crashes before the file has another name', (await live(a.page)) && (await tabs(a.page))[0].path === renamed && (await back()))
  await rename(renamed, 'Plan')
  await close(a.page)
  check('a closed one that people wait for isn’t renamed', await rename(file, 'Other').then(() => false, (e) => String(e).includes('Its sharing is paused')))
  await open(a.page, file)
  await live(a.page)

  // ── Saved under another name
  const final = join(dir, 'Final.docx')
  await a.page.evaluate((to) => window.__workspace.useWorkspace.getState().save(undefined, { to }), final)
  await close(a.page)
  await open(a.page, file)
  await a.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Two.'))
  check('the file from before isn’t shared any more', (await share(a.page)) === null && !(await banner(a.page)))
  await close(a.page)
  await open(a.page, final)
  check('the one it was saved as is', (await live(a.page)) && (await has(a.page, 'Unsaved.')) && (await back()))

  // ── Changed on both sides
  await close(a.page)
  await settled(() => banner(b.page), (t) => t.includes('closed'))
  await type(b.page, 'From Bo alone. ')
  copyFileSync(sample('S1-docx-evil-links.docx'), final)
  await open(a.page, final)
  await a.page.getByText('This file was changed outside Writan').waitFor()
  await a.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.trim())
  check('a file something else changed opens as it is, not shared', (await share(a.page)) === null && !(await text(a.page)).includes('Unsaved.'))
  await pic(a.page, 'changed')
  await a.page.getByRole('button', { name: 'Open Shared Version' }).click()
  await settled(() => tabs(a.page), (t) => t.length === 2)
  check('the shared version opens in a tab of its own', (await live(a.page)) && (await has(a.page, 'Unsaved.')))
  const both = await settled(() => tabs(a.page), (t) => t[1]?.dirty)
  check('which has no file yet', both[1].title === 'Final (shared version)' && both[1].path === null && both[1].dirty, JSON.stringify(both))
  check('and the guest’s changes arrive there', (await has(a.page, 'From Bo alone.')) && (await back()))
  check('the offer is gone', !(await banner(a.page)))
  // It comes back after a crash too, though there's no file to open.
  await a.page.evaluate(() => window.__writeRecovery())
  await restart()
  await settled(() => tabs(a.page), (t) => t.some((t) => t.path === null))
  await a.page.evaluate(() => {
    const ws = window.__workspace.useWorkspace.getState()
    ws.activate(ws.tabs.find((t) => t.path === null).id)
  })
  check('it goes on after a crash as well', (await live(a.page)) && (await has(a.page, 'From Bo alone.')) && (await tabs(a.page)).length === 2, JSON.stringify(await tabs(a.page)))
  const third = join(dir, 'Third.docx')
  await a.page.evaluate((to) => window.__workspace.useWorkspace.getState().save(undefined, { to }), third)
  await close(a.page)
  await close(a.page)
  await open(a.page, third)
  check('once saved, that file is the one that’s shared', (await live(a.page)) && (await has(a.page, 'From Bo alone.')))

  // ── Moved
  await type(a.page, 'Never saved. ')
  await has(b.page, 'Never saved.')
  void close(a.page)
  await a.page.getByRole('button', { name: 'Don’t Save' }).click()
  await settled(() => tabs(a.page), (t) => !t.length)
  renameSync(third, join(dir, 'Elsewhere.docx'))
  await restart()
  const moved = a.page.getByText('isn’t where it was')
  await moved.waitFor()
  await pic(a.page, 'moved')
  await a.page.getByRole('button', { name: 'Not Now' }).click()
  await restart()
  await a.page.waitForTimeout(1500)
  check('a file that moved is said at once, and once', (await moved.count()) === 0 && folders().length === 1)

  // ── Two weeks later
  await restart(15)
  await a.page.getByText('Delete the shared version of “Third”?').waitFor()
  await pic(a.page, 'old')
  check('nothing is deleted without asking', folders().length === 1)
  await a.page.getByRole('button', { name: 'Open Shared Version' }).click()
  check('its changes are still there', (await live(a.page)) && (await has(a.page, 'Never saved.')) && (await back()))
  void close(a.page)
  await a.page.getByRole('button', { name: 'Don’t Save' }).click()
  await settled(() => tabs(a.page), (t) => !t.length)
  await restart(15)
  await a.page.getByRole('button', { name: 'Delete', exact: true }).click()
  check('it goes when the person says so', (await settled(folders, (f) => !f.length)).length === 0)
  check('and every file is where it was', [file, final, join(dir, 'Elsewhere.docx')].every((f) => existsSync(f)))
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}
a.logs.push(...b.logs)
await b.browser.close()
await done(a.browser, a.logs.filter((l) => !/ERR_CONNECTION_REFUSED|WebSocket/.test(l)))
