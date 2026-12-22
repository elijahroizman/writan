// A guest whose connection drops: their copy comes back by itself, with what both people did
// meanwhile. And pictures: one too big to share is taken out again, and a small one put in after it
// still reaches the others, though the engine sent both with the first change.
//
// Shares through a relay of its own (startRelay in harness.mjs), which has to be built first:
//   cd src-tauri && cargo build -p collab-relay
import { launch, start, check, done, giveName, settled, startRelay } from './harness.mjs'

const a = await launch({ tauri: false })
const b = await launch({ tauri: false })
const relay = await startRelay()
await relay.share(a.page)
await relay.share(b.page)
const logs = []
a.page.on('pageerror', (e) => logs.push(`[pageerror a] ${e.message}`))
b.page.on('pageerror', (e) => logs.push(`[pageerror b] ${e.message}`))

const text = (page) => page.evaluate(() => document.querySelector('.docx-pages').innerText)
const type = (page, words) => page.evaluate((text) => window.__docxEditor.run({ cmd: 'insertText', text }), words)
/** The bytes of each picture a page shows, once they've loaded. */
const pictures = (page) =>
  page.evaluate(async () => Promise.all([...document.querySelectorAll('.docx-pages img')].map(async (img) => (img.src ? (await (await fetch(img.src)).arrayBuffer()).byteLength : 0))))
/** Puts in a picture of about `size` bytes, a dot and noise after it, `times` times in one change. */
const insertPicture = (page, size, times = 1) =>
  page.evaluate(([size, times]) => {
    const dot = Uint8Array.from(atob('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='), (c) => c.charCodeAt(0))
    const bytes = new Uint8Array(size)
    for (let i = 0; i < size; i += 65536) crypto.getRandomValues(bytes.subarray(i, Math.min(size, i + 65536)))
    bytes.set(dot)
    for (let i = 0; i < times; i++) window.__docxEditor.doc.insertImage(bytes, 'image/png', 40, 40)
    window.__docxEditor.refresh()
  }, [size, times])
const dropped = (page, what) => page.evaluate((what) => window.__collabTest[what](window.__workspace.useWorkspace.getState().activeId, true), what)

try {
  await start(a.page)
  await start(b.page)
  await a.page.getByRole('button', { name: /New document/ }).first().click()
  await a.page.waitForFunction(() => window.__docxEditor)
  await type(a.page, 'Hello.')
  await a.page.evaluate(() => window.__docxEditor.run({ cmd: 'enter' }))
  await type(a.page, 'Second.')
  await a.page.getByRole('button', { name: 'Share on your network' }).click()
  await a.page.getByRole('dialog', { name: 'Share on your network' }).getByRole('button', { name: /^(Save and )?Share$/ }).click()
  await giveName(a.page, 'Ada')
  const invite = await a.page.getByLabel('Invite link', { exact: true }).inputValue()
  await a.page.keyboard.press('Escape')
  await b.page.getByRole('tab', { name: 'Home' }).click()
  await b.page.getByRole('button', { name: 'Join a shared document…' }).click()
  const dialog = b.page.getByRole('dialog', { name: 'Join a shared document' })
  await dialog.getByLabel('Code or link').fill(invite)
  await dialog.getByRole('button', { name: 'Join' }).click()
  await giveName(b.page, 'Bo')
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Second.'))

  // ── The connection drops, and both go on.
  check('the test can drop the guest', await dropped(b.page, 'drop'))
  const banner = b.page.locator('.collab-banner')
  await banner.waitFor()
  check('the bar says who it lost, and that it’s reconnecting', /Lost the connection to Ada\. Reconnecting/.test(await banner.innerText()), await banner.innerText())
  await type(b.page, 'From Bo, offline. ')
  await type(a.page, ' From Ada, meanwhile.')
  await b.page.keyboard.press('ControlOrMeta+s')
  const saving = b.page.getByText(/Your changes go to them once the connection is back/)
  check('Ctrl+S doesn’t say the changes are there already', await saving.waitFor({ timeout: 3000 }).then(() => true, () => false))
  await b.page.keyboard.press('Escape')
  await dropped(b.page, 'reconnect')
  const both = (t) => t.includes('From Bo, offline.') && t.includes('From Ada, meanwhile.')
  const [ta, tb] = [await settled(() => text(a.page), both), await settled(() => text(b.page), both)]
  check('both copies have what both typed meanwhile, once', both(ta) && ta === tb && ta.split('offline').length === 2, JSON.stringify([ta, tb]))
  check('the bar is gone', (await banner.count()) === 0)

  // ── A picture too big to share, then a small one, both put in offline.
  await dropped(b.page, 'drop')
  await insertPicture(b.page, 55 << 20)
  await b.page.evaluate(() => window.__docxEditor.run({ cmd: 'move', to: 'docEnd', extend: false }))
  await insertPicture(b.page, 5000)
  await dropped(b.page, 'reconnect')
  const told = b.page.getByText(/too big to share/)
  check('the guest is told the big one is too big', await told.waitFor({ timeout: 30_000 }).then(() => true, () => false))
  await b.page.getByRole('button', { name: 'OK' }).click()
  const small = (sizes) => sizes.length === 1 && sizes[0] === 5000
  const [pa, pb] = [await settled(() => pictures(a.page), small), await settled(() => pictures(b.page), small)]
  check('the small one reaches the host, whole', small(pa), JSON.stringify(pa))
  check('and is all the guest has', small(pb), JSON.stringify(pb))
  await type(b.page, ' Still here.')
  check('sharing goes on', (await settled(() => text(a.page), (t) => t.includes('Still here.'))).includes('Still here.'))

  // ── Two pictures that fit one at a time, but not in one change.
  await dropped(b.page, 'drop')
  await insertPicture(b.page, 27 << 20)
  await insertPicture(b.page, 27 << 20)
  await dropped(b.page, 'reconnect')
  const three = (sizes) => sizes.length === 3 && sizes.every((n) => n > 0)
  let got = []
  for (let i = 0; i < 6 && !three(got); i++) got = await settled(() => pictures(a.page), three)
  check('two that fit one at a time both arrive', three(got), JSON.stringify(got))
  check('and nobody is told off', (await told.count()) === 0)

  // ── Both in one change: it's taken out again, and what it held doesn't stay in memory.
  if (b.browser.browserType().name() === 'chromium') {
    const cdp = await b.page.context().newCDPSession(b.page)
    const heap = async () => {
      await cdp.send('HeapProfiler.collectGarbage')
      return (await cdp.send('Runtime.getHeapUsage')).usedSize / 2 ** 20
    }
    const before = await heap()
    await dropped(b.page, 'drop')
    await insertPicture(b.page, 27 << 20, 2)
    await dropped(b.page, 'reconnect')
    await told.waitFor({ timeout: 30_000 })
    await b.page.getByRole('button', { name: 'OK' }).click()
    check('two at once are taken out again', three(await settled(() => pictures(b.page), three)))
    await type(b.page, ' And on.')
    await settled(() => text(a.page), (t) => t.includes('And on.'))
    const more = (await settled(async () => (await heap()) - before, (mb) => mb < 20))
    check('and aren’t kept in memory', more < 20, `${more.toFixed(1)} MB more`)
  }
} finally {
  await a.browser.close()
  await done(b.browser, logs)
}
