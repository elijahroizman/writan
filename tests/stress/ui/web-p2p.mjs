// The web build joining over the internet, as from a real link: the standalone relay shares every
// session the way the app does (--p2p), with a code in Writan's code directory and an iroh
// endpoint, and the web page looks the code up and dials it with iroh in WebAssembly, through
// n0's relays. Needs the internet. Both see the same two words. A Word document, a presentation and a workbook, edited both ways.
//
//   (cd src-tauri && cargo build -p collab-relay)
//   VITE_TEST_HOOKS=1 npx vite build && npx vite preview --port 4310 --outDir dist
//   VITE_TEST_HOOKS=1 npm run build:web
//   npx vite preview --port 4311 --outDir dist-web
//   WRITAN_URL=http://localhost:4310/ WEB_URL=http://localhost:4311/ node tests/stress/ui/web-p2p.mjs
//
// The test starts the relay itself on port 47812. SHOTS=dir saves cropped screenshots.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { engineId } from '../../../scripts/engine-id.mjs'
import { launch, start, check, done, giveName } from './harness.mjs'

const WEB = process.env.WEB_URL ?? 'http://localhost:4311/'
const shots = process.env.SHOTS
const relayBin = process.env.RELAY_BIN ?? fileURLToPath(new URL('../../../src-tauri/target/debug/collab-relay', import.meta.url))
const relay = spawn(relayBin, ['--port', '47812', '--p2p', '--engine', engineId(fileURLToPath(new URL('../../..', import.meta.url)))], { stdio: ['ignore', 'pipe', 'inherit'] })
const codes = []
let out = ''
relay.stdout.on('data', (d) => {
  out += d
  for (const m of out.matchAll(/^code \S+ (\d{6})$/gm)) if (!codes.includes(m[1])) codes.push(m[1])
})
const nextCode = async (n) => {
  const until = Date.now() + 30_000
  while (codes.length < n) {
    if (Date.now() > until) throw new Error(`no code from the relay: ${out}`)
    await new Promise((r) => setTimeout(r, 200))
  }
  return codes[n - 1]
}
await new Promise((r) => setTimeout(r, 1500))

const a = await launch({ tauri: false })
const b = await launch({ tauri: false, viewport: { width: 1280, height: 900 } })
const logs = []
b.page.on('pageerror', (e) => logs.push(`[pageerror web] ${e.message}`))

async function share(page, name) {
  await page.getByRole('button', { name: 'Share on your network' }).click()
  const panel = page.getByRole('dialog', { name: 'Share on your network' })
  await panel.getByRole('button', { name: /^(Save and )?Share$/ }).click()
  await giveName(page, name)
  await page.getByLabel('Invite link', { exact: true }).waitFor()
  await page.keyboard.press('Escape')
}

let loads = 0
let shared = 0
const open = async () => {
  const code = await nextCode(++shared)
  const began = Date.now()
  await b.page.goto(`${WEB}?load=${++loads}#${code}`)
  return began
}

