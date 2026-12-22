// A guest comes back to a document whose sharer lost some of it, as when the file the session is
// kept in was damaged: the relay doesn't have the last change the guest heard. The guest's own copy
// may be the only one with that, so it stays as it is, as theirs, and the sharer's opens beside.
//
// Shares through a relay of its own (startRelay in harness.mjs), which has to be built first:
//   cd src-tauri && cargo build -p collab-relay
import { launch, start, check, done, giveName, settled, startRelay } from './harness.mjs'

const a = await launch({ tauri: false })
const b = await launch({ tauri: false })
const relay = await startRelay()
await relay.share(a.page)
await relay.share(b.page)
/** The guest's hello, on coming back, names a change the relay doesn't have. */
let lost = false
/** What happens to the guest's next connection once the relay's welcome is there: `(page, m) => …`. */
let atWelcome = null
await b.page.routeWebSocket((url) => url.href.startsWith(relay.url), (page) => {
  const server = page.connectToServer()
  let since = false
  page.onMessage((m) => {
    const hello = typeof m === 'string' && m.startsWith('{"t":"hello"') ? JSON.parse(m) : null
    since ||= hello?.since !== undefined
    server.send(hello?.epoch && lost ? JSON.stringify({ ...hello, h: 'ffffffffffffffff' }) : m)
  })
  server.onMessage((m) => {
    if (atWelcome && !since && typeof m !== 'string') atWelcome(page, m, server)
    else page.send(m)
  })
})

const ws = (page, f, arg) => page.evaluate(([f, arg]) => new Function('ws', 'collab', 'arg', `return (${f})(ws, collab, arg)`)(window.__workspace.useWorkspace.getState(), window.__collab.useCollab.getState(), arg), [String(f), arg])
const titles = () => ws(b.page, (ws) => ws.tabs.map((t) => t.title))
const front = () => ws(b.page, (ws) => ws.activeId)
const text = (page) => page.evaluate(() => [...document.querySelectorAll('.docx-pages')].find((p) => p.checkVisibility())?.innerText ?? '')
const type = (page, words) => page.evaluate((text) => window.__docxEditor.run({ cmd: 'insertText', text }), words)
const banner = b.page.locator('.collab-banner')
const test = (id, what) => b.page.evaluate(([id, what]) => window.__collabTest[what](id, true), [id, what])

/** Ada shares a new document, and Bo joins it. Returns Bo's tab. */
async function shareNew(kind, fill, there) {
  await a.page.getByRole('tab', { name: 'Home' }).click()
  await a.page.getByRole('button', { name: kind }).first().click()
  await fill()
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
  await dialog.waitFor({ state: 'detached' })
  await there()
  const id = await front()
  await b.page.waitForFunction((id) => window.__collab.useCollab.getState()[id]?.status === 'live', id)
  return id
}
const word = (words) =>
  shareNew(
    /New document/,
    async () => {
      await a.page.waitForFunction(() => window.__docxEditor)
      await type(a.page, words)
    },
    () => b.page.waitForFunction((words) => [...document.querySelectorAll('.docx-pages')].some((p) => p.checkVisibility() && p.textContent.includes(words)), words),
  )
/** Bo's tabs go, so that each case starts alone. */
const clear = () =>
  b.page.evaluate(async () => {
    const { useWorkspace } = window.__workspace
    for (const { id } of useWorkspace.getState().tabs) {
      window.__collabTest.leave(id)
      useWorkspace.getState().markDirty(id, false)
      await useWorkspace.getState().closeTab(id)
    }
  })
const state = (id) => ws(b.page, (ws, collab, id) => ({ status: collab[id]?.status, message: collab[id]?.message ?? '', dirty: ws.tabs.find((t) => t.id === id)?.dirty }), id)

