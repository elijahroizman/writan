// Copies that can't simply go on together after a pause: the host's files were put back as they were
// earlier, and a host whose crash left something half typed. And a workbook and a presentation, which
// open again as saved when they are.
//
// The host's page does what the app's does (`shareAsApp` in harness.mjs). Build its relay first:
//   cd src-tauri && cargo build -p collab-relay
import { copyFileSync, mkdtempSync, readdirSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { launch, start, open, check, done, giveName, settled, shareAsApp, startRelay, tabs } from './harness.mjs'

const dir = mkdtempSync(join(tmpdir(), 'writan-collab-resume-copies-'))
process.once('exit', () => rmSync(dir, { recursive: true, force: true }))
const args = ['--files', join(dir, 'collab'), '--commands']
let relay = await startRelay(args)
const { port } = relay
const [a, b] = await Promise.all([launch(), launch({ tauri: false })])
await shareAsApp(a.context, a.page, () => relay)

const share = (page) => page.evaluate(() => window.__collab.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId] ?? null)
/** `giveName`, once the question is there. It's asked only once. */
const named = (page, name) => page.getByRole('dialog', { name: 'What’s your name?' }).waitFor({ timeout: 1500 }).then(() => giveName(page, name), () => {})
const live = (page) => settled(() => share(page), (s) => s?.status === 'live' && !s.message).then((s) => s?.status === 'live' && !s.message)
const text = (page) => page.evaluate(() => document.querySelector('.view[data-active="true"] .docx-pages')?.innerText ?? '')
const has = (page, words) => settled(() => text(page), (t) => t.includes(words)).then((t) => t.includes(words))
const type = (page, words) => page.evaluate((text) => window.__docxEditor.run({ cmd: 'insertText', text }), words)
const close = (page) => page.evaluate(() => window.__workspace.useWorkspace.getState().closeTab())
const banner = (page) => page.locator('.collab-banner').innerText().catch(() => '')
const log = () => join(dir, 'collab', readdirSync(join(dir, 'collab')).find((n) => n.startsWith('host-')), 'log')

/** Opens a sample as a file of its own, and shares it. */
async function begin(kind, ready) {
  const file = join(dir, `Plan.${kind}`)
  copyFileSync(fileURLToPath(new URL(`../samples/L1-layout-check.${kind}`, import.meta.url)), file)
  await open(a.page, file)
  await a.page.waitForFunction(ready)
  await a.page.getByRole('button', { name: 'Share', exact: true }).click()
  await a.page.getByRole('dialog', { name: 'Share' }).getByRole('button', { name: /Share$/ }).last().click()
  await named(a.page, 'Ada')
  await live(a.page)
  await a.page.keyboard.press('Escape')
  return file
}

async function joinAsBo() {
  const { invite } = await share(a.page)
  await b.page.getByRole('tab', { name: 'Home' }).click()
  await b.page.getByRole('button', { name: 'Join a shared document…' }).click()
  const dialog = b.page.getByRole('dialog', { name: 'Join a shared document' })
  await dialog.getByLabel('Code or link').fill(invite)
  await dialog.getByRole('button', { name: 'Join' }).click()
  await named(b.page, 'Bo')
  await live(b.page)
}

async function restart(between = () => {}) {
  await relay.kill()
  between()
  const went = a.page.reload()
  relay = await startRelay(args, { port })
  await went
  await a.page.waitForFunction(() => window.__workspace)
}