try {
  await start(a.page)
  await b.context.addCookies([{ name: 'writan_name', value: 'Bo', url: WEB }, { name: 'writan_analytics', value: '0', url: WEB }])

  // ── Word
  await a.page.getByRole('button', { name: /New document/ }).first().click()
  await a.page.waitForFunction(() => window.__docxEditor)
  await a.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await a.page.keyboard.type('Hello from Ada.')
  await a.page.keyboard.press('Enter')
  await a.page.keyboard.type('Host end.')
  await share(a.page, 'Ada')
  const began = await open()
  await b.page.getByRole('heading', { name: 'Waiting to be let in…' }).waitFor({ timeout: 30_000 })
  check('the web page reaches the host over iroh and waits to be let in', true)
  // The page's come from the exchange compiled to WebAssembly, the relay's from the app's own build.
  // Said by a screen reader, since they come into a status that was there before them.
  const words = await b.page.getByRole('status').locator('.join-words strong').innerText()
  const hosts = /^letting in Bo: ([a-z]+ [a-z]+)$/m.exec(out)?.[1]
  check('both people see the same two words', !!hosts && words === hosts, `${words} / ${hosts}`)
  if (shots) await b.page.locator('.web-card').screenshot({ path: `${shots}/p2p-waiting.png` })
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Hello from Ada.'), null, { timeout: 60_000 })
  check('the document arrives over iroh', true, `${Date.now() - began} ms from opening the link`)
  await b.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await b.page.keyboard.press('Control+End')
  await b.page.keyboard.type(' Bo from the web.')
  await a.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Bo from the web.'))
  check('the web guest’s typing reaches the host', true)
  await a.page.keyboard.press('Control+End')
  await a.page.keyboard.type(' Ada again.')
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Ada again.'))
  check('both copies end the same', (await a.page.locator('.docx-pages').innerText()) === (await b.page.locator('.docx-pages').innerText()))

  // A drop reconnects with the seat the host gave the browser, with edits meanwhile kept.
  const tabId = await b.page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)
  check('the test can drop the guest', await b.page.evaluate((id) => window.__collabTest.drop(id, true), tabId))
  await b.page.locator('.collab-banner').waitFor()
  check('the page says it is reconnecting', /Reconnecting/.test(await b.page.locator('.collab-banner').innerText()), await b.page.locator('.collab-banner').innerText())
  await b.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await b.page.keyboard.press('Control+End')
  await b.page.keyboard.type(' Bo while offline.')
  await a.page.keyboard.press('Control+Home')
  await a.page.keyboard.type('Ada while Bo was away. ')
  // The welcome is what should catch the guest up, so let these reach the host's relay first.
  await a.page.waitForFunction(() => !window.__docxEditor.doc.collabPending())
  check('the test can reconnect the guest', await b.page.evaluate((id) => window.__collabTest.reconnect(id), tabId))
  await a.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Bo while offline.'), null, { timeout: 60_000 })
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Ada while Bo was away.'), null, { timeout: 60_000 })
  check('both copies end the same after reconnecting over iroh', (await a.page.locator('.docx-pages').innerText()) === (await b.page.locator('.docx-pages').innerText()))
  if (shots) await b.page.screenshot({ path: `${shots}/p2p-word.png`, clip: { x: 0, y: 0, width: 1280, height: 560 } })

  // ── PowerPoint
  await a.page.getByRole('tab', { name: 'Home' }).click()
  await a.page.getByRole('button', { name: 'New presentation', exact: true }).first().click()
  await a.page.waitForFunction(() => window.__slides?.slides?.length >= 1)
  await share(a.page, 'Ada')
  await open()
  await b.page.waitForFunction(() => window.__slides?.slides?.length >= 1, null, { timeout: 60_000 })
  const before = await a.page.evaluate(() => window.__slides.slides.length)
  await b.page.evaluate(() => window.__slides.run({ cmd: 'addSlide', after: 0, layout: null }))
  await a.page.waitForFunction((n) => window.__slides.slides.length === n + 1, before)
  check('a slide the web guest adds shows for the host', true)
  await a.page.evaluate(() => window.__slides.run({ cmd: 'addSlide', after: 0, layout: null }))
  await b.page.waitForFunction((n) => window.__slides.slides.length === n + 2, before)
  check('a slide the host adds shows for the web guest', true)
  if (shots) await b.page.screenshot({ path: `${shots}/p2p-slides.png`, clip: { x: 0, y: 0, width: 1280, height: 560 } })

  // ── Excel
  await a.page.getByRole('tab', { name: 'Home' }).click()
  await a.page.getByRole('button', { name: /New workbook/ }).first().click()
  await a.page.waitForFunction(() => window.__sheets)
  await a.page.evaluate(() => window.__sheets.run({ cmd: 'input', sheet: 0, row: 0, col: 0, text: '2' }))
  await share(a.page, 'Ada')
  await open()
  await b.page.waitForFunction(() => window.__sheets && JSON.parse(window.__sheets.doc.cell(0, 0, 0)).display === '2', null, { timeout: 60_000 })
  await b.page.evaluate(() => window.__sheets.run({ cmd: 'input', sheet: 0, row: 1, col: 0, text: '=A1*21' }))
  await a.page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 1, 0)).display === '42')
  check('a formula the web guest types computes on the host', true)
  await a.page.evaluate(() => window.__sheets.run({ cmd: 'input', sheet: 0, row: 2, col: 0, text: 'from Ada' }))
  await b.page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 2, 0)).display === 'from Ada')
  check('the host’s cell reaches the web guest', true)
  if (shots) await b.page.screenshot({ path: `${shots}/p2p-sheets.png`, clip: { x: 0, y: 0, width: 1280, height: 560 } })

  // ── A code nobody has
  await b.page.goto(`${WEB}?load=${++loads}#100000`)
  await b.page.getByRole('alert').waitFor({ timeout: 30_000 })
  check('a code nobody shares says so', /nobody|any more|too many/i.test(await b.page.getByRole('alert').innerText()), await b.page.getByRole('alert').innerText())
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}

relay.kill()
a.logs.push(...logs)
await b.browser.close()
await done(a.browser, a.logs)
