// How long what one person types takes to reach the other: two copies of the app share a document
// through a relay, and both type in it at once.
//
//   RELAY_BIN=<relay> [FILES=<folder>] [DOC=file.docx] node tests/stress/perf/collab-latency.mjs [seconds] [keys a second]
//
// With FILES, the relay keeps the session in a file there first, as the app does (keep.rs); put it
// on the disk to measure. Compare release builds, in turns, since the machine's load matters:
//   cd src-tauri && cargo build --release -p collab-relay
// `relay` is from one page sending a change to the other hearing of it, `echo` to the sender
// itself, and `seen` from the key to the letter being in the other's page.
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { launch, start, giveName, startRelay } from '../ui/harness.mjs'

const seconds = Number(process.argv[2]) || 15
const rate = Number(process.argv[3]) || 8
const doc = process.env.DOC ?? fileURLToPath(new URL('generated/normal-document.docx', import.meta.url))

/** Runs in each page before the app: when each change goes out and comes in, by its id. */
function watch() {
  const now = () => performance.timeOrigin + performance.now()
  const t = (window.__times = { sent: {}, heard: {}, keys: [], seen: [] })
  const id = (data) => (typeof data === 'string' && data.startsWith('{"t":"op",') ? /"id":"([^"]+)"/.exec(data.slice(0, 300))?.[1] : undefined)
  const Real = window.WebSocket
  window.WebSocket = class extends Real {
    constructor(...args) {
      super(...args)
      this.addEventListener('message', (e) => {
        const op = id(e.data)
        if (op) t.heard[op] = now()
      })
    }
    send(data) {
      const op = id(data)
      if (op) t.sent[op] ??= now()
      super.send(data)
    }
  }
  /** Notes each time one more `letter` of the other's is in the page. */
  window.__watchFor = (letter) => {
    const look = () => {
      const n = document.querySelector('.docx-pages').textContent.split(letter).length - 1
      while (t.seen.length < n) t.seen.push(now())
    }
    new MutationObserver(look).observe(document.querySelector('.docx-pages'), { childList: true, characterData: true, subtree: true })
  }
  window.addEventListener('keydown', (e) => e.key.length === 1 && !e.ctrlKey && t.keys.push(now()), true)
}

const relay = await startRelay(process.env.FILES ? ['--files', process.env.FILES] : [])
const [a, b] = [await launch({ tauri: false, scale: 1, init: watch }), await launch({ tauri: false, scale: 1, init: watch })]
for (const { page } of [a, b]) {
  await relay.share(page)
  await start(page)
}
await a.page.evaluate((base64) => {
  const bytes = Uint8Array.from(atob(base64), (c) => c.charCodeAt(0))
  window.__workspace.useWorkspace.getState().openUnsaved(bytes, 'Normal.docx')
}, readFileSync(doc).toString('base64'))
await a.page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.progressive)
await a.page.getByRole('button', { name: 'Share on your network' }).click()
await a.page.getByRole('dialog', { name: 'Share on your network' }).getByRole('button', { name: /^(Save and )?Share$/ }).click()
await giveName(a.page, 'Ada')
const invite = await a.page.getByLabel('Invite link', { exact: true }).inputValue()
await a.page.keyboard.press('Escape')
await b.page.getByRole('button', { name: 'Join a shared document…' }).click()
const dialog = b.page.getByRole('dialog', { name: 'Join a shared document' })
await dialog.getByLabel('Code or link').fill(invite)
await dialog.getByRole('button', { name: 'Join' }).click()
await giveName(b.page, 'Bo')
await b.page.waitForFunction(() => window.__docxEditor && document.querySelector('.docx-page-content span'))

// Each in a paragraph of their own, with a letter the document doesn't have.
const [LA, LB] = ['Q', 'Z']
for (const [{ page }, y, other] of [[a, 120, LB], [b, 320, LA]]) {
  await page.locator('.docx-content-mount').click({ position: { x: 300, y } })
  await page.evaluate((letter) => window.__watchFor(letter), other)
}
const type = async (page, letter, offset) => {
  await page.waitForTimeout(offset)
  for (let i = 0, next = Date.now(); i < seconds * rate; i++) {
    await page.keyboard.press(letter)
    next += 1000 / rate
    await page.waitForTimeout(Math.max(0, next - Date.now()))
  }
}
await Promise.all([type(a.page, LA, 0), type(b.page, LB, 500 / rate)])
await a.page.waitForTimeout(1000)
const [ta, tb] = await Promise.all([a, b].map(({ page }) => page.evaluate(() => window.__times)))
const out = { relay: [], echo: [], seen: [] }
for (const [from, to] of [[ta, tb], [tb, ta]]) {
  for (const [id, at] of Object.entries(from.sent)) {
    if (to.heard[id]) out.relay.push(to.heard[id] - at)
    if (from.heard[id]) out.echo.push(from.heard[id] - at)
  }
  from.keys.forEach((at, i) => to.seen[i] && out.seen.push(to.seen[i] - at))
}
const at = (all, p) => +all.toSorted((x, y) => x - y)[Math.floor((all.length - 1) * p)]?.toFixed(1)
console.log(JSON.stringify(Object.fromEntries(Object.entries(out).map(([k, all]) => [k, { n: all.length, median: at(all, 0.5), p95: at(all, 0.95), worst: at(all, 1) }]))))
await Promise.all([a.browser.close(), b.browser.close()])
process.exit(0)