try {
  await Promise.all([a, b].map(({ page }) => start(page)))

  // ── The host's files are put back as they were earlier
  await begin('docx', () => window.__docxEditor)
  await joinAsBo()
  await type(b.page, 'Early. ')
  await has(a.page, 'Early.')
  copyFileSync(log(), join(dir, 'earlier'))
  await type(b.page, 'Later. ')
  await has(a.page, 'Later.')
  // The page's crash recovery has it all, and goes with the computer's old files.
  await restart(() => copyFileSync(join(dir, 'earlier'), log()))
  const theirs = await settled(() => tabs(b.page), (t) => t.length === 2)
  check('a guest whose copy has more keeps it, and gets the host’s beside it', theirs.length === 2 && theirs[0].title === 'Plan (your copy)' && theirs[1].title === 'Plan', JSON.stringify(theirs))
  check('the host’s is shared', (await live(b.page)) && (await has(b.page, 'Early.')))
  await b.page.getByRole('tab', { name: 'Plan (your copy)' }).click()
  check('their own has everything and says why', (await has(b.page, 'Later.')) && (await banner(b.page)).startsWith('Ada no longer has everything that’s in this copy'), await banner(b.page))
  await b.page.getByRole('tab', { name: 'Plan', exact: true }).click()
  await type(b.page, 'Together again. ')
  check('they go on together', await has(a.page, 'Together again.'))
  await a.page.evaluate(() => window.__workspace.useWorkspace.getState().save())
  for (const { id } of await tabs(a.page)) await a.page.evaluate((id) => window.__workspace.useWorkspace.getState().closeTab(id), id)

  // ── A workbook, with a cell being typed in when the host crashes
  const cell = (row) => a.page.evaluate((r) => JSON.parse(window.__sheets.doc.cell(0, r, 0)).display, row)
  const book = await begin('xlsx', () => window.__sheets)
  await a.page.locator('.sg-body').click({ position: { x: 30, y: 200 } })
  await a.page.keyboard.type('entered')
  await a.page.keyboard.press('Enter')
  const at = await a.page.evaluate(() => window.__sheets.state.focus[0] - 1)
  await a.page.keyboard.type('half typed')
  await a.page.waitForTimeout(1500)
  await a.page.evaluate(() => window.__writeRecovery())
  await restart()
  await a.page.waitForFunction(() => window.__sheets)
  check('the workbook is shared again', (await live(a.page)) && (await settled(() => cell(at), (t) => t === 'entered')) === 'entered')
  const typing = await settled(() => a.page.locator('.sg-editor').inputValue({ timeout: 1000 }).catch(() => null), (t) => t === 'half typed')
  check('and what was being typed is back in its cell', typing === 'half typed' && (await tabs(a.page)).length === 1, String(typing))
  // Its stored copy only goes once there's another.
  await restart()
  await a.page.waitForFunction(() => window.__sheets)
  const twice = await settled(() => a.page.locator('.sg-editor').inputValue({ timeout: 1000 }).catch(() => null), (t) => t === 'half typed')
  check('also when Writan crashes again right away', twice === 'half typed' && (await live(a.page)) && (await tabs(a.page)).length === 1, String(twice))
  await a.page.locator('.sg-editor').press('Enter')
  check('to go on with', (await settled(() => cell(at + 1), (t) => t === 'half typed')) === 'half typed')
  // A number JavaScript writes another way: someone who comes later has to get the same one.
  const input = (page, text) => page.evaluate(([row, text]) => window.__sheets.run({ cmd: 'input', sheet: 0, row, col: 0, text }), [at + 3, text])
  await input(a.page, '-0')
  await joinAsBo()
  await b.page.waitForFunction(() => window.__sheets)
  await input(a.page, '8')
  const theirs8 = await settled(() => b.page.evaluate((r) => JSON.parse(window.__sheets.doc.cell(0, r, 0)).display, at + 3), (t) => t === '8')
  check('someone who comes later has the same numbers, to the last bit', theirs8 === '8', theirs8)
  await a.page.evaluate(() => window.__workspace.useWorkspace.getState().save())
  await close(a.page)
  await open(a.page, book)
  await a.page.waitForFunction(() => window.__sheets)
  check('one that was saved opens as saved', (await live(a.page)) && !(await settled(() => tabs(a.page), ([t]) => !t.dirty))[0].dirty && (await cell(at + 1)) === 'half typed')
  await close(a.page)

  // ── A presentation
  const deck = await begin('pptx', () => window.__slides)
  await a.page.evaluate(async () => {
    await window.__slides.loadCommands()
    window.__slides.run({ cmd: 'addSlide', after: 0, layout: null })
  })
  const slides = await a.page.evaluate(() => window.__slides.slides.length)
  await a.page.evaluate(() => window.__workspace.useWorkspace.getState().save())
  await close(a.page)
  await open(a.page, deck)
  await a.page.waitForFunction(() => window.__slides)
  const again = await settled(() => a.page.evaluate(() => window.__slides.slides.length), (n) => n === slides)
  check('a presentation goes on with its slides, saved', (await live(a.page)) && again === slides && !(await settled(() => tabs(a.page), ([t]) => !t.dirty))[0].dirty, `${again} of ${slides}`)
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}
a.logs.push(...b.logs)
await b.browser.close()
await done(a.browser, a.logs.filter((l) => !/ERR_CONNECTION_REFUSED|WebSocket/.test(l)))
