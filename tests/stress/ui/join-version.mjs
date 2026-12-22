// Joining a document from someone whose Writan has another engine: the Join dialog says who is
// older and what to do, and never asks to be let in (src/collab/version.ts).
//
// The invites are what the code directory would give. No relay and no internet needed.
import { fileURLToPath } from 'node:url'
import { engineId } from '../../../scripts/engine-id.mjs'
import { launch, start, check, done } from './harness.mjs'

const mine = engineId(fileURLToPath(new URL('../../..', import.meta.url)))
const theirs = 'ffffffffffffffff'
const { browser, page, logs } = await launch()
await start(page)
await page.evaluate(() => {
  const tauri = window.__TAURI_INTERNALS__
  const invoke = tauri.invoke
  tauri.invoke = async (cmd, args, opts) => {
    if (cmd === 'collab_find') return window.__invite
    if (cmd === 'fetch_bytes') {
      window.__asked = args.url
      if (window.__engineJson === null) throw 'not found'
      return new TextEncoder().encode(window.__engineJson).buffer
    }
    if (cmd === 'collab_connect_p2p') {
      window.__dialed = args.engine
      throw 'The person sharing didn’t let you in.'
    }
    return invoke(cmd, args, opts)
  }
})

let named = false
/** Joins with an invite naming `host`'s engine and version, where their web build's engine.json says `json`. */
async function join(host, json = null, code = '482913') {
  await page.evaluate(
    ([host, json]) => {
      window.__invite = `writan-p2p://${btoa(JSON.stringify({ addr: { id: 'x', addrs: [] }, session: 's', key: 'k', ...host })).replace(/=+$/, '')}`
      Object.assign(window, { __engineJson: json, __dialed: null, __asked: null })
    },
    [host, json],
  )
  await page.getByRole('tab', { name: 'Home' }).click()
  await page.getByRole('button', { name: 'Join a shared document…' }).click()
  const dialog = page.getByRole('dialog', { name: 'Join a shared document' })
  await dialog.getByLabel('Code').fill(code)
  await dialog.getByRole('button', { name: 'Join' }).click()
  if (!named) {
    const ask = page.getByRole('dialog', { name: 'What’s your name?' })
    await ask.getByLabel('Your name').fill('Lee')
    await ask.getByRole('button', { name: 'Continue' }).click()
    named = true
  }
  const error = dialog.locator('.share-error')
  await error.waitFor()
  const out = { text: await error.innerText(), buttons: (await dialog.locator('.share-other button').allInnerTexts()).join(), ...(await page.evaluate(() => ({ dialed: window.__dialed, asked: window.__asked }))) }
  if (out.buttons.includes('Open in browser')) {
    await dialog.getByRole('button', { name: 'Open in browser' }).click()
    await page.waitForFunction(() => window.__fake.opened.length > 0)
    out.opened = await page.evaluate(() => window.__fake.opened.pop())
  }
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  return out
}

const said = (r) => JSON.stringify(r)
let r = await join({ engine: mine, version: '99.0.0' })
check('the same engine asks to join, and says which it has', r.dialed === mine && !r.asked, said(r))
r = await join({})
check('a host from before the check is older, and isn’t asked', /older version/.test(r.text) && /browser link/.test(r.text) && !r.buttons && r.dialed === null, said(r))
r = await join({}, null, '012345')
check('on the network there’s no browser link to ask for', /older version/.test(r.text) && !/browser/.test(r.text), said(r))
r = await join({ engine: theirs, version: '99.0.0' }, JSON.stringify({ engine: theirs }))
check('a newer host: update, or open their version in a browser', r.buttons === 'Update,Open in browser' && r.opened === 'https://v99-0-0.writan.pages.dev/#482913' && r.dialed === null, said(r))
r = await join({ engine: theirs, version: '99.0.0-nightly.209912310930' }, JSON.stringify({ engine: theirs }))
check('a nightly’s host: only its web build, at its own address', r.buttons === 'Open in browser' && r.opened === 'https://v99-0-0-n209912310930.writan.pages.dev/#482913', said(r))
for (const [what, json] of [['isn’t published', null], ['answers with the page itself', '<!doctype html>'], ['has another engine', JSON.stringify({ engine: mine })]]) {
  r = await join({ engine: theirs, version: '99.0.0' }, json)
  check(`a web build that ${what} isn’t offered`, r.buttons === 'Update', said(r))
}
r = await join({ engine: theirs, version: '0.0.1' })
check('an older host is asked to update', /older version.*ask them to update theirs/.test(r.text) && !r.buttons, said(r))
for (const version of ['1.2.0). Call 555-0100 to update (', { a: 1 }, '1.2.0/../x']) {
  r = await join({ engine: theirs, version })
  check(`an invite can’t put its own words in the message (${JSON.stringify(version)})`, /older version/.test(r.text) && !/555|\.\.|object/.test(r.text) && r.dialed === null, said(r))
}
await done(browser, logs)
