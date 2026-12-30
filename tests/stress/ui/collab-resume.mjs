// A document goes on being shared after its host closed it, quit or crashed: guests come back by
// themselves, with what everyone did meanwhile, and someone who was removed stays out.
//
// The host's page does what the app's does, with a relay whose sessions are on disk (`shareAsApp` in
// harness.mjs), and is killed with it. Build that first:
//   cd src-tauri && cargo build -p collab-relay
// SHOTS=dir saves screenshots.
import { copyFileSync, mkdtempSync, readdirSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { launch, start, open, check, done, giveName, settled, shareAsApp, shot, startRelay, tabs } from './harness.mjs'

const dir = mkdtempSync(join(tmpdir(), 'writan-collab-resume-'))
process.once('exit', () => rmSync(dir, { recursive: true, force: true }))
const sample = (kind) => fileURLToPath(new URL(`../samples/L1-layout-check.${kind}`, import.meta.url))
const args = ['--files', join(dir, 'collab'), '--commands']
let relay = await startRelay(args)
const { port } = relay
const [a, b, c] = await Promise.all([launch(), launch({ tauri: false }), launch({ tauri: false })])
await shareAsApp(a.context, a.page, () => relay)

const text = (page) => page.evaluate(() => document.querySelector('.docx-pages')?.innerText ?? '')
const type = (page, words) => page.evaluate((text) => window.__docxEditor.run({ cmd: 'insertText', text }), words)
const has = (page, words) => settled(() => text(page), (t) => t.includes(words)).then((t) => t.includes(words))
const share = (page) => page.evaluate(() => window.__collab.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId] ?? null)
/** `giveName`, once the question is there. It's asked only once. */
const named = (page, name) => page.getByRole('dialog', { name: 'What’s your name?' }).waitFor({ timeout: 1500 }).then(() => giveName(page, name), () => {})
const live = (page) => settled(() => share(page), (s) => s?.status === 'live').then((s) => s?.status === 'live')
const banner = (page) => page.locator('.collab-banner').innerText().catch(() => '')
const act = (page, what) => page.evaluate((what) => window.__collabTest[what](window.__workspace.useWorkspace.getState().activeId, true), what)
const pic = (page, name) => (process.env.SHOTS ? shot(page, join(process.env.SHOTS, `resume-${name}.png`)) : undefined)

async function joinAs(page, name, invite) {
  await page.getByRole('button', { name: 'Join a shared document…' }).click()
  const dialog = page.getByRole('dialog', { name: 'Join a shared document' })
  await dialog.getByLabel('Code or link').fill(invite)
  await dialog.getByRole('button', { name: 'Join' }).click()
  await named(page, name)
}

