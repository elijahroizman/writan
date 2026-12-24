// The host removes people from a shared document: one who's typing and has an AI agent in it, one
// who's away, and one who came back. Each keeps their copy with everything they typed, and hears
// they were removed. Someone else with the same name isn't touched.
//
// Shares through a relay of its own with MCP on (startRelay in harness.mjs), built first with:
//   cd src-tauri && cargo build -p collab-relay
// There nobody asks to be let in, so a copy's own key stands for its seat. With the app's seats and
// codes: src-tauri/src/collab/p2p.rs, `someone_removed_is_told_and_cant_come_back`.
// SHOTS=dir saves screenshots.
import { launch, start, check, done, giveName, settled, startRelay, AGENTS } from './harness.mjs'

const relay = await startRelay(AGENTS)
const shots = process.env.SHOTS
const a = await launch({ tauri: false, init: () => localStorage.setItem('workspace.collabRemove', '1') })
// This Lee's page answers the agent.
const b = await launch({
  tauri: false,
  init: () => {
    localStorage.setItem('workspace.agentsBridgeKey', 'agents-test-key')
    localStorage.setItem('workspace.ai', JSON.stringify({ agents: true, token: 'agents-test-token' }))
  },
})
const c = await launch({ tauri: false })
const logs = []
for (const [who, { page }] of Object.entries({ host: a, lee: b, other: c })) {
  await relay.share(page)
  page.on('pageerror', (e) => logs.push(`[pageerror ${who}] ${e.message}`))
}

// What the relay tells the host, to say it again with whose agent it is: here an agent has a key of its
// own, so the relay can't know (relay.rs, `an_agent_comes_with_its_persons_client_and_never_their_seat`).
let toHost = null
let agentJoin = null
await a.page.routeWebSocket(/\/v1\//, (page) => {
  toHost = page
  const server = page.connectToServer()
  page.onMessage((m) => server.send(m))
  server.onMessage((m) => {
    const msg = typeof m === 'string' ? JSON.parse(m) : null
    if (msg?.t === 'join' && msg.agent) agentJoin = msg
    page.send(m)
  })
})

let session = null
let id = 0
async function mcp(method, params) {
  const res = await fetch(`${relay.mcp}?agent=codex`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream', ...(session ? { 'Mcp-Session-Id': session } : {}) },
    body: JSON.stringify({ jsonrpc: '2.0', ...(method.startsWith('notifications/') ? {} : { id: ++id }), method, params }),
  })
  session = res.headers.get('mcp-session-id') ?? session
  return res.status === 202 ? null : (await res.json()).result
}
const tool = async (name, args = {}) => (await mcp('tools/call', { name, arguments: args })).content.map((x) => x.text).join('\n')

const text = (page) => page.evaluate(() => document.querySelector('.docx-pages').innerText.trim())
const type = (page, words) => page.evaluate((words) => { for (const ch of words) window.__docxEditor.run({ cmd: 'insertText', text: ch }) }, words)
const share = (page) => page.evaluate(() => window.__collab.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId] ?? null)
const banner = (page) => page.locator('.collab-banner').innerText()
async function join(page, invite) {
  await page.getByRole('tab', { name: 'Home' }).click()
  await page.getByRole('button', { name: 'Join a shared document…' }).click()
  const dialog = page.getByRole('dialog', { name: 'Join a shared document' })
  await dialog.getByLabel('Code or link').fill(invite)
  await dialog.getByRole('button', { name: 'Join' }).click()
  await giveName(page, 'Lee')
  await dialog.waitFor({ state: 'detached' })
  await page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Hello.'))
}
const people = a.page.getByRole('list', { name: 'People in this document' })
async function remove(row) {
  await row.getByRole('button', { name: /^Remove / }).click()
  const ask = a.page.locator('.dialog').filter({ hasText: 'from this document?' })
  await ask.waitFor()
  return ask
}

