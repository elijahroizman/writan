// Ask at the caret with the provider from Settings: select text, press ⌘J (Ctrl+J here), type what you want and press Enter.
// Writan starts the agent (faked here: this script records the launch and then plays the agent,
// speaking MCP to the relay at the address Writan gave it), the agent's caret says it's working
// with a stop button, and the run's end takes the agent out again.
//
// Shares through a relay of its own with MCP on (startRelay in harness.mjs), built first with:
//   cd src-tauri && cargo build -p collab-relay
// SHOTS=dir saves screenshots.
import { launch, start, check, done, shot, startRelay, AGENTS } from './harness.mjs'

const relay = await startRelay(AGENTS)
const shots = process.env.SHOTS

const { browser, page, logs } = await launch({
  tauri: false,
  viewport: { width: 1200, height: 800 },
  init: () => {
    localStorage.setItem('workspace.agentsBridgeKey', 'agents-test-key')
    localStorage.setItem('workspace.ai', JSON.stringify({ agents: true, token: 'agents-test-token' }))
    window.__launches = []
    window.__connected = []
    window.__stops = []
    window.__launchError = null
    const listeners = []
    window.__ended = (payload) => listeners.forEach((f) => f({ payload }))
    // The app's side of asking (src-tauri/src/agent_launch.rs and agents.rs), which provider.ts takes
    // from here in a development build.
    window.__askNative = {
      listen: async (event, f) => event === 'agent-run-ended' && listeners.push(f),
      invoke: async (cmd, args) => {
        if (cmd === 'agents_installed') return { mcp: window.__connected.includes(args.agent), present: args.agent !== 'antigravity' }
        if (cmd === 'agents_install_mcp') return void window.__connected.push(args.agent)
        if (cmd === 'agents_launch') {
          if (window.__launchError) throw window.__launchError
          // Finding the command can take a while (a login shell); the run counts from then on.
          window.__pending = args.run
          if (window.__launchDelay) await new Promise((r) => setTimeout(r, window.__launchDelay))
          window.__pending = null
          // Stopped while its command was being found: it never starts.
          if (window.__stops.includes(args.run)) {
            window.__ended({ run: args.run, code: null, stopped: true, reply: '', error: '' })
            return null
          }
          window.__launches.push(args)
          return null
        }
        if (cmd === 'agents_stop') {
          window.__stops.push(args.run)
          if (window.__pending === args.run) return true
          window.__ended({ run: args.run, code: null, stopped: true, reply: '', error: '' })
          return true
        }
        throw new Error(`unexpected ${cmd}`)
      },
    }
  },
})
await relay.share(page)

/** The agent: an MCP client at `url`, named as its MCP client names itself. */
async function agentAt(url, client = 'claude-code') {
  let session = null
  let id = 0
  const post = async (body) => {
    const res = await fetch(url, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream', ...(session ? { 'Mcp-Session-Id': session } : {}) },
      body: JSON.stringify(body),
    })
    if (res.headers.get('mcp-session-id')) session = res.headers.get('mcp-session-id')
    return res.status === 202 ? null : res.json()
  }
  await post({ jsonrpc: '2.0', id: ++id, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: client, version: '1' } } })
  await post({ jsonrpc: '2.0', method: 'notifications/initialized' })
  return {
    call: async (name, args = {}) => {
      const r = await post({ jsonrpc: '2.0', id: ++id, method: 'tools/call', params: { name, arguments: args } })
      if (r.error) throw new Error(`${name}: ${JSON.stringify(r.error)}`)
      return r.result.content.map((c) => c.text).join('\n')
    },
  }
}

const launches = () => page.evaluate(() => window.__launches)
const peers = () => page.evaluate(() => window.__collab?.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId]?.peers ?? [])
const end = (run, payload) => page.evaluate(([run, p]) => window.__ended({ run, code: 0, stopped: false, reply: '', error: '', ...p }), [run, payload])