try {
  await start(a.page)
  await start(b.page)

  // ── Coming back to what the relay has goes on as before.
  let mine = await word('Hello. ')
  await type(a.page, 'Ada one. ')
  await settled(() => text(b.page), (t) => t.includes('Ada one.'))
  await test(mine, 'drop')
  await type(b.page, 'Bo, offline. ')
  await type(a.page, 'Ada two. ')
  await test(mine, 'reconnect')
  const all = (t) => ['Hello.', 'Ada one.', 'Ada two.', 'Bo, offline.'].every((w) => t.includes(w))
  const [ta, tb] = [await settled(() => text(a.page), all), await settled(() => text(b.page), all)]
  check('a copy that heard what the relay has only gets what it missed', all(ta) && ta === tb && (await titles()).length === 1, JSON.stringify([ta, tb]))

  // ── The relay doesn't have the last change Bo heard, and Bo typed since.
  await test(mine, 'drop')
  await type(b.page, 'Unsent. ')
  lost = true
  await test(mine, 'reconnect')
  await settled(() => state(mine), (s) => s.status === 'ended')
  lost = false
  const kept = await state(mine)
  check('the guest’s copy stays, unsaved, and in front', kept.status === 'ended' && kept.dirty === true && (await front()) === mine, JSON.stringify(kept))
  check('with everything they saw and typed', (await text(b.page)).includes('Unsent.') && all(await text(b.page)), await text(b.page))
  check('its bar says why, and offers to save it', /^Ada’s document no longer has everything you saw in it\. This is your own copy.*Ada’s is in the next tab\./.test(await banner.innerText()) && (await banner.getByRole('button', { name: /Save a Copy/ }).count()) === 1, await banner.innerText())
  const [first, second, ...more] = await ws(b.page, (ws) => ws.tabs.map((t) => t.id))
  check('Ada’s is in the next tab', first === mine && !!second && !more.length, JSON.stringify(await titles()))
  check('crash recovery keeps the guest’s copy', await settled(() => b.page.evaluate((id) => new Promise((resolve) => {
    const open = indexedDB.open('writan-recovery')
    open.onsuccess = () => {
      const get = open.result.transaction('docs').objectStore('docs').getAllKeys()
      get.onsuccess = () => { open.result.close(); resolve(get.result.includes(id)) }
    }
  }), mine), Boolean))
  await ws(b.page, (ws, _, id) => ws.activate(id), second)
  await b.page.waitForFunction(() => window.__docxEditor)
  const theirs = await settled(() => text(b.page), (t) => t.includes('Ada two.'))
  check('which has the document as Ada has it', theirs === (await text(a.page)) && !theirs.includes('Unsent.'), theirs)
  await type(a.page, 'Ada three. ')
  check('and follows it', (await settled(() => text(b.page), (t) => t.includes('Ada three.'))).includes('Ada three.'))
  await clear()

  // ── Everything Bo typed had arrived, and the relay lost it: only Bo's copy has it now.
  mine = await word('Start. ')
  await type(b.page, 'Arrived. ')
  await settled(() => text(a.page), (t) => t.includes('Arrived.'))
  await b.page.waitForFunction((id) => !window.__collabTest.pending(id), mine)
  await ws(b.page, (ws, _, id) => ws.markDirty(id, false), mine)
  await test(mine, 'drop')
  lost = true
  await test(mine, 'reconnect')
  await settled(() => state(mine), (s) => s.status === 'ended')
  lost = false
  const only = await state(mine)
  check('a copy with all of it sent stays too, and closing it asks', only.status === 'ended' && only.dirty === true && (await text(b.page)).includes('Arrived.'), JSON.stringify([only, await text(b.page)]))
  await clear()

  // ── Nothing heard and nothing typed: the new one takes its place.
  mine = await word('Untouched. ')
  const before = await ws(b.page, (ws) => ws.tabs.length)
  await test(mine, 'drop')
  lost = true
  await test(mine, 'reconnect')
  const swapped = await settled(async () => ({ front: await front(), tabs: (await titles()).length }), (s) => s.front !== mine && s.tabs === before)
  lost = false
  check('a copy with nothing of its own is replaced where it was', swapped.front !== mine && swapped.tabs === before && (await state(swapped.front)).status === 'live', JSON.stringify([swapped, before]))
  await clear()

  // ── What can happen between the relay's welcome and the new tab having the document.
  const welcome = (then) => {
    atWelcome = (page, m, server) => {
      atWelcome = null
      then(page, m, server)
    }
  }
  const interrupted = async (name, then, meanwhile, expected) => {
    mine = await word('Shared. ')
    await type(a.page, 'Heard. ')
    await settled(() => text(b.page), (t) => t.includes('Heard.'))
    await test(mine, 'drop')
    await type(b.page, 'Unsent. ')
    lost = true
    let held = null
    welcome((page, m, server) => {
      held = () => page.send(m)
      then?.(page, m, server)
    })
    await test(mine, 'reconnect')
    await settled(() => held !== null, Boolean)
    lost = false
    await meanwhile?.(held)
    const got = await settled(async () => ({ ...(await state(mine)), tabs: (await titles()).length }), (s) => expected(s))
    await ws(b.page, (ws, _, id) => ws.activate(id), mine)
    const t = await text(b.page)
    check(`${name}: the guest’s copy is whole`, expected(got) && ['Shared.', 'Heard.', 'Unsent.'].every((w) => t.includes(w)), JSON.stringify([got, t]))
    await clear()
  }
  const alone = (s) => s.tabs === 1
  await interrupted('sharing stops', (page, m) => (page.send(m), page.send('{"t":"end","reason":"host-stopped"}')), null, (s) => alone(s) && s.status === 'ended' && /Sharing has stopped, and your last changes didn’t reach Ada/.test(s.message))
  await interrupted('the guest leaves', null, async (send) => {
    await b.page.locator('.share-btn').click()
    await b.page.getByRole('button', { name: 'Leave' }).click()
    await b.page.getByRole('button', { name: 'Leave Anyway' }).click()
    send()
  }, (s) => alone(s) && !s.status)
  await interrupted('the guest saves a copy', null, async (send) => {
    await ws(b.page, (ws, _, id) => ws.save(id, { saveAs: true }), mine)
    send()
  }, (s) => s.tabs === 2 && s.status === 'ended')
  // Another drop: it comes back by itself, and is refused again until the relay is itself again.
  await interrupted('the connection drops again', (page, m) => (page.send(m), page.close()), null, (s) => alone(s) && s.status === 'live')

  // ── Both type in one cell, and the guest's is on its way: Ada's came first, so Bo's loses there.
  mine = await shareNew(
    /New workbook/,
    () => a.page.waitForFunction(() => window.__sheets),
    () => b.page.waitForFunction(() => window.__sheets),
  )
  const cell = (page) => page.evaluate(() => JSON.parse(window.__sheets.doc.cell(0, 0, 0)).display)
  const input = (page, text) => page.evaluate((text) => window.__sheets.run({ cmd: 'input', sheet: 0, row: 0, col: 0, text }), text)
  await a.page.evaluate(() => window.__sheets.run({ cmd: 'input', sheet: 0, row: 5, col: 0, text: 'heard' }))
  await b.page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 5, 0)).display === 'heard')
  // The page's name for a workbook goes to the one opened last.
  await b.page.evaluate(() => (window.__mine = window.__sheets))
  await test(mine, 'drop')
  await input(a.page, 'Ada’s')
  await input(b.page, 'Bo’s')
  lost = true
  await test(mine, 'reconnect')
  await settled(() => state(mine), (s) => s.status === 'ended')
  lost = false
  const own = () => b.page.evaluate(() => JSON.parse(window.__mine.doc.cell(0, 0, 0)).display)
  check('what the guest typed in a cell stays in their copy', (await own()) === 'Bo’s' && (await state(mine)).status === 'ended', await own())
  await ws(b.page, (ws, _, id) => ws.activate(ws.tabs.find((t) => t.id !== id).id), mine)
  await b.page.waitForFunction(() => window.__sheets)
  check('and Ada’s is in the other', (await settled(() => cell(b.page), (c) => c === 'Ada’s')) === 'Ada’s')
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}

a.logs.push(...b.logs)
await b.browser.close()
await done(a.browser, a.logs)