try {
  for (const { page } of [a, b, c]) await start(page)
  await a.page.getByRole('button', { name: /New document/ }).first().click()
  await a.page.waitForFunction(() => window.__docxEditor)
  await a.page.evaluate(() => window.__docxEditor.run({ cmd: 'insertText', text: 'Hello.' }))
  await a.page.getByRole('button', { name: 'Share on your network' }).click()
  await a.page.getByRole('dialog', { name: 'Share on your network' }).getByRole('button', { name: /^(Save and )?Share$/ }).click()
  await giveName(a.page, 'Ada')
  const invite = await a.page.getByLabel('Invite link', { exact: true }).inputValue()
  await join(b.page, invite)
  await join(c.page, invite)
  await mcp('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'codex-mcp-client', version: '1' } })
  await mcp('notifications/initialized')
  const doc = /document: "([^"]+)"/.exec(await tool('list_documents'))?.[1]
  await tool('read_document', { document: doc })
  await people.getByText('Lee’s Codex').waitFor()
  check('everyone who joined can be removed', (await people.getByRole('button', { name: /^Remove Lee/ }).count()) === 3)
  const row = (name) => people.getByRole('listitem').filter({ has: a.page.getByRole('button', { name: `Remove ${name}`, exact: true }) })
  check('two people with one name are numbered', (await row('Lee').count()) === 1 && (await row('Lee (2)').getByText('Lee (2)', { exact: true }).count()) === 1)

  // ── Whose agent it is.
  // Once the notes about who joined are gone.
  if (shots) await a.page.waitForTimeout(8000)
  let whose = await remove(row('Lee’s Codex'))
  if (shots) await a.page.screenshot({ path: `${shots}/agent-of-someone.png` })
  check('an older relay doesn’t say whose an agent is', /Remove the person behind Lee’s Codex from/.test(await whose.innerText()), await whose.innerText())
  await whose.getByRole('button', { name: 'Cancel' }).click()
  for (const [page, name] of [[c.page, 'Lee (2)'], [b.page, 'Lee']]) {
    toHost.send(JSON.stringify({ ...agentJoin, person: (await share(page)).you.client }))
    await row(`${name}’s Codex`).waitFor()
    whose = await remove(row(`${name}’s Codex`))
    if (shots) await a.page.screenshot({ path: `${shots}/agent-of-${name}.png` })
    check(`${name}’s agent is shown as theirs, and the question names them`, (await whose.innerText()).includes(`Remove ${name} from this document?`), await whose.innerText())
    await whose.getByRole('button', { name: 'Cancel' }).click()
  }

  if (shots) await a.page.screenshot({ path: `${shots}/people.png` })

  // ── Someone typing, with an agent.
  const lee = row('Lee')
  let ask = await remove(lee)
  if (shots) await a.page.screenshot({ path: `${shots}/question.png` })
  await ask.getByRole('button', { name: 'Cancel' }).click()
  check('Cancel removes nobody', (await share(a.page)).peers.length === 3)
  check('and the panel stays', await people.isVisible())
  ask = await remove(lee)
  // Any faster keeps a slow computer's page too busy to click Remove on.
  await b.page.evaluate(() => {
    window.__typed = 0
    window.__typing = setInterval(() => window.__docxEditor.run({ cmd: 'insertText', text: 'y', n: ++window.__typed }), 20)
  })
  await b.page.waitForTimeout(150)
  await ask.getByRole('button', { name: 'Remove' }).click()
  await b.page.locator('.collab-banner').waitFor()
  await b.page.evaluate(() => clearInterval(window.__typing))
  const told = await banner(b.page)
  check('they’re told who removed them', /^Ada removed you from this document/.test(told) && /This copy is yours now; save a copy to keep it\./.test(told), told)
  if (shots) await b.page.screenshot({ path: `${shots}/removed.png` })
  const kept = await b.page.evaluate(() => [document.querySelector('.docx-pages').innerText.split('y').length - 1, window.__typed])
  check('their copy keeps everything they typed', kept[0] === kept[1] && kept[0] > 0, JSON.stringify(kept))
  check('it isn’t shared any more', (await share(b.page)).status === 'ended')
  const left = await settled(() => share(a.page), (s) => s.peers.length === 1)
  check('their agent goes too, and the other Lee stays', left.peers.length === 1 && !left.peers[0].agent, JSON.stringify(left.peers))
  check('they aren’t listed as away', !(left.away ?? []).length)
  const before = await text(a.page)
  await type(b.page, 'after')
  await type(c.page, 'other ')
  const now = await settled(() => text(a.page), (t) => t.includes('other '))
  check('the other goes on, and nothing more comes from who was removed', now.includes('other ') && now.split('y').length === before.split('y').length && !now.includes('after'), now.slice(0, 80))

  check('who stays keeps their number', (await row('Lee (2)').count()) === 1 && (await row('Lee').count()) === 0)

  // ── They come back. Then both are away, and still told apart.
  await join(b.page, invite)
  await settled(() => share(a.page), (s) => s.peers.length === 2)
  const drop = (page) => page.evaluate(() => window.__collabTest.drop(window.__workspace.useWorkspace.getState().activeId, true))
  await drop(c.page)
  await drop(b.page)
  const both = (await settled(() => share(a.page), (s) => s.away?.length === 2)).away
  check('two away with one name differ by color', both.length === 2 && both[0].color !== both[1].color, JSON.stringify(both))
  check('and by number', (await row('Lee').getByText('Not here now').count()) === 1 && (await row('Lee (2)').getByText('Not here now').count()) === 1)
  if (shots) await a.page.waitForTimeout(8000)
  if (shots) await a.page.screenshot({ path: `${shots}/both-away.png` })
  ask = await remove(row('Lee (2)'))
  check('the question says which', /Remove Lee \(2\) from this document\?/.test(await ask.innerText()), await ask.innerText())
  await ask.getByRole('button', { name: 'Cancel' }).click()
  for (const { page } of [b, c]) await page.evaluate(() => window.__collabTest.reconnect(window.__workspace.useWorkspace.getState().activeId))
  await settled(() => share(a.page), (s) => s.peers.length === 2)

  // ── Removed again.
  await (await remove(row('Lee'))).getByRole('button', { name: 'Remove' }).click()
  await b.page.waitForFunction(() => window.__collab.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId]?.status === 'ended')
  check('someone can be removed twice', /^Ada removed you/.test(await banner(b.page)), await banner(b.page))

  // ── The other, while away.
  await c.page.evaluate(() => window.__collabTest.drop(window.__workspace.useWorkspace.getState().activeId, true))
  await type(c.page, 'offline ')
  const away = people.getByRole('listitem').filter({ hasText: 'Not here now' })
  await away.waitFor()
  check('someone away is still listed', (await away.count()) === 1)
  if (shots) await a.page.screenshot({ path: `${shots}/away.png` })
  await (await remove(away)).getByRole('button', { name: 'Remove' }).click()
  await away.waitFor({ state: 'detached' })
  await c.page.evaluate(() => window.__collabTest.reconnect(window.__workspace.useWorkspace.getState().activeId))
  await c.page.waitForFunction(() => window.__collab.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId]?.status === 'ended')
  const why = await banner(c.page)
  check('they hear it when they come back, and that something wasn’t sent', /^Ada removed you from this document, and your last changes didn’t reach the others\./.test(why), why)
  check('what they typed meanwhile is in their copy only', (await text(c.page)).includes('offline ') && !(await text(a.page)).includes('offline '))
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
} finally {
  await b.browser.close()
  await c.browser.close()
  await done(a.browser, [...logs, ...a.logs])
}
