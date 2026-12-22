// The two words both people compare when someone joins (src/components/JoinWords.tsx): on the
// guest's side in the Join dialog while they wait, and for the person sharing in the corner's
// request and the Share panel. And nothing the other side writes shows before they're compared.
//
// The app's Rust side is faked here; src-tauri/src/collab/p2p.rs tests the exchange itself.
// SHOTS=dir saves screenshots, in light and dark.
import { fileURLToPath } from 'node:url'
import { engineId } from '../../../scripts/engine-id.mjs'
import { launch, start, check, done, giveName } from './harness.mjs'

const mine = engineId(fileURLToPath(new URL('../../..', import.meta.url)))
const shots = process.env.SHOTS
const { browser, page, logs } = await launch()
await start(page)

/** Saves `target` in light and in dark. */
async function shoot(target, name) {
  if (!shots) return
  for (const theme of ['light', 'dark']) {
    await page.emulateMedia({ colorScheme: theme })
    await page.waitForTimeout(300)
    const box = await target.boundingBox()
    const pad = 24
    const x = Math.max(0, box.x - pad)
    const y = Math.max(0, box.y - pad)
    await page.screenshot({ path: `${shots}/${name}-${theme}.png`, clip: { x, y, width: Math.min(1400 - x, box.width + 2 * pad), height: box.height + 2 * pad } })
  }
  await page.emulateMedia({ colorScheme: 'light' })
}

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
          words: () => say({ words: 'lemon tornado' }),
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
  check('no words before the person sharing is asked', (await page.locator('.join-words').count()) === 0)
  await page.evaluate(() => window.__host.words())
  await waiting.waitFor()
  const text = await waiting.innerText()
  check('the guest sees the two words while they wait, and what to do with them', /lemon tornado\s+Check that the person sharing sees the same words\./.test(text), text)
  const heard = await waiting.evaluate((d) => ({ focus: document.activeElement?.textContent, inside: d.contains(document.activeElement), said: document.getElementById(d.getAttribute('aria-describedby'))?.innerText }))
  check('the focus moves to Cancel, and the words are the dialog’s description', heard.inside && heard.focus.trim() === 'Cancel' && /lemon tornado/.test(heard.said), JSON.stringify(heard))
  await shoot(waiting, 'words-guest')
  await page.evaluate(() => window.__host.refuse())
  await entry.locator('.share-error').waitFor()
  check('the focus goes back to the code', await entry.getByLabel('Code').evaluate((e) => e === document.activeElement))
  check('the words go when the wait is over', (await page.locator('.join-words').count()) === 0 && /didn’t let you in/.test(await entry.innerText()))

  await ask()
  await page.evaluate(() => window.__host.words())
  await waiting.getByRole('button', { name: 'Cancel' }).click()
  await page.waitForFunction(() => window.__gaveUp && !document.querySelector('[role=dialog]'))
  check('Cancel gives up', true)

  // Whoever answered lets this copy in, then writes words of their own.
  for (const [what, frame] of [
    ['an error', () => window.__host.say({ t: 'error', code: 'x', message: 'Your words are zebra zebra' })],
    ['the reason for closing', () => window.__host.close('closed by peer: Your words are zebra zebra')],
  ]) {
    await ask()
    await page.evaluate(() => window.__host.letIn())
    await page.waitForTimeout(100)
    await page.evaluate(frame)
    const error = entry.locator('.share-error')
    await error.waitFor()
    check(`${what} can’t show other words`, !/zebra/.test(await page.locator('body').innerText()), await error.innerText())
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
    { request: 'join-1', session: 's', name: 'Lee', words: 'lemon tornado', waiting: true },
    { request: 'join-2', session: 's', name: 'Lee’s Claude', agent: 'claude', waiting: true },
  ])
  const requests = page.locator('.join-request')
  await requests.first().waitFor()
  const asked = await requests.nth(0).innerText()
  check('the request shows the same two words, and who else sees them', /Lee wants to join[^]*lemon tornado\s+Check that Lee sees the same words\./.test(asked), asked)
  check('they’re read out with it', (await requests.nth(0).getAttribute('aria-describedby')) === (await requests.nth(0).locator('.join-words').getAttribute('id')))
  check('someone’s agent has none', (await requests.nth(1).locator('.join-words').count()) === 0)
  await page.waitForTimeout(400)
  await shoot(page.locator('.arrivals'), 'words-host')

  await page.getByRole('button', { name: /^Shared/ }).first().click()
  const panel = page.locator('.share-panel')
  await panel.waitFor()
  check('the Share panel shows them too', /Lee wants in[^]*lemon tornado\s+Check that Lee sees the same words\./.test(await panel.innerText()), await panel.innerText())
  await shoot(panel, 'words-panel')
  // The longest name there can be, and the longest words.
  await setWaiting([{ request: 'join-3', session: 's', name: 'Wilhelmina '.repeat(6).slice(0, 64), words: 'broccoli kangaroo', waiting: true }])
  const fits = () => page.evaluate(() => [...document.querySelectorAll('.join-words, .join-words strong')].filter((e) => e.offsetParent).every((e) => e.scrollWidth <= e.clientWidth + 1))
  check('a long name and long words fit in the panel', await fits())
  await shoot(panel, 'words-panel-long')
  await page.keyboard.press('Escape')
  await requests.first().waitFor()
  check('and in the corner', await fits())
  await shoot(page.locator('.arrivals'), 'words-host-long')
  await requests.first().getByRole('button', { name: 'Let in' }).click()
  await page.waitForFunction(() => !document.querySelector('.join-request'))
  check('Let in answers it', true)
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}
await done(browser, logs)