try {
  await Promise.all([a, b, c].map(({ page }) => start(page)))
  const file = join(dir, 'Plan.docx')
  copyFileSync(sample('docx'), file)
  await open(a.page, file)
  await a.page.waitForFunction(() => window.__docxEditor)
  await a.page.getByRole('button', { name: 'Share', exact: true }).click()
  await a.page.getByRole('dialog', { name: 'Share' }).getByRole('button', { name: /Share$/ }).last().click()
  await named(a.page, 'Ada')
  check('the host shares', await live(a.page))
  await a.page.getByText('Closing the document pauses sharing until you open it again.').waitFor()
  await pic(a.page, 'panel')
  await a.page.keyboard.press('Escape')
  const { invite } = await share(a.page)
  await joinAs(b.page, 'Bo', invite)
  await joinAs(c.page, 'Cy', invite)
  check('two people join', (await live(b.page)) && (await live(c.page)))
  await type(b.page, 'From Bo. ')
  await type(a.page, 'From Ada. ')
  check('they edit together', (await has(a.page, 'From Bo.')) && (await has(b.page, 'From Ada.')) && (await has(c.page, 'From Ada.')))
  // Cy is away when he's removed.
  await act(c.page, 'drop')
  const cy = await settled(() => share(a.page), (s) => s.away?.some((p) => p.name === 'Cy'))
  await a.page.getByRole('button', { name: 'Shared on your network' }).click()
  await a.page.getByRole('button', { name: 'Remove Cy' }).click()
  await a.page.getByRole('alertdialog').getByRole('button', { name: 'Remove' }).click()
  check('Cy is removed while he’s away', cy.away.length === 1 && !(await settled(() => share(a.page), (s) => !s.away?.length)).away?.length)
  await a.page.keyboard.press('Escape')

  // ── The host's computer stops dead.
  await type(a.page, 'Last words. ')
  await has(b.page, 'Last words.')
  await a.page.evaluate(() => window.__writeRecovery())
  await relay.kill()
  await settled(() => banner(b.page), (t) => t.includes('Reconnecting'))
  await type(b.page, 'Alone. ')
  check('the guest goes on editing', (await banner(b.page)).includes('Reconnecting') && (await text(b.page)).includes('Alone.'))
  const went = a.page.reload()
  relay = await startRelay(args, { port })
  await went
  await a.page.waitForFunction(() => window.__docxEditor && document.querySelector('.docx-pages')?.textContent?.includes('Last words.'))
  check('the document is shared again as soon as it’s back', await live(a.page))
  check('and Cy, whom the host removed, isn’t listed any more', !(await share(a.page)).away?.some((p) => p.name === 'Cy'), JSON.stringify((await share(a.page)).away))
  check('with everything everyone did, in one tab', (await has(a.page, 'From Bo.')) && (await tabs(a.page)).length === 1, JSON.stringify(await tabs(a.page)))
  check('the guest comes back without a code', await settled(() => share(b.page), (s) => s?.status === 'live' && !s.message).then((s) => s?.status === 'live'))
  check('and what they did alone arrives, once', (await has(a.page, 'Alone.')) && (await text(a.page)).split('Alone.').length === 2)
  check('both have the same', (await settled(() => text(b.page), (t) => t.includes('Last words.'))) === (await text(a.page)))
  await act(c.page, 'reconnect')
  check('Cy hears he was removed, and stays out', (await settled(() => banner(c.page), (t) => t.includes('removed you'))).includes('Ada removed you from this document') && (await share(a.page)).peers.length === 1)
  const saved = await settled(() => tabs(a.page), ([t]) => !t.dirty)
  check('it saves over its own file without a question', !saved[0].dirty && saved[0].path === file && (await a.page.locator('.dialog').count()) === 0, JSON.stringify(saved))

  // ── The host closes the tab.
  await a.page.evaluate(() => window.__workspace.useWorkspace.getState().closeTab())
  check('the guest hears that it’s closed', (await settled(() => banner(b.page), (t) => t.includes('closed'))).startsWith('Ada closed the document. Keep editing: your changes go once Ada has it open again.'), await banner(b.page))
  await pic(b.page, 'guest-paused')
  await type(b.page, 'Overnight. ')
  await open(a.page, file)
  check('opening it again goes on', await live(a.page))
  check('and the guest’s changes arrive', (await has(a.page, 'Overnight.')) && !(await settled(() => banner(b.page), (t) => !t)))
  await type(a.page, 'Good morning. ')
  check('both ways', await has(b.page, 'Good morning.'))
  check('the people let in before are listed', (await share(a.page)).peers.map((p) => p.name).join() === 'Bo')

  // ── Only Stop sharing ends it.
  await a.page.getByRole('button', { name: 'Shared on your network' }).click()
  await a.page.getByRole('button', { name: 'Stop sharing' }).click()
  check('stopping ends it for the guest', (await settled(() => banner(b.page), (t) => t.includes('stopped'))).includes('Sharing has stopped'))
  check('and nothing is kept', (await settled(() => readdirSync(join(dir, 'collab')).filter((n) => n.startsWith('host-')), (l) => !l.length)).length === 0)
  await settled(() => tabs(a.page), ([t]) => !t.dirty)
  await a.page.evaluate(() => window.__workspace.useWorkspace.getState().closeTab())
  await open(a.page, file)
  await a.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Good morning.'))
  check('so it opens as any document', (await share(a.page)) === null)
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}
a.logs.push(...b.logs, ...c.logs)
await b.browser.close()
await c.browser.close()
await done(a.browser, a.logs.filter((l) => !/ERR_CONNECTION_REFUSED|WebSocket/.test(l)))
