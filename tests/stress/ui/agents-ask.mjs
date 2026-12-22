// Ask at the caret: select text, press ⌘J (Ctrl+J here), type what you want and press Enter.
// Writan starts the agent (faked here: this script records the launch and then plays the agent,
// speaking MCP to the relay at the address Writan gave it), the agent's caret says it's working
// with a stop button, and the run's end takes the agent out again.
//
// Runs on a development build (npm run dev), in the browser version, which shares through the
// standalone relay running with MCP on:
//   cd src-tauri && cargo run --example collab_relay -- --port 47812 --mcp agents-test-token --bridge agents-test-key
// MCP_PORT points elsewhere. SHOTS=dir saves screenshots.
import { launch, start, check, done, shot } from './harness.mjs'

const PORT = Number(process.env.MCP_PORT ?? 47812)
const shots = process.env.SHOTS

const { browser, page, logs } = await launch({
  tauri: false,
  viewport: { width: 1200, height: 800 },
  init: () => {
    localStorage.setItem('workspace.agentsBridgeKey', 'agents-test-key')
    localStorage.setItem('workspace.ai', JSON.stringify({ agents: true, token: 'agents-test-token' }))
    window.__launches = []
    window.__stops = []
    window.__launchError = null
    const listeners = []
    window.__ended = (payload) => listeners.forEach((f) => f({ payload }))
    // The app's side of asking (src-tauri/src/agent_launch.rs and agents.rs), which ask.ts takes
    // from here in a development build.
    window.__askNative = {
      listen: async (event, f) => event === 'agent-run-ended' && listeners.push(f),
      invoke: async (cmd, args) => {
        if (cmd === 'agents_installed') return { mcp: ['claude', 'codex', 'grok', 'hermes', 'pi'].includes(args.agent), skill: true, present: true }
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
await page.addInitScript((relay) => localStorage.setItem('workspace.collabRelay', relay), `ws://127.0.0.1:${PORT}`)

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
  check('⌘J opens the box', await box.isVisible())
  await box.getByRole('radio', { name: 'Codex' }).waitFor()
  const offered = await box.getByRole('radio').evaluateAll((r) => r.map((x) => x.getAttribute('aria-label')))
  check('it offers only the connected agents', offered.join() === 'Claude Code,Codex,Grok Build,Hermes Agent,Pi', offered.join())
  const room = await box.locator('.ask-input').evaluate((el) => el.getBoundingClientRect().width)
  check('with five logos, the text still has room', room >= 240, String(room))
  await page.keyboard.type('Make this a table')
  await page.keyboard.press('Escape')
  await box.waitFor({ state: 'hidden' })
  check('Esc closes it without sending anything', (await launches()).length === 0)
  await page.keyboard.press('Control+J')
  await box.waitFor()
  await page.locator('.docx-content-mount').click({ position: { x: 200, y: 400 } })
  await box.waitFor({ state: 'hidden' })
  check('so does a click elsewhere', (await launches()).length === 0)
  // The click put the caret at the end: select the last paragraph again.
  await page.keyboard.press('Control+End')
  await page.keyboard.press('Shift+Home')

  await page.keyboard.press('Control+J')
  await box.waitFor()
  check('the box starts with the first connected agent', (await box.getByRole('radio', { name: 'Claude Code' }).getAttribute('aria-checked')) === 'true')
  await page.keyboard.type('Make this a table with a total row')
  if (shots) await shot(page, `${shots}/ask-box.png`, page.locator('.view[data-active="true"]'))
  await page.keyboard.press('Enter')
  await box.waitFor({ state: 'hidden' })
  await page.waitForFunction(() => window.__launches.length === 1)
  const [l] = await launches()
  const tab = await page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)
  check('Enter starts Claude Code', l.agent === 'claude', JSON.stringify(l))
  check('at the MCP address, with the run in it', l.url === `http://127.0.0.1:${PORT}/mcp/agents-test-token?agent=claude&ask=${l.run}`, l.url)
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
  await page.keyboard.press('Control+J')
  await box.waitFor()
  await box.getByRole('radio', { name: 'Codex' }).click()
  await page.keyboard.type('Translate this into French')
  await page.keyboard.press('Enter')
  await page.waitForFunction(() => window.__launches.length === 2)
  const l2 = (await launches())[1]
  check('the picked agent starts', l2.agent === 'codex' && l2.url.includes('?agent=codex&ask='), l2.url)
  const codex = await agentAt(l2.url)
  await codex.call('read_document', { document: tab })
  await page.getByRole('button', { name: 'Stop Codex' }).click()
  await page.waitForFunction(() => window.__stops.length === 1)
  check('Stop stops that run', (await page.evaluate(() => window.__stops[0])) === l2.run)
  await page.waitForFunction(() => !(window.__collab?.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId]?.peers ?? []).some((p) => p.agent))
  check('and the agent leaves', true)
  check('nothing stays on screen', (await page.locator('.ask-note, .peer-tag.working').count()) === 0)

  // The box remembers the agent picked last.
  await page.keyboard.press('Control+J')
  await box.waitFor()
  check('the box starts with the agent picked last', (await box.getByRole('radio', { name: 'Codex' }).getAttribute('aria-checked')) === 'true')

  // A run that can't start says why.
  await page.evaluate(() => (window.__launchError = 'Couldn’t find the codex command. Is it installed?'))
  await page.keyboard.type('Shorten this')
  await page.keyboard.press('Enter')
  await page.locator('.ask-note.failed').waitFor()
  check('a launch that fails says why', (await page.locator('.ask-note.failed').innerText()).includes('Couldn’t find the codex command'))
  if (shots) await shot(page, `${shots}/ask-failed.png`, page.locator('.view[data-active="true"]'))
  await page.getByRole('button', { name: 'Try again' }).click()
  await box.waitFor()
  const field = box.getByRole('textbox', { name: 'What should the agent do?' })
  check('Try again opens the box with what was asked', (await field.inputValue()) === 'Shorten this' && (await box.getByRole('radio', { name: 'Codex' }).getAttribute('aria-checked')) === 'true')
  check('and the note goes', (await page.locator('.ask-note').count()) === 0)
  await page.keyboard.press('Enter')
  await page.locator('.ask-note.failed').waitFor()
  await page.keyboard.press('Control+J')
  await box.waitFor()
  check('so does Ctrl+J after a failure', (await field.inputValue()) === 'Shorten this')
  await page.keyboard.press('Escape')
  await page.keyboard.press('Control+J')
  await box.waitFor()
  check('a box closed without sending starts empty again', (await field.inputValue()) === '')
  await page.keyboard.press('Escape')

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

  // Grok Build, Hermes Agent and Pi, like Antigravity, can't be given an address for one run:
  // each comes at the address it was set up with, under its own MCP client name, and is known as
  // the run's agent when it joins.
  for (const [id, product, name, client] of [['pi', 'Pi', 'Pi', 'pi'], ['grok', 'Grok Build', 'Grok', 'grok-shell-writan'], ['hermes', 'Hermes Agent', 'Hermes', 'hermes-agent']]) {
    const before = (await launches()).length
    await page.keyboard.press('Control+J')
    await box.waitFor()
    await box.getByRole('radio', { name: product }).click()
    await page.keyboard.type('Shorten this')
    await page.keyboard.press('Enter')
    await page.waitForFunction((n) => window.__launches.length === n, before + 1)
    const run = (await launches())[before]
    check(`${product} starts`, run.agent === id, JSON.stringify(run))
    const agent = await agentAt(`http://127.0.0.1:${PORT}/mcp/agents-test-token`, client)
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
  await page.waitForFunction(() => window.__launches.length === 6)
  const l4 = (await launches())[5]
  // Closed without asking about saving it.
  await page.evaluate((tab) => {
    const ws = window.__workspace.useWorkspace
    ws.setState((s) => ({ tabs: s.tabs.map((t) => (t.id === tab ? { ...t, dirty: false } : t)) }))
    void ws.getState().closeTab(tab)
  }, tab)
  await page.waitForFunction((tab) => !window.__workspace.useWorkspace.getState().tabs.some((t) => t.id === tab), tab)
  await page.waitForFunction((run) => window.__stops.includes(run), l4.run)
  check('closing the document stops its agent', true)

  // In a presentation, the words picked inside a shape go with the slide and shape.
  await page.getByRole('button', { name: /New presentation/ }).first().click()
  await page.locator('.sc-slide').first().waitFor()
  // The new presentation's title, a little left of the middle of the slide.
  const slide = await page.locator('.sc-slide').first().boundingBox()
  await page.mouse.dblclick(slide.x + slide.width * 0.28, slide.y + slide.height * 0.4)
  await page.keyboard.press('Control+A')
  await page.keyboard.press('Control+J')
  await box.waitFor()
  await page.keyboard.type('Make it shorter')
  await page.keyboard.press('Enter')
  await page.waitForFunction(() => window.__launches.length === 7)
  const l5 = (await launches())[6]
  check('the prompt has the words picked in the shape', /slide 1, shape "[^"]+" “[^”]+”, typing, this text:\n“Presentation title”/.test(l5.prompt), l5.prompt)
} catch (err) {
  check('ran to the end', false, String(err?.stack ?? err))
} finally {
  await done(browser, logs)
}
