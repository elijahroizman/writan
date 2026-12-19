// An agent makes many changes in one `batch` call: each runs as its own call would and answers
// the same way, a failing call stops the batch and says what ran, and tools that don't change the
// document are turned away before anything runs. It also times twenty shapes added one call at a
// time against the same twenty in one batch.
//
// Needs the standalone relay running with MCP on, which the browser version shares through:
//   cd src-tauri && cargo run --example collab_relay -- --port 47812 --mcp agents-test-token --bridge agents-test-key
// RELAY=ws://127.0.0.1:port and MCP_URL point elsewhere.
import { check, done, launch, start } from './harness.mjs'

const RELAY = process.env.RELAY ?? 'ws://127.0.0.1:47812'
const MCP = process.env.MCP_URL ?? 'http://127.0.0.1:47812/mcp/agents-test-token'

const { browser, page, logs } = await launch({
  tauri: false,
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
      return { text: r.result.content.filter((c) => c.type === 'text').map((c) => c.text).join('\n'), error: !!r.result.isError }
    },
  }
}

const shapesOn = async (agent, deck, slide) => [...(await agent.call('read_document', { document: deck, slide })).text.matchAll(/shape "(\d+)"/g)].length

try {
  await start(page)
  const agent = await mcpClient()
  check('the instructions mention batch', /one batch call/.test(agent.instructions), agent.instructions)
  const tools = await agent.tools()
  check('batch is listed', tools.some((t) => t.name === 'batch'))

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
  check('a batch runs every call and answers each in order', !built.error && /^1\. add_slide: /m.test(built.text) && new RegExp(`^2\\. add_shape: Added shape "\\d+" on slide ${plan}`, 'm').test(built.text) && /^5\. replace_text: Replaced in 1 shape/m.test(built.text), built.text)
  await page.waitForFunction((n) => window.__slides?.slides.length === n, results)
  check('the person sees the slides the batch added', true)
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
  check('reading can’t go in a batch', reading.error && /Call 2: read_document can’t go in a batch/.test(reading.text), reading.text)
  const unknown = await agent.call('batch', { document: deck, calls: [{ tool: 'add_shape', arguments: { slide: results, kind: 'oval' } }, { tool: 'move_shape', arguments: {} }] })
  check('an old tool name says what replaced it', unknown.error && /Call 2: Writan has no tool move_shape\. Use edit_shape\./.test(unknown.text), unknown.text)
  const other = await agent.call('batch', { document: deck, calls: [{ tool: 'add_shape', arguments: { document: 'elsewhere', slide: results, kind: 'oval' } }] })
  check('a call for another document is turned away', other.error && /Call 1 is for another document/.test(other.text), other.text)
  const nested = await agent.call('batch', { document: deck, calls: [{ tool: 'batch', arguments: { calls: [] } }] })
  check('a batch can’t hold a batch', nested.error && /batch can’t go in a batch/.test(nested.text), nested.text)
  check('nothing ran from the batches turned away', (await shapesOn(agent, deck, results)) === before + 1)
  const wrongKind = await agent.call('batch', { document: deck, calls: [{ tool: 'insert_paragraphs', arguments: { after: 0, text: 'Hi' } }] })
  check('a Word tool in a deck fails as it would alone', wrongKind.error && /1\. insert_paragraphs failed: insert_paragraphs is for Word documents/.test(wrongKind.text), wrongKind.text)
  const empty = await agent.call('batch', { document: deck, calls: [] })
  check('an empty batch asks for calls', empty.error && /Give calls/.test(empty.text), empty.text)

  // Twenty shapes one call at a time, then twenty in one batch.
  const shape = (n) => ({ slide: results, kind: 'rectangle', x: 40 + (n % 10) * 120, y: 420 + Math.floor(n / 10) * 120, width: 100, height: 100 })
  let t = performance.now()
  for (let n = 0; n < 20; n++) await agent.call('add_shape', { document: deck, ...shape(n) })
  const oneByOne = performance.now() - t
  t = performance.now()
  const many = await agent.call('batch', { document: deck, calls: Array.from({ length: 20 }, (_, n) => ({ tool: 'add_shape', arguments: shape(n) })) })
  const batched = performance.now() - t
  check('twenty shapes in one batch', !many.error && /^20\. add_shape: Added shape/m.test(many.text), many.text.slice(0, 400))
  console.log(`20 add_shape calls: ${Math.round(oneByOne)} ms one at a time, ${Math.round(batched)} ms in one batch`)
} finally {
  await done(browser, logs)
}
