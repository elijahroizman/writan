// An agent checks its own work: check_document lists the same problems as the sidebar's Check
// block, fix_problem fixes them, and view_document shows the slide.
//
// Shares through a relay of its own with MCP on (startRelay in harness.mjs), built first with:
//   cd src-tauri && cargo build -p collab-relay
import { readFileSync } from 'node:fs'
import { check, done, launch, settled, start, startRelay, AGENTS } from './harness.mjs'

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
      return { text: r.result.content.filter((c) => c.type === 'text').map((c) => c.text).join('\n'), images: r.result.content.filter((c) => c.type === 'image'), error: !!r.result.isError }
    },
  }
}

try {
  await start(page)
  const agent = await mcpClient()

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

  // The sidebar lists the same problems, once the person's copy has the shape too.
  await page.waitForFunction((id) => JSON.parse(window.__slides.doc.elements(0)).some((el) => el.id === id), id)
  await page.locator('.view[data-active=true] section').filter({ has: page.locator('.section-title', { hasText: /^Check$/ }) }).getByRole('button', { name: 'Check layout' }).click()
  const ids = [...found.text.matchAll(/^- ([\w-]+:[^ ]+) \(/gm)].map((m) => m[1])
  const sidebar = await settled(() => page.locator('.view[data-active=true] .check-item').allInnerTexts(), (items) => items.length === ids.length)
  check('the sidebar lists the same problems', sidebar.length === ids.length, `${sidebar.length} in the sidebar, ${ids.length} from the agent`)

  const fixed = await agent.call('fix_problem', { document: deck, problem: 'all' })
  check('fix_problem fixes them all', !fixed.error && /Fixed 2 problems/.test(fixed.text) && /Now: no layout problems/.test(fixed.text), fixed.text)
  await page.waitForFunction(() => document.querySelectorAll('.view[data-active=true] .check-item').length === 0)

  const view = await agent.call('view_document', { document: deck, slide: 1 })
  check('view_document shows the slide as a picture', view.images.length === 1 && /Slide 1/.test(view.text), view.text)

  // A workbook with conditional formatting in pieces.
  const bytes = [...readFileSync(new URL('../samples/L1-layout-check.xlsx', import.meta.url))]
  await page.evaluate((b) => void window.__workspace.useWorkspace.getState().openUnsaved(new Uint8Array(b), 'L1-layout-check.xlsx'), bytes)
  await page.waitForFunction(() => window.__sheets?.sheets.length === 2)
  const book = /L1-layout-check[^\n]*document: "([^"]+)"/.exec((await agent.call('list_documents')).text)?.[1]
  const pieces = await agent.call('check_document', { document: book })
  check('check_document finds rules in pieces', (pieces.text.match(/^- split-rule:2:m\d+ \(Stock!A2\): .* is split into 3 rules/gm) ?? []).length === 2, pieces.text)
  const joined = await agent.call('fix_problem', { document: book, problem: /split-rule:2:m\d+/.exec(pieces.text)?.[0] })
  check('fix_problem joins one', !joined.error && /Fixed 1 problem/.test(joined.text), joined.text)
  const rules = await settled(() => page.evaluate(() => window.__sheets.rulesOf(1).length), (n) => n === 4)
  check('and the person’s copy has it', rules === 4, String(rules))
} finally {
  await done(browser, logs)
}
