// The host stops sharing, closes the tab or quits while the others' changes are still on their
// way, or still being typed: what counts is in the document, and nobody loses something untold.
//
// Shares through a relay of its own (startRelay in harness.mjs), which has to be built first:
//   cd src-tauri && cargo build -p collab-relay
import { launch, start, check, done, giveName, settled, startRelay } from './harness.mjs'

const relay = await startRelay()
const logs = []
const browsers = []
// How long each of the guest's messages takes to the relay, and the relay's to the guest.
let delay = 0
// The same for the host's.
let hostDelay = 0

/** The host's page and the guest's, sharing the document `make` puts in the host's. */
async function shared(make) {
  const [a, b] = [await launch({ tauri: false }), await launch({ tauri: false })]
  browsers.push(a.browser, b.browser)
  await relay.share(a.page)
  await relay.share(b.page)
  a.page.on('pageerror', (e) => logs.push(`[pageerror host] ${e.message}`))
  b.page.on('pageerror', (e) => logs.push(`[pageerror guest] ${e.message}`))
  for (const [page, late] of [[a.page, () => hostDelay], [b.page, () => delay]]) {
    await page.routeWebSocket(new RegExp(new URL(relay.url).host), (ws) => {
      const server = ws.connectToServer()
      ws.onMessage((m) => setTimeout(() => server.send(m), late()))
      server.onMessage((m) => setTimeout(() => ws.send(m), late()))
      // After what was sent before it, as on a real line.
      server.onClose(() => setTimeout(() => ws.close(), late()))
      ws.onClose(() => setTimeout(() => server.close(), late()))
    })
  }
  await start(a.page)
  await start(b.page)
  await make(a.page)
  await a.page.getByRole('button', { name: 'Share on your network' }).click()
  await a.page.getByRole('dialog', { name: 'Share on your network' }).getByRole('button', { name: /^(Save and )?Share$/ }).click()
  await giveName(a.page, 'Ada')
  const invite = await a.page.getByLabel('Invite link', { exact: true }).inputValue()
  await b.page.getByRole('tab', { name: 'Home' }).click()
  await b.page.getByRole('button', { name: 'Join a shared document…' }).click()
  const dialog = b.page.getByRole('dialog', { name: 'Join a shared document' })
  await dialog.getByLabel('Code or link').fill(invite)
  await dialog.getByRole('button', { name: 'Join' }).click()
  await giveName(b.page, 'Bo')
  await dialog.waitFor({ state: 'detached' })
  await b.page.waitForFunction(() => document.querySelector('.tab.active .tab-shared'))
  return [a.page, b.page]
}
const word = async (page) => {
  await page.getByRole('button', { name: /New document/ }).first().click()
  await page.waitForFunction(() => window.__docxEditor)
  await page.evaluate(() => window.__docxEditor.run({ cmd: 'insertText', text: 'Hello. ' }))
}
const text = (page) => page.evaluate(() => document.querySelector('.docx-pages').innerText)
/** Typed a letter at a time: what's typed while one change is out with the relay goes as the next. */
const type = (page, words) => page.evaluate((words) => { for (const c of words) window.__docxEditor.run({ cmd: 'insertText', text: c }) }, words)
const status = (page) => page.evaluate(() => window.__collab.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId]?.status ?? null)
const stopped = (page) => page.waitForFunction(() => { const s = window.__collab.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId]?.status; return s !== 'live' }, null, { timeout: 25_000 })

