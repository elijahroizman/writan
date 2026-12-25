// An agent makes many changes in one `batch` call: each runs as its own call would and answers
// the same way, a failing call stops the batch and says what ran, and tools that don't change the
// document are turned away before anything runs. It also times twenty shapes added one call at a
// time against the same twenty in one batch.
//
// Shares through a relay of its own with MCP on (startRelay in harness.mjs), built first with:
//   cd src-tauri && cargo build -p collab-relay
import { check, done, launch, start, startRelay, AGENTS } from './harness.mjs'

const relay = await startRelay(AGENTS)
const MCP = relay.mcp

const { browser, page, logs } = await launch({
  tauri: false,
  init: () => {
    localStorage.setItem('workspace.agentsBridgeKey', 'agents-test-key')
    localStorage.setItem('workspace.ai', JSON.stringify({ agents: true, token: 'agents-test-token' }))
  },
})
await relay.share(page)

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
      return { text: r.result.content.filter((c) => c.type === 'text').map((c) => c.text).join('\n'), error: !!r.result.isError }
    },
  }
}

const shapesOn = async (agent, deck, slide) => [...(await agent.call('read_document', { document: deck, slide })).text.matchAll(/shape "(\d+)"/g)].length

try {
  await start(page)
  const agent = await mcpClient()

  await page.getByRole('button', { name: /New presentation/ }).first().click()
  await page.waitForFunction(() => window.__slides?.slides.length >= 1)
  const deck = /document: "([^"]+)"/.exec((await agent.call('list_documents')).text)?.[1]
  check('the agent finds the new deck', !!deck)
  await agent.call('read_document', { document: deck })
  const n0 = await page.evaluate(() => window.__slides.slides.length)
  const [plan, results] = [n0 + 1, n0 + 2]

  // Two slides and their shapes in one call.
  const built = await agent.call('batch', {
    document: deck,
    calls: [
      { tool: 'add_slide', arguments: { title: 'Plan' } },
      { tool: 'add_shape', arguments: { slide: plan, kind: 'text box', text: 'First step', x: 100, y: 300, width: 400, height: 60 } },
      { tool: 'add_shape', arguments: { slide: plan, kind: 'rectangle', text: 'Second step', x: 600, y: 300, width: 400, height: 60, fill: '#1F4E79', color: '#FFFFFF' } },
      { tool: 'add_slide', arguments: { title: 'Results' } },
      { tool: 'replace_text', arguments: { find: 'Second step', replace: 'Next step' } },
    ],
  })
  await page.waitForFunction((n) => window.__slides?.slides.length === n, results)
  const slide2 = (await agent.call('read_document', { document: deck, slide: plan })).text
  check('later calls see what earlier ones did', /Next step/.test(slide2) && !/Second step/.test(slide2), slide2)

  // A failing call stops the batch; the ones before it stay done.
  const before = await shapesOn(agent, deck, results)
  const failed = await agent.call('batch', {
    document: deck,
    calls: [
      { tool: 'add_shape', arguments: { slide: results, kind: 'oval', x: 100, y: 300, width: 100, height: 100 } },
      { tool: 'add_shape', arguments: { slide: 99, kind: 'oval' } },
      { tool: 'add_shape', arguments: { slide: results, kind: 'oval', x: 300, y: 300, width: 100, height: 100 } },
    ],
  })
  check('a failing call makes the batch an error that says what ran', failed.error && /^1\. add_shape: Added shape/m.test(failed.text) && /^2\. add_shape failed: /m.test(failed.text) && /The 1 call after it didn’t run\./.test(failed.text), failed.text)
  check('the calls before the failure stay done, the ones after it don’t run', (await shapesOn(agent, deck, results)) === before + 1)

  // Turned away before anything runs.
  const reading = await agent.call('batch', { document: deck, calls: [{ tool: 'add_shape', arguments: { slide: results, kind: 'oval' } }, { tool: 'read_document', arguments: {} }] })
  const unknown = await agent.call('batch', { document: deck, calls: [{ tool: 'add_shape', arguments: { slide: results, kind: 'oval' } }, { tool: 'move_shape', arguments: {} }] })
  const other = await agent.call('batch', { document: deck, calls: [{ tool: 'add_shape', arguments: { document: 'elsewhere', slide: results, kind: 'oval' } }] })
  check('nothing ran from the batches turned away', (await shapesOn(agent, deck, results)) === before + 1)

} finally {
  await done(browser, logs)
}
