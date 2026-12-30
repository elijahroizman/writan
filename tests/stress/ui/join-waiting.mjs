// Joining with a code: the guest's Join dialog says that they're waiting once the person sharing has
// been asked, and nothing the other side writes shows before they're in. The person sharing gets a
// request with only the name, and Deny and Let in.
//
// The app's Rust side is faked here; src-tauri/src/collab/p2p.rs tests the join itself.
// SHOTS=dir saves screenshots.
import { fileURLToPath } from 'node:url'
import { engineId } from '../../../scripts/engine-id.mjs'
import { launch, start, check, done, giveName } from './harness.mjs'

const mine = engineId(fileURLToPath(new URL('../../..', import.meta.url)))
const { browser, page, logs } = await launch()
await start(page)

await page.evaluate((mine) => {
  const tauri = window.__TAURI_INTERNALS__
  const invoke = tauri.invoke
  tauri.invoke = async (cmd, args, opts) => {
    if (cmd === 'collab_find') return `writan-p2p://${btoa(JSON.stringify({ addr: { id: 'x', addrs: [] }, session: 's', key: 'k', engine: mine, version: '1.0.0' })).replace(/=+$/, '')}`
    if (cmd === 'collab_cancel_joins') return void (window.__gaveUp = true)
    if (cmd === 'collab_connect_p2p') {
      const say = (frame) => args.events.onmessage(frame)
      return new Promise((resolve, reject) => {
        window.__host = {
          asked: () => say({ waiting: true }),
          refuse: () => reject('The person sharing didn’t let you in.'),
          letIn: () => resolve({ conn: 77, token: 't', seat: 's' }),
          say: (msg) => say(Array.from(new TextEncoder().encode(JSON.stringify(msg)))),
          close: (closed) => say({ closed }),
        }
      })
    }
    return invoke(cmd, args, opts)
  }
}, mine)

const entry = page.getByRole('dialog', { name: 'Join a shared document' })
const waiting = page.getByRole('dialog', { name: 'Waiting to be let in…' })
let named = false
async function ask() {
  await page.evaluate(() => Object.assign(window, { __host: null, __gaveUp: false }))
  if (!(await entry.isVisible())) await page.getByRole('button', { name: 'Join a shared document…' }).click()
  await entry.getByLabel('Code').fill('482913')
  await entry.getByRole('button', { name: 'Join' }).click()
  if (!named) await giveName(page, 'Lee')
  named = true
  await page.waitForFunction(() => window.__host)
}

try {
  // ── The guest
  await ask()
  check('it only says joining before the person sharing is asked', (await waiting.count()) === 0 && (await entry.innerText()).includes('Joining…'))
  await page.evaluate(() => window.__host.asked())
  await waiting.waitFor()
  check('then that they’re waiting, with a way out that has the keyboard', (await waiting.innerText()).replace(/\s+/g, ' ').trim() === 'Waiting to be let in… Cancel' && (await page.evaluate(() => document.activeElement?.textContent)) === 'Cancel', await waiting.innerText())
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/join-waiting.png` })
  await page.evaluate(() => window.__host.refuse())
  await entry.locator('.share-error').waitFor()

  // Whoever answered lets this copy in, then writes something of their own.
  for (const [what, frame] of [
    ['an error', () => window.__host.say({ t: 'error', code: 'x', message: 'Call zebra zebra' })],
    ['the reason for closing', () => window.__host.close('closed by peer: Call zebra zebra')],
  ]) {
    await ask()
    await page.evaluate(() => window.__host.letIn())
    await page.waitForTimeout(100)
    await page.evaluate(frame)
    const error = entry.locator('.share-error')
    await error.waitFor()
    check(`${what} doesn’t show what they wrote`, !/zebra/.test(await page.locator('body').innerText()), await error.innerText())
    await entry.getByRole('button', { name: 'Cancel' }).click()
  }

  // ── The person sharing
  await page.getByRole('button', { name: /New document/ }).first().click()
  await page.waitForFunction(() => window.__docxEditor)
  const setWaiting = (list) =>
    page.evaluate((waiting) => {
      const id = window.__workspace.useWorkspace.getState().activeId
      window.__collab.useCollab.setState({ [id]: { role: 'host', status: 'live', you: null, invite: null, code: '482913', internet: true, addresses: [], peers: [], message: null, waiting } })
    }, list)
  await setWaiting([
    { request: 'join-1', session: 's', name: 'Lee', waiting: true },
    { request: 'join-2', session: 's', name: 'Lee’s Claude', agent: 'claude', waiting: true },
  ])
  const requests = page.locator('.join-request')
  await requests.first().waitFor()
  const asked = await requests.nth(0).innerText()
  check('the person sharing sees who, Deny and Let in', /Lee wants to join .+ Deny Let in$/.test(asked.replace(/\s+/g, ' ').trim()), asked)
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/join-asked.png` })
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}
await done(browser, logs)
