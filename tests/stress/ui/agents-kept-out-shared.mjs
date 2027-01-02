// Keeping agents out of a document (agents-kept-out.mjs) that one is working in, and of one that's shared: the
// agent leaves and hears nothing more, whoever joined can't bring theirs or show it theirs, and it's up to the
// person who shares it while it is.
//
// Two computers, each with a relay that serves its agents' MCP (startRelay in harness.mjs). The host's page does
// what the app's does (`shareAsApp`). Build the relay first:
//   cd src-tauri && cargo build -p collab-relay
// SHOTS=dir saves screenshots.
import { copyFileSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { launch, start, open, check, done, giveName, settled, shareAsApp, shot, startRelay, AGENTS } from './harness.mjs'

const dir = mkdtempSync(join(tmpdir(), 'writan-kept-out-'))
process.once('exit', () => rmSync(dir, { recursive: true, force: true }))
const [relay, theirs] = await Promise.all([startRelay([...AGENTS, '--files', join(dir, 'collab'), '--commands']), startRelay(AGENTS)])

/** The app's side of asking a provider, which only writes down what it was told. */
const provider = () => {
  localStorage.setItem('workspace.provider', 'claude')
  window.__launches = []
  window.__stops = []
  const listeners = []
  window.__askNative = {
    listen: async (event, f) => event === 'agent-run-ended' && listeners.push(f),
    invoke: async (cmd, args) => {
      if (cmd === 'agents_installed') return { mcp: true, present: true }
      if (cmd === 'agents_launch') window.__launches.push(args)
      if (cmd === 'agents_stop') {
        window.__stops.push(args.run)
        listeners.forEach((f) => f({ payload: { run: args.run, code: null, stopped: true, reply: '', error: '' } }))
      }
      return true
    },
  }
}
const a = await launch({ init: provider })
await shareAsApp(a.context, a.page, () => relay)
await a.page.addInitScript((port) => {
  const real = window.__TAURI_INTERNALS__.invoke
  window.__approved = []
  window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
    if (cmd === 'agents_enable') return { port, bridgeKey: 'agents-test-key' }
    if (cmd === 'agents_sync') return []
    if (cmd === 'collab_approve_join') return void window.__approved.push(args)
    return real(cmd, args, opts)
  }
}, relay.port)
const b = await launch({
  tauri: false,
  init: `(${provider})(); localStorage.setItem('workspace.agentsBridgeKey', 'agents-test-key'); localStorage.setItem('workspace.ai', JSON.stringify({ agents: true, token: 'agents-test-token' }))`,
})
await theirs.share(b.page)