try {
  // ── Word: pressed twice, as a double click does.
  let [host, guest] = await shared(word)
  await guest.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Hello.'))
  delay = 40
  await type(guest, 'All of this arrives.')
  await host.evaluate(() => { const b = document.querySelector('.share-stop'); b.click(); b.click() })
  await stopped(host)
  check('stopping gets what was still on its way, even when pressed twice', (await text(host)).includes('All of this arrives.'), await text(host))
  await guest.locator('.collab-banner').waitFor()
  const over = await guest.locator('.collab-banner').innerText()
  check('the guest is told it stopped, with nothing lost', /^Sharing has stopped\. /.test(over), over)

  // ── A word being put together with an input method.
  if (guest.context().browser().browserType().name() === 'chromium') {
    delay = 0
    ;[host, guest] = await shared(word)
    await guest.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Hello.'))
    await guest.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
    const cdp = await guest.context().newCDPSession(guest)
    await cdp.send('Input.imeSetComposition', { text: 'にほん', selectionStart: 3, selectionEnd: 3 })
    await host.evaluate(() => document.querySelector('.share-stop').click())
    await stopped(host)
    check('a word being put together counts', (await text(host)).includes('にほん'), await text(host))
  }

  // ── The host's own last changes take more than a few seconds to go, on a slow computer.
  ;[host, guest] = await shared(word)
  await guest.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Hello.'))
  hostDelay = 40
  // Each on a line of its own: letters typed in a row go as one change.
  const lines = (page) => page.evaluate(() => {
    for (let i = 0; i < 26; i++) {
      window.__docxEditor.run({ cmd: 'insertText', text: 'x' })
      window.__docxEditor.run({ cmd: 'enter' })
    }
    window.__docxEditor.run({ cmd: 'insertText', text: 'END' })
  })
  await lines(host)
  const all = (t) => (t.match(/x/g) ?? []).length === 26 && t.includes('END')
  await host.evaluate(() => document.querySelector('.share-stop').click())
  check('the host is told its own are going', await host.locator('.dialog').filter({ hasText: 'Sending what you changed' }).waitFor({ timeout: 3000 }).then(() => true, () => false))
  await stopped(host)
  hostDelay = 0
  check('the guest gets all of the host’s last changes', all(await settled(() => text(guest), all)), await text(guest))
  const banner = async (page) => {
    await page.locator('.collab-banner').waitFor({ timeout: 15_000 })
    return page.locator('.collab-banner').innerText()
  }
  const whole = await banner(guest)
  check('and isn’t told that any are missing', /^Sharing has stopped\. This copy is yours now/.test(whole), whole)

  // ── They take too long, or the host doesn't wait for them: the guest hears that some are missing.
  for (const [how, late, waits] of [['took too long', 2000, true], ['weren’t waited for', 300, false]]) {
    ;[host, guest] = await shared(word)
    await guest.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Hello.'))
    hostDelay = late
    await lines(host)
    await host.evaluate(() => document.querySelector('.share-stop').click())
    if (!waits) await host.locator('.dialog').filter({ hasText: 'Sending what you changed' }).getByRole('button', { name: 'Don’t Wait' }).click()
    await stopped(host)
    const short = await banner(guest)
    hostDelay = 0
    check(`the guest doesn’t have the host’s last changes, which ${how}`, !(await text(guest)).includes('END'), await text(guest))
    check('and is told', short.includes('The last changes Ada made aren’t in this copy.'), short)
  }

  // ── Two things stop the tab, and one is called off.
  delay = 0
  ;[host, guest] = await shared(word)
  await guest.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Hello.'))
  await host.keyboard.press('Escape')
  await host.evaluate(async () => {
    const { collect } = window.__collabTest
    const id = window.__workspace.useWorkspace.getState().activeId
    window.__offs = await Promise.all([collect(id), collect(id)])
    window.__offs[0]()
    window.__offs[0]()
  })
  await type(guest, 'Too late')
  await host.waitForTimeout(300)
  check('calling one off leaves the other’s hold', !(await text(host)).includes('T'), await text(host))
  await host.evaluate(() => window.__offs[1]())
  check('calling both off takes what came meanwhile', (await settled(() => text(host), (t) => t.includes('Too late'))).includes('Too late'))

  // ── A guest closes the tab with something unsent: it's offered a copy, not Save, which it can't.
  await guest.evaluate(() => window.__collabTest.drop(window.__workspace.useWorkspace.getState().activeId, true))
  await type(guest, 'unsent')
  await guest.evaluate(() => { const w = window.__workspace.useWorkspace.getState(); window.__closed = null; void w.closeTab(w.activeId).then((c) => (window.__closed = c)) })
  const ask = guest.locator('.dialog').filter({ hasText: 'haven’t reached Ada' })
  await ask.waitFor()
  const copy = guest.waitForEvent('download', { timeout: 5000 }).catch(() => null)
  await ask.getByRole('button', { name: 'Save a Copy…' }).click()
  const saved = await copy
  check('it saves a copy', !!saved, saved?.suggestedFilename())
  check('and then the tab closes', (await settled(() => guest.evaluate(() => window.__closed), (c) => c !== null)) === true)

} finally {
  for (const browser of browsers.slice(1)) await browser.close()
  await done(browsers[0], logs)
}
