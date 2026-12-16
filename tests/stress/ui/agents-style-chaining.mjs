// Paragraph styles in an agent's batch: a line without a style follows the line before it,
// so a heading's body lines don't all take the style that follows the paragraph being edited.
//
// Needs the standalone relay running with MCP on:
//   cd desktop/services && cargo run --example collab_relay -- --port 47812 --mcp agents-test-token --bridge agents-test-key
import JSZip from 'jszip'
import { launch, start, check, done } from './harness.mjs'

const MCP = process.env.MCP_URL ?? 'http://127.0.0.1:47812/mcp/agents-test-token'

const a = await launch({
  hosted: false,
  init: () => {
    localStorage.setItem('workspace.agentsBridgeKey', 'agents-test-key')
    localStorage.setItem('workspace.ai', JSON.stringify({ agents: true, token: 'agents-test-token' }))
  },
})
const logs = []
a.page.on('pageerror', (e) => logs.push(`[pageerror a] ${e.message}`))

/** An answer without paragraph ids or authorship marks. */
const plain = (t) => t.replace(/\[(\d+) #[a-z][0-9a-z]{5}(?:-\d+)?\]/g, '[$1]').replace(/ \{by (?:you|[^{}]+, your person)\}/g, '')

async function mcpClient(agent, clientName) {
  let session = null
  let id = 0
  const post = async (body) => {
    const res = await fetch(`${MCP}?agent=${agent}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream', ...(session ? { 'Mcp-Session-Id': session } : {}) },
      body: JSON.stringify(body),
    })
    if (res.headers.get('mcp-session-id')) session = res.headers.get('mcp-session-id')
    return res.status === 202 ? null : res.json()
  }
  await post({ jsonrpc: '2.0', id: ++id, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: clientName, version: '1' } } })
  await post({ jsonrpc: '2.0', method: 'notifications/initialized' })
  return {
    call: async (name, args = {}) => {
      const r = await post({ jsonrpc: '2.0', id: ++id, method: 'tools/call', params: { name, arguments: args } })
      if (r.error) throw new Error(`${name}: ${JSON.stringify(r.error)}`)
      const raw = r.result.content.map((c) => c.text).join('\n')
      return { text: plain(raw), raw, error: !!r.result.isError }
    },
  }
}

try {
  await start(a.page)
  await a.page.getByRole('button', { name: /New document/ }).first().click()
  await a.page.waitForFunction(() => window.__docxEditor && window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId))

  // Make a document whose Heading 1 style has Quote as its next style. Quote's own next is
  // Normal, so a batch must chain through both rather than reuse the edited paragraph's next.
  await a.page.evaluate(() => {
    const e = window.__docxEditor
    const first = JSON.parse(e.doc.paragraphs())[0]
    e.run({ cmd: 'select', anchor: [first.path, 0], focus: [first.path, 0] })
    e.run({ cmd: 'style', id: 'Heading1' })
  })
  const original = await a.page.evaluate(async () => {
    const s = window.__workspace.useWorkspace.getState()
    return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
  })
  const zip = await JSZip.loadAsync(Uint8Array.from(original))
  const styles = await zip.file('word/styles.xml')?.async('string')
  if (!styles) throw new Error('The new document has no styles part.')
  const heading = new RegExp('<w:style\\b[^>]*w:styleId="Heading1"[^>]*>[\\s\\S]*?<\\/w:style>').exec(styles)?.[0]
  if (!heading) throw new Error('The new document has no Heading 1 style.')
  const custom = heading.includes('<w:next')
    ? heading.replace(/<w:next\b[^>]*\/>/, '<w:next w:val="Quote"/>')
    : heading.replace(/(<w:name\b[^>]*\/>)/, '$1<w:next w:val="Quote"/>')
  check('the fixture gives Heading 1 a custom next style', custom !== heading && custom.includes('<w:next w:val="Quote"/>'), custom.slice(0, 300))
  zip.file('word/styles.xml', styles.replace(heading, custom))
  const changed = [...(await zip.generateAsync({ type: 'uint8array' }))]
  const tab = await a.page.evaluate((bytes) => window.__workspace.useWorkspace.getState().openUnsaved(Uint8Array.from(bytes), 'Style chain.docx'), changed)
  check('the fixture opens', !!tab)
  await a.page.waitForFunction((id) => window.__workspace.useWorkspace.getState().activeId === id && window.__docxEditor, tab)
  const codex = await mcpClient('codex', 'codex-mcp-client')
  const documents = await codex.call('list_documents')
  const docId = new RegExp('Style chain\\.docx {2}document: "([^"]+)"').exec(documents.text)?.[1]
  check('the agent sees the fixture', !!docId, documents.text)

  const inserted = await codex.call('insert_paragraphs', {
    document: docId,
    after: 1,
    paragraphs: [{ text: 'Inserted heading', style: 'Heading 1' }, { text: 'Inserted body one' }, { text: 'Inserted body two' }],
  })
  check(
    'insert_paragraphs chains a heading through its next styles',
    /\[2\] \(Heading 1\) Inserted heading/.test(inserted.text) && /\[3\] \(Quote\) Inserted body one/.test(inserted.text) && /\[4\] Inserted body two/.test(inserted.text),
    inserted.text,
  )

  const replaced = await codex.call('replace_paragraphs', {
    document: docId,
    from: 2,
    paragraphs: [{ text: 'Replacement heading', style: 'Heading 1' }, { text: 'Replacement body one' }, { text: 'Replacement body two' }],
  })
  check(
    'replace_paragraphs chains a heading through its next styles',
    /\[2\] \(Heading 1\) Replacement heading/.test(replaced.text) && /\[3\] \(Quote\) Replacement body one/.test(replaced.text) && /\[4\] Replacement body two/.test(replaced.text),
    replaced.text,
  )
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}

a.logs.push(...logs)
await done(a.browser, a.logs)
