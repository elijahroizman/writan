// An agent checks its own work: check_document lists the same problems as the sidebar's Check
// block, fix_problem fixes them, and view_document shows the slide.
//
// Needs the standalone relay running with MCP on, which the browser version shares through:
//   cd desktop/services && cargo run --example collab_relay -- --port 47812 --mcp agents-test-token --bridge agents-test-key
// RELAY=ws://127.0.0.1:port and MCP_URL point elsewhere.
import { check, done, launch, start } from './harness.mjs'

const RELAY = process.env.RELAY ?? 'ws://127.0.0.1:47812'
const MCP = process.env.MCP_URL ?? 'http://127.0.0.1:47812/mcp/agents-test-token'

const { browser, page, logs } = await launch({
  hosted: false,
  init: () => {
    localStorage.setItem('workspace.agentsBridgeKey', 'agents-test-key')
    localStorage.setItem('workspace.ai', JSON.stringify({ agents: true, token: 'agents-test-token' }))
  },
})
await page.addInitScript((relay) => localStorage.setItem('workspace.collabRelay', relay), RELAY)

async function mcpClient() {
  let session = null
  let id = 0
  const post = async (body) => {
    const res = await fetch(MCP, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream', ...(session ? { 'Mcp-Session-Id': session } : {}) },
      body: JSON.stringify(body),
    })
    if (res.headers.get('mcp-session-id')) session = res.headers.get('mcp-session-id')
    return res.status === 202 ? null : res.json()
  }
  const init = await post({ jsonrpc: '2.0', id: ++id, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'claude-code', version: '1' } } })
  await post({ jsonrpc: '2.0', method: 'notifications/initialized' })
  return {
    instructions: init.result.instructions,
    tools: async () => (await post({ jsonrpc: '2.0', id: ++id, method: 'tools/list' })).result.tools,
    call: async (name, args = {}) => {
      const r = await post({ jsonrpc: '2.0', id: ++id, method: 'tools/call', params: { name, arguments: args } })
      if (r.error) throw new Error(`${name}: ${JSON.stringify(r.error)}`)
      return { text: r.result.content.filter((c) => c.type === 'text').map((c) => c.text).join('\n'), images: r.result.content.filter((c) => c.type === 'image'), error: !!r.result.isError }
    },
  }
}

try {
  await start(page)
  const agent = await mcpClient()
  check('the instructions tell agents to look and to check before they finish', /view_document/.test(agent.instructions) && /Before you finish, run check_document/.test(agent.instructions), agent.instructions)
  const tools = await agent.tools()
  const checkTool = tools.find((t) => t.name === 'check_document')
  check('check_document and fix_problem are listed', !!checkTool && tools.some((t) => t.name === 'fix_problem'))
  check('check_document says to run it before finishing', /Run it before you finish/.test(checkTool?.description ?? ''))

  await page.getByRole('button', { name: /New presentation/ }).first().click()
  await page.waitForFunction(() => window.__slides?.slides.length >= 1)
  const list = await agent.call('list_documents')
  const deck = /document: "([^"]+)"/.exec(list.text)?.[1]
  check('the agent finds the new deck', !!deck, list.text)

  // Too much text for its box, dark gray on near-black.
  const added = await agent.call('add_shape', {
    document: deck,
    slide: 1,
    kind: 'rectangle',
    x: 100,
    y: 420,
    width: 500,
    height: 90,
    fill: '#1E1E1E',
    color: '#333333',
    size: 20,
    text: 'First point\nSecond point\nThird point\nFourth point\nFifth point',
  })
  const id = /shape "(\d+)"/.exec(added.text)?.[1]
  check('the agent adds a shape', !added.error && !!id, added.text)

  const found = await agent.call('check_document', { document: deck })
  check('check_document finds the overflowing text', new RegExp(`overflow:1:${id} \\(Slide 1\\): The text in .* runs \\d+ px past the bottom`).test(found.text), found.text)
  check('check_document finds the hard-to-read text', new RegExp(`contrast:1:${id} `).test(found.text), found.text)

  // The sidebar lists the same problems.
  await page.locator('.view[data-active=true] section').filter({ has: page.locator('.section-title', { hasText: /^Check$/ }) }).getByRole('button', { name: 'Check layout' }).click()
  const sidebar = await page.locator('.view[data-active=true] .check-item').allInnerTexts()
  const ids = [...found.text.matchAll(/^- ([\w-]+:[^ ]+) \(/gm)].map((m) => m[1])
  check('the sidebar lists the same problems', sidebar.length === ids.length, `${sidebar.length} in the sidebar, ${ids.length} from the agent`)

  const fixed = await agent.call('fix_problem', { document: deck, problem: 'all' })
  check('fix_problem fixes them all', !fixed.error && /Fixed 2 problems/.test(fixed.text) && /Now: no layout problems/.test(fixed.text), fixed.text)
  await page.waitForFunction(() => document.querySelectorAll('.view[data-active=true] .check-item').length === 0)
  check('the sidebar follows the agent’s fixes', true)

  const missing = await agent.call('fix_problem', { document: deck, problem: `overflow:1:${id}` })
  check('fixing a problem that’s gone says so', missing.error && /There’s no problem/.test(missing.text), missing.text)

  const view = await agent.call('view_document', { document: deck, slide: 1 })
  check('view_document shows the slide as a picture', view.images.length === 1 && /Slide 1/.test(view.text), view.text)
} finally {
  await done(browser, logs)
}
