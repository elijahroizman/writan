// The file a host keeps its session in while it shares (src-tauri/src/collab/keep.rs): what the
// others see is in it first, saves are noted in it, and it goes when sharing ends.
//
// Shares through a relay of its own (startRelay in harness.mjs), which has to be built first:
//   cd src-tauri && cargo build -p collab-relay
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { launch, start, check, done, giveName, settled, startRelay } from './harness.mjs'

const dir = mkdtempSync(join(tmpdir(), 'writan-collab-file-'))
process.once('exit', () => rmSync(dir, { recursive: true, force: true }))
const a = await launch({ tauri: false })
const b = await launch({ tauri: false })
const relay = await startRelay(['--files', join(dir, 'collab')])
await relay.share(a.page)
await relay.share(b.page)
// Between the host and the relay: what the relay sends waits here while `holding` says so, and
// the page's own end of it can be reached at once from inside the page (`__relaySays`).
let holding = () => false
const held = []
/** Once the page has loaded, so that it's outside Playwright's own WebSocket. */
const reachItsSocket = () => {
  const Real = window.WebSocket
  window.WebSocket = class extends Real {
    constructor(...args) {
      super(...args)
      this.waiting = []
      this.addEventListener('message', (e) => {
        if (!window.__holdBack || typeof e.data !== 'string' || !e.data.startsWith('{"t":"op"')) return
        e.stopImmediatePropagation()
        this.waiting.push(e.data)
      })
      window.__relaySays = () => {
        window.__holdBack = false
        for (const data of this.waiting.splice(0)) this.dispatchEvent(new MessageEvent('message', { data }))
      }
    }
  }
}
await a.page.routeWebSocket((url) => url.href.startsWith(relay.url), (page) => {
  const server = page.connectToServer()
  page.onMessage((m) => server.send(m))
  server.onMessage((m) => (typeof m === 'string' && holding(JSON.parse(m)) ? held.push(() => page.send(m)) : page.send(m)))
})

const folders = () => (existsSync(join(dir, 'collab')) ? readdirSync(join(dir, 'collab')).filter((n) => n.startsWith('host-')) : [])
/** The file's records after the first: `[length][checksum][JSON]`, as store.rs has them. One still
    being written is left out. */
function records() {
  const log = readFileSync(join(dir, 'collab', folders()[0], 'log'))
  const all = []
  for (let at = 0; at + 8 <= log.length; ) {
    const end = at + 8 + log.readUInt32BE(at)
    if (end > log.length) break
    if (at > 0) all.push(JSON.parse(log.toString('utf8', at + 8, end)))
    at = end
  }
  return all
}
const text = (page) => page.locator('.docx-pages').innerText()
const save = (page) => page.evaluate(() => window.__workspace.useWorkspace.getState().save())

try {
  await start(a.page)
  await a.page.evaluate(reachItsSocket)
  await start(b.page)
  await a.page.getByRole('button', { name: /New document/ }).first().click()
  await a.page.waitForFunction(() => window.__docxEditor)
  await a.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await a.page.keyboard.type('Hello.')
  await a.page.getByRole('button', { name: 'Share on your network' }).click()
  await a.page.getByRole('dialog', { name: 'Share on your network' }).getByRole('button', { name: /^(Save and )?Share$/ }).click()
  await giveName(a.page, 'Ada')
  const invite = await a.page.getByLabel('Invite link', { exact: true }).inputValue()
  await a.page.keyboard.press('Escape')
  check('sharing makes the file', (await settled(folders, (all) => all.length === 1)).length === 1)

  await b.page.getByRole('button', { name: 'Join a shared document…' }).click()
  await b.page.getByRole('dialog', { name: 'Join a shared document' }).getByLabel('Code or link').fill(invite)
  await b.page.getByRole('dialog', { name: 'Join a shared document' }).getByRole('button', { name: 'Join' }).click()
  await giveName(b.page, 'Bo')
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Hello.'))

  await b.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await b.page.keyboard.press('Control+End')
  await b.page.keyboard.type(' From Bo.')
  await a.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('From Bo.'))
  const ops = records().filter((r) => r.r === 'op')
  check('what the host shows of the guest’s is in the file', ops.length > 0 && ops.every((op, i) => op.seq === i + 1), JSON.stringify(ops.map((op) => op.seq)))

  await a.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await a.page.keyboard.type('Ada: ')
  check('the document saves', await save(a.page))
  const [begun, noted] = (await settled(() => records().filter((r) => r.r === 'save' || r.r === 'saved'), (all) => all.length === 2))
  const last = records().findLast((r) => r.r === 'op').seq
  check('the save is noted before and after, with every change', begun?.r === 'save' && noted?.r === 'saved' && begun.sha === noted.sha && begun.seq === last && noted.seq === last, JSON.stringify([begun, noted, last]))
  // One shared with this computer's agents only is kept in a file too.
  const setPrivate = (on) =>
    a.page.evaluate((on) => {
      const { useCollab } = window.__collab
      const id = window.__workspace.useWorkspace.getState().activeId
      useCollab.setState((s) => ({ [id]: { ...s[id], private: on } }))
    }, on)
  await setPrivate(true)
  await a.page.keyboard.type('Again. ')
  await save(a.page)
  const alone = await settled(() => records().filter((r) => r.r === 'saved'), (all) => all.length === 2)
  check('a save is noted without other people too', alone.length === 2, JSON.stringify(alone))
  await setPrivate(false)




  const waited = await a.page.evaluate(() => {
    const s = window.__collab.useCollab.getState()
    return s[window.__workspace.useWorkspace.getState().activeId].unkept ?? null
  })
  check('the file was never given up', waited === null, String(waited))
  check('both copies agree', (await settled(() => text(b.page), (t) => t.includes('Ada: '))) === (await text(a.page)))

  await a.page.evaluate(() => {
    const ws = window.__workspace.useWorkspace.getState()
    return ws.closeTab(ws.activeId)
  })
  await b.page.locator('.collab-banner').waitFor()

  check('the file goes when sharing ends', (await settled(folders, (all) => !all.length)).length === 0)
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}

a.logs.push(...b.logs)
await b.browser.close()
await done(a.browser, a.logs)