try {
  await start(page)
  await page.getByRole('button', { name: /New document/ }).first().click()
  await page.waitForFunction(() => window.__docxEditor)
  await page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await page.keyboard.type('Team offsite plan')
  await page.keyboard.press('Enter')
  await page.keyboard.type('Flights 4,200 euros, hotel 3,100 euros, meals 1,250 euros.')
  await page.keyboard.press('Shift+Home')

  // Esc closes the box and nothing is sent.
  await page.keyboard.press('Control+J')
  const box = page.getByRole('dialog', { name: 'Ask an agent' })
  await box.waitFor()
  check('with no provider chosen it says where to choose one', (await box.innerText()).includes('Choose a provider'))
  await box.getByRole('button', { name: 'Open Settings' }).click()
  const provider = page.locator('.settings-row').getByRole('button', { name: /^(Choose a provider|Provider: )/ })
  const menu = page.getByRole('menu')
  const item = (name) => menu.getByRole('menuitemcheckbox', { name, exact: true })
  await provider.click()
  const offered = (await menu.locator('.menu-item').allTextContents()).join()
  check('Settings offers the installed providers', offered === 'Claude Code,Codex,Grok Build,None', offered)
  if (shots) await shot(page, `${shots}/provider-menu.png`)
  await item('Claude Code').click()
  check('and shows the chosen one', (await provider.innerText()).trim() === 'Claude Code')
  if (shots) await shot(page, `${shots}/provider-settings.png`)
  const choose = async (label) => {
    await page.evaluate(() => window.__ask.settings(true))
    await provider.click()
    await item(label).click()
    await menu.waitFor({ state: 'hidden' })
    await page.evaluate(() => window.__ask.settings(false))
  }
  await page.evaluate(() => window.__ask.settings(false))
  await page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await page.keyboard.press('Control+End')
  await page.keyboard.press('Shift+Home')
  await page.keyboard.press('Control+J')
  await box.waitFor()
  check('then ⌘J opens the box, ready to type in', await box.getByLabel('What should the agent do?').evaluate((el) => el === document.activeElement))
  await page.keyboard.type('Make this a table')
  await page.keyboard.press('Escape')
  await box.waitFor({ state: 'hidden' })
  check('Esc closes it without sending anything', (await launches()).length === 0)
  // The click put the caret at the end: select the last paragraph again.
  await page.keyboard.press('Control+End')
  await page.keyboard.press('Shift+Home')

  await page.keyboard.press('Control+J')
  await box.waitFor()
  await page.keyboard.type('Make this a table with a total row')
  if (shots) await shot(page, `${shots}/ask-box.png`, page.locator('.view[data-active="true"]'))
  await page.keyboard.press('Enter')
  await box.waitFor({ state: 'hidden' })
  await page.waitForFunction(() => window.__launches.length === 1)
  const [l] = await launches()
  const tab = await page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)
  check('Enter starts the chosen provider', l.agent === 'claude', JSON.stringify(l))
  check('at the MCP address, with the run in it', l.url === `${relay.mcp}?agent=claude&ask=${l.run}`, l.url)
  check('the prompt names the document', l.prompt.includes(`document "${tab}"`), l.prompt)
  check('and what was asked', l.prompt.includes('Make this a table with a total row'), l.prompt)
  check('and the selected text, by paragraph', /paragraph 2 \(#[a-z0-9]{6}\), this text:\n“Flights 4,200 euros, hotel 3,100 euros, meals 1,250 euros\.”\.\n/.test(l.prompt), l.prompt)
  const note = page.locator('.ask-note')
  check('a note says it’s starting', (await note.innerText()).includes('Claude is starting'))
  if (shots) await shot(page, `${shots}/ask-starting.png`, page.locator('.view[data-active="true"]'))

  // The agent joins at its address and edits.
  const claude = await agentAt(l.url)
  const read = await claude.call('read_document', { document: tab })
  check('the agent reads the document', read.includes('Flights 4,200'), read)
  await claude.call('format_text', { document: tab, from: 2, bold: true })
  const tag = page.locator('.peer-tag.working')
  await tag.waitFor()
  check('its caret says it’s working', (await tag.innerText()).includes('Claude'))
  await note.waitFor({ state: 'hidden' })
  check('the note goes once the caret shows', true)
  check('the caret has the stop button', (await page.getByRole('button', { name: 'Stop Claude' }).count()) === 1)
  if (shots) await shot(page, `${shots}/ask-working.png`, page.locator('.view[data-active="true"]'))

  // The run ends: the agent leaves, and its reply shows for a moment.
  await end(l.run, { reply: 'Some log line\n\nMade the budget bold.' })
  await tag.waitFor({ state: 'hidden' })
  await page.waitForFunction(() => !(window.__collab?.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId]?.peers ?? []).some((p) => p.agent))
  check('the agent left when its run ended', !(await peers()).some((p) => p.agent))
  check('its reply shows at the selection', (await note.innerText()).includes('Made the budget bold.'))
  if (shots) await shot(page, `${shots}/ask-done.png`, page.locator('.view[data-active="true"]'))
  await page.getByRole('button', { name: 'Close', exact: true }).click()

  // Stop, from the caret.
  await choose('Codex')
  await page.keyboard.press('Control+J')
  await box.waitFor()
  await page.keyboard.type('Translate this into French')
  await page.keyboard.press('Enter')
  await page.waitForFunction(() => window.__launches.length === 2)
  const l2 = (await launches())[1]
  check('another provider starts', l2.agent === 'codex' && l2.url.includes('?agent=codex&ask='), l2.url)
  const codex = await agentAt(l2.url)
  await codex.call('read_document', { document: tab })
  // The note has the same button until the caret shows.
  await page.locator('.peer-tag.working').getByRole('button', { name: 'Stop Codex' }).click()
  await page.waitForFunction(() => window.__stops.length === 1)
  check('Stop stops that run', (await page.evaluate(() => window.__stops[0])) === l2.run)
  await page.waitForFunction(() => !(window.__collab?.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId]?.peers ?? []).some((p) => p.agent))
  check('and the agent leaves', true)
  check('nothing stays on screen', (await page.locator('.ask-note, .peer-tag.working').count()) === 0)

  // Stop pressed while Writan is still finding the command: the run is stopped once it starts.
  await page.evaluate(() => {
    window.__launchError = null
    window.__launchDelay = 1500
  })
  await page.keyboard.press('Control+J')
  await box.waitFor()
  await page.keyboard.type('Shorten this')
  await page.keyboard.press('Enter')
  await page.getByRole('button', { name: 'Stop Codex' }).click()
  await page.waitForFunction(() => window.__pending === null && window.__stops.length === 2)
  await page.waitForTimeout(300)
  check('a run stopped while its command is found never starts', (await launches()).length === 2 && (await page.locator('.ask-note').count()) === 0)
  await page.evaluate(() => (window.__launchDelay = 0))

  // Grok Build, like Antigravity, can't be given an address for one run: Writan sets it up with its
  // address, and it's known as the run's agent when it joins.
  await choose('Grok Build')
  check('choosing a provider that needs it connects it', (await page.evaluate(() => window.__connected.join())) === 'grok')
  for (const [id, product, name, client] of [['grok', 'Grok Build', 'Grok', 'grok-shell-writan']]) {
    const before = (await launches()).length
    await page.keyboard.press('Control+J')
    await box.waitFor()
    await page.keyboard.type('Shorten this')
    await page.keyboard.press('Enter')
    await page.waitForFunction((n) => window.__launches.length === n, before + 1)
    const run = (await launches())[before]
    check(`${product} starts`, run.agent === id, JSON.stringify(run))
    const agent = await agentAt(relay.mcp, client)
    await agent.call('read_document', { document: tab })
    await agent.call('format_text', { document: tab, from: 2, italic: true })
    await tag.waitFor()
    check(`joining the document makes ${name} the run’s agent`, (await tag.innerText()).includes(name))
    await note.waitFor({ state: 'hidden' })
    check('with the stop button on its caret', (await page.getByRole('button', { name: `Stop ${name}` }).count()) === 1)
    await end(run.run, { reply: 'Shortened it.' })
    await tag.waitFor({ state: 'hidden' })
    await page.waitForFunction(() => !(window.__collab?.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId]?.peers ?? []).some((p) => p.agent))
    check('and its run’s end takes it out', !(await peers()).some((p) => p.agent) && (await note.innerText()).includes('Shortened it.'))
    await page.getByRole('button', { name: 'Close', exact: true }).click()
  }

  // Turned off in Settings, Ask stops what's running and ⌘J does nothing. So do agents and the main switch.
  const ai = (what, on) => page.evaluate(([what, on]) => (what === 'on' ? window.__ai.useAi.getState().setOn(on) : window.__ai.useAi.getState().setFeature(what, on)), [what, on])
  const shorten = async () => {
    const before = (await launches()).length
    await page.keyboard.press('Control+J')
    await box.waitFor()
    await page.keyboard.type('Shorten this')
    await page.keyboard.press('Enter')
    await page.waitForFunction((n) => window.__launches.length === n, before + 1)
    return (await launches())[before]
  }
  await choose('Claude Code')
  for (const [what, name] of [['ask', 'Ask at the caret'], ['agents', 'agents'], ['on', 'AI']]) {
    await page.waitForFunction(() => window.__ai.useAgentsStatus.getState().state === 'on')
    const { run } = await shorten()
    await ai(what, false)
    check(`turning ${name} off stops the run`, await page.waitForFunction((r) => window.__stops.includes(r), run).then(() => true, () => false))
    check('and its note goes', (await page.locator('.ask-note').count()) === 0)
    if (what !== 'agents') {
      await page.keyboard.press('Control+J')
      await page.waitForTimeout(300)
      check('⌘J does nothing then', (await box.count()) === 0)
    }
    await ai(what, true)
  }
  await page.waitForFunction(() => window.__ai.useAgentsStatus.getState().state === 'on')
  await end((await shorten()).run, { code: 1, error: 'No login.' })
  await page.getByRole('button', { name: 'Try again' }).waitFor()
  await ai('ask', false)
  check('a failed one’s Try again goes too', (await page.locator('.ask-note').count()) === 0)
  await ai('ask', true)
  await page.waitForFunction(() => window.__ai.useAgentsStatus.getState().state === 'on')

  // Closing the document stops its agent.
  const l4 = await shorten()
  // Closed without asking about saving it.
  await page.evaluate((tab) => {
    const ws = window.__workspace.useWorkspace
    ws.setState((s) => ({ tabs: s.tabs.map((t) => (t.id === tab ? { ...t, dirty: false } : t)) }))
    void ws.getState().closeTab(tab)
  }, tab)
  await page.waitForFunction((tab) => !window.__workspace.useWorkspace.getState().tabs.some((t) => t.id === tab), tab)
  await page.waitForFunction((run) => window.__stops.includes(run), l4.run)
  check('closing the document stops its agent', true)

} catch (err) {
  check('ran to the end', false, String(err?.stack ?? err))
} finally {
  await done(browser, logs)
}
