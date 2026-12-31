// Ask at the caret with the model from Settings: select text, press ⌘J (Ctrl+J here), type what you want and press Enter.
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
    const model = (id, name, efforts, effort = null) => ({ id, name, family: id.replace(/-[\d.]+/, ''), efforts, effort })
    window.__models = {
      claude: [model('opus', 'Opus 5.6', ['low', 'medium', 'high']), model('haiku', 'Haiku 5.5', ['low', 'medium'])],
      codex: [model('gpt-6.2-sol', 'GPT-6.2 Sol', ['low', 'high'], 'low')],
      grok: [model('grok-4.7', 'Grok 4.7', [])],
    }
    window.__launchError = null
    const listeners = []
    window.__ended = (payload) => listeners.forEach((f) => f({ payload }))
    // The app's side of asking (src-tauri/src/agent_launch.rs and agents.rs), which model.ts takes
    // from here in a development build.
    window.__askNative = {
      listen: async (event, f) => event === 'agent-run-ended' && listeners.push(f),
      invoke: async (cmd, args) => {
        if (cmd === 'agents_installed') return { mcp: window.__connected.includes(args.agent), present: args.agent !== 'antigravity' }
        if (cmd === 'agents_install_mcp') return void window.__connected.push(args.agent)
        if (cmd === 'agents_models') return window.__models[args.agent]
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
  check('with no model chosen it says where to choose one', (await box.innerText()).includes('Choose a model'))
  await box.getByRole('button', { name: 'Open Settings' }).click()
  const row = (label) => page.locator('.settings-row', { hasText: label }).locator('select')
  await row('Provider').waitFor()
  await page.waitForFunction(() => document.querySelectorAll('.settings-row select')[0]?.options.length > 1)
  const labels = (label) => row(label).locator('option').allTextContents().then((t) => t.join())
  check('Settings offers only the installed providers', (await labels('Provider')) === 'None,Claude Code,Codex,Grok Build', await labels('Provider'))
  await row('Provider').selectOption({ label: 'Claude Code' })
  await row('Thinking').waitFor()
  check('and the models the provider lists', (await labels('Model')) === 'Opus 5.6,Haiku 5.5', await labels('Model'))
  await row('Thinking').selectOption({ label: 'Low' })
  await row('Model').selectOption({ label: 'Haiku 5.5' })
  check('with how hard it thinks', (await labels('Thinking')) === 'Low,Medium' && (await row('Thinking').inputValue()) === 'low')
  if (shots) await shot(page, `${shots}/model-settings.png`)
  const choose = async (label) => {
    await page.evaluate(() => window.__ask.settings(true))
    await row('Provider').selectOption({ label })
    await row('Model').waitFor()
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
  check('Enter starts the chosen model', l.agent === 'claude' && l.pick.model === 'haiku' && l.pick.effort === 'low', JSON.stringify(l))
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

  // Closing the document stops its agent.
  await page.keyboard.press('Control+J')
  await box.waitFor()
  await page.keyboard.type('Shorten this')
  await page.keyboard.press('Enter')
  await page.waitForFunction(() => window.__launches.length === 4)
  const l4 = (await launches())[3]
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