async function mcpClient(url, agent) {
  let session = null
  let id = 0
  const post = async (body) => {
    const res = await fetch(`${url}?agent=${agent}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream', ...(session ? { 'Mcp-Session-Id': session } : {}) },
      body: JSON.stringify(body),
    })
    session = res.headers.get('mcp-session-id') ?? session
    return res.status === 202 ? null : res.json()
  }
  await post({ jsonrpc: '2.0', id: ++id, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: agent, version: '1' } } })
  await post({ jsonrpc: '2.0', method: 'notifications/initialized' })
  return async (name, args = {}) => {
    const r = await post({ jsonrpc: '2.0', id: ++id, method: 'tools/call', params: { name, arguments: args } })
    return { text: r.error ? JSON.stringify(r.error) : r.result.content.map((c) => c.text ?? '').join('\n'), pictures: r.result?.content.filter((c) => c.type === 'image').length, error: !!(r.error || r.result.isError) }
  }
}

const active = (page) => page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)
const share = (page) => page.evaluate(() => window.__collab.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId] ?? null)
const agents = async (page) => ((await share(page))?.peers ?? []).filter((p) => p.agent).map((p) => p.agent).join()
const type = (page, words) => page.evaluate((text) => window.__docxEditor.run({ cmd: 'insertText', text }), words)
const toggle = (page, on) =>
  page.evaluate((on) => {
    const { tabs, activeId } = window.__workspace.useWorkspace.getState()
    window.__workspace.letAgentsIn(tabs.find((t) => t.id === activeId), on)
  }, on)
const item = (page) => page.getByRole('menuitemcheckbox', { name: 'Let agents in' })
/** How the item is in the tab's menu. */
const itemIn = async (page) => {
  await page.locator('.tab.active').click({ button: 'right' })
  await item(page).waitFor()
  const is = { on: (await item(page).getAttribute('aria-checked')) === 'true', enabled: await item(page).isEnabled() }
  await page.keyboard.press('Escape')
  await item(page).waitFor({ state: 'hidden' })
  return JSON.stringify(is)
}
const named = (page, name) => page.getByRole('dialog', { name: 'What’s your name?' }).waitFor({ timeout: 1500 }).then(() => giveName(page, name), () => {})
const askBox = (page) => page.getByRole('dialog', { name: 'Ask an agent' })
const REFUSED = 'Your person doesn’t let agents into this document.'

try {
  await Promise.all([start(a.page), start(b.page)])
  const [codex, claude] = await Promise.all([mcpClient(relay.mcp, 'codex'), mcpClient(theirs.mcp, 'claude')])
  const file = join(dir, 'Plan.docx')
  copyFileSync(fileURLToPath(new URL('../samples/L1-layout-check.docx', import.meta.url)), file)
  await open(a.page, file)
  await a.page.waitForFunction(() => window.__docxEditor)
  const doc = await active(a.page)

  // ── An agent that's in it already, on this computer
  check('the agent reads it', !(await codex('read_document', { document: doc })).error)
  const seen = await codex('view_document', { document: doc, page: 1, width: 400 })
  check('and sees it', seen.pictures === 1, seen.text)
  const waiting = codex('wait_for_changes', { document: doc, seconds: 20 })
  await a.page.waitForTimeout(500)
  await type(a.page, 'The secret. ')
  await toggle(a.page, false)
  const heard = await waiting
  check('kept out, it doesn’t hear what changed', heard.error && heard.text === REFUSED, heard.text)
  await settled(() => share(a.page), (s) => !s || s.status === 'ended')
  check('it left, and nobody has the document open any more', (await agents(a.page)) === '' && (await share(a.page))?.status !== 'live', JSON.stringify(await share(a.page)))
  check('it can’t come back', (await codex('read_document', { document: doc })).text === REFUSED)
  check('what was typed stays', await a.page.evaluate(() => document.querySelector('.docx-pages').innerText.includes('The secret.')))

  const other = /document: "([^"]+)"/.exec((await codex('open_document', { new: 'docx' })).text)[1]
  const put = await codex('add_picture', { document: other, after: 0, path: file })
  check('nor does its file go in another document for it to see', put.text === REFUSED, put.text)
  await codex('leave_document', { document: other })
  await a.page.evaluate((id) => window.__workspace.useWorkspace.getState().closeTab(id), other)
  await a.page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), doc)
  await a.page.locator('.docx-content-mount').first().waitFor()

  // ── One started at the caret
  await toggle(a.page, true)
  await a.page.keyboard.press('Control+J')
  await askBox(a.page).waitFor()
  await a.page.keyboard.type('Shorten this')
  await a.page.keyboard.press('Enter')
  await a.page.waitForFunction(() => window.__launches.length === 1)
  await toggle(a.page, false)
  await a.page.waitForFunction(() => window.__stops.length === 1)
  check('an agent asked at the caret is stopped', (await a.page.locator('.ask-note').count()) === 0)
  await toggle(a.page, true)

  // ── Shared, with someone who has an agent
  await a.page.getByRole('button', { name: 'Share', exact: true }).click()
  await a.page.getByRole('dialog', { name: 'Share' }).getByRole('button', { name: /Share$/ }).last().click()
  await named(a.page, 'Ada')
  await settled(() => share(a.page), (s) => s?.status === 'live' && s.invite)
  await a.page.keyboard.press('Escape')
  const { invite } = await share(a.page)
  await b.page.getByRole('button', { name: 'Join a shared document…' }).click()
  const dialog = b.page.getByRole('dialog', { name: 'Join a shared document' })
  await dialog.getByLabel('Code or link').fill(invite)
  await dialog.getByRole('button', { name: 'Join' }).click()
  await named(b.page, 'Bo')
  await settled(() => share(b.page), (s) => s?.status === 'live')
  const copy = await active(b.page)
  check('someone else’s agent reads what they joined', !(await claude('read_document', { document: copy })).error)
  await codex('read_document', { document: doc })
  check('so there are two', (await settled(() => agents(a.page), (s) => s.length > 6)).split(',').sort().join() === 'claude,codex', await agents(a.page))
  check('and they can let it in or not', (await itemIn(b.page)) === '{"on":true,"enabled":true}')

  // Each person's choice is for their own, unless it's whose document it is.
  await toggle(b.page, false)
  check('a guest keeps out their own', (await claude('read_document', { document: copy })).text === REFUSED && (await settled(() => agents(a.page), (s) => s === 'codex')) === 'codex')
  await toggle(b.page, true)
  await claude('read_document', { document: copy })

  await toggle(a.page, false)
  const all = async (page) => (await settled(() => agents(page), (s) => s === '')) === ''
  check('the person sharing keeps out everyone’s', (await all(a.page)) && (await all(b.page)))
  check('a guest’s agent isn’t let into their copy either', (await claude('read_document', { document: copy })).text === REFUSED && !(await claude('list_documents')).text.includes(copy))
  check('nor can they let it in', (await itemIn(b.page)) === '{"on":false,"enabled":false}', await itemIn(b.page))
  if (process.env.SHOTS) {
    await b.page.locator('.tab.active').click({ button: 'right' })
    await shot(b.page, join(process.env.SHOTS, 'menu-guest.png'))
    await b.page.keyboard.press('Escape')
  }
  await b.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await b.page.keyboard.press('Control+J')
  await b.page.waitForTimeout(300)
  check('nor ask one at the caret', (await askBox(b.page).count()) === 0)
  check('people stay in', (await share(a.page)).peers.length === 1 && (await share(b.page)).status === 'live')

  // A Writan from before this doesn't know, and its agent asks anyway: with a request, or straight away.
  const url = new URL(invite)
  const answer = await new Promise((resolve, reject) => {
    const old = new WebSocket(`${url.origin}${url.pathname}`)
    old.onopen = () => old.send(JSON.stringify({ t: 'hello', v: 1, token: url.searchParams.get('token'), client: 'old', clientKey: 'old', name: 'Claude', color: '#d97757', agent: 'claude', owner: 'Cy' }))
    old.onmessage = (e) => resolve(JSON.parse(e.data))
    old.onerror = () => reject(new Error('no connection'))
  })
  check('the relay refuses an agent that comes anyway', answer.code === 'no-agents' && !('snapshot' in answer), JSON.stringify(answer).slice(0, 200))
  const session = url.pathname.split('/').pop()
  const asks = (request, agent) => a.page.evaluate((payload) => window.__fake.emit('collab-join-request', payload), { request, session, name: agent ? 'Cy’s Claude' : 'Cy', ...(agent ? { agent } : {}), waiting: true })
  await asks('join-1', 'claude')
  await asks('join-2')
  await a.page.getByRole('alertdialog', { name: 'Cy wants to join' }).waitFor()
  check('one that asks is turned away without a question, and a person isn’t', (await a.page.getByRole('alertdialog').count()) === 1 && (await a.page.evaluate(() => JSON.stringify(window.__approved))) === '[{"request":"join-1","allow":false}]')
  await a.page.getByRole('button', { name: 'Deny' }).click()

  // Let in again, and then kept out as sharing stops: the guest's copy stays as it was, for them to decide.
  await toggle(a.page, true)
  check('let in again, the guest’s agent reads it', (await settled(() => itemIn(b.page), (s) => s.includes('"enabled":true'))) === '{"on":true,"enabled":true}' && !(await claude('read_document', { document: copy })).error)
  await toggle(a.page, false)
  await all(b.page)
  await a.page.evaluate((id) => window.__workspace.useWorkspace.getState().closeTab(id), doc)
  await settled(() => share(b.page), (s) => s?.status !== 'live')
  check('with the document closed there, it’s still out', (await claude('read_document', { document: copy })).text === REFUSED)
  // Sharing goes on, with what was chosen for the file.
  await open(a.page, file)
  await settled(() => share(b.page), (s) => s?.status === 'live', 20_000)
  check('and when it goes on', (await share(b.page)).agents === false && (await claude('read_document', { document: copy })).text === REFUSED && (await codex('read_document', { document: await active(a.page) })).text === REFUSED)

  // The file is something else when it's opened again, and the shared version is offered beside it.
  await toggle(a.page, true)
  await settled(() => share(b.page), (s) => s?.agents === true)
  await a.page.evaluate((id) => window.__workspace.useWorkspace.getState().closeTab(id), await active(a.page))
  await settled(() => share(b.page), (s) => s?.status !== 'live')
  copyFileSync(fileURLToPath(new URL('../samples/S2-docx-css-font-names.docx', import.meta.url)), file)
  await open(a.page, file)
  const offer = a.page.getByRole('button', { name: 'Open Shared Version' })
  await offer.waitFor()
  const changed = await active(a.page)
  await toggle(a.page, false)
  await offer.click()
  await settled(() => active(a.page), (id) => id !== changed, 15_000)
  await settled(() => share(b.page), (s) => s?.status === 'live', 20_000)
  check('kept out of a changed file, they’re out of its shared version too', (await share(b.page)).agents === false && (await codex('read_document', { document: await active(a.page) })).text === REFUSED && (await claude('read_document', { document: copy })).text === REFUSED)
  await a.page.locator('.share-btn').click()
  await a.page.locator('.share-stop').click()
  await settled(() => share(b.page), (s) => s?.status === 'ended', 15_000)
  check('once sharing stops, the guest’s copy is out until they let agents in', (await claude('read_document', { document: copy })).text === REFUSED && (await itemIn(b.page)) === '{"on":false,"enabled":true}')
  await toggle(b.page, true)
  check('which they can', !(await claude('read_document', { document: copy })).error)
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}
a.logs.push(...b.logs)
await b.browser.close()
await done(a.browser, a.logs)
