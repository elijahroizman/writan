// An agent rewrites a paragraph that has bold text, a footnote, a link and a cross-reference: only
// the words that differ change. With tracking on, those are the tracked changes. What can't be kept
// is refused, and one undo takes a rewrite back.
//
// Shares through a relay of its own with MCP on (startRelay in harness.mjs), built first with:
//   cd src-tauri && cargo build -p collab-relay
import JSZip from 'jszip'
import { launch, start, check, done, settled, startRelay, AGENTS } from './harness.mjs'

const relay = await startRelay(AGENTS)

const a = await launch({
  tauri: false,
  init: () => {
    localStorage.setItem('workspace.agentsBridgeKey', 'agents-test-key')
    localStorage.setItem('workspace.ai', JSON.stringify({ agents: true, token: 'agents-test-token' }))
  },
})
await relay.share(a.page)
a.page.on('pageerror', (e) => a.logs.push(`[pageerror a] ${e.message}`))

async function mcpClient(agent, clientName) {
  let session = null
  let id = 0
  const post = async (body) => {
    const res = await fetch(`${relay.mcp}?agent=${agent}`, {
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
      return { text: r.result.content.map((c) => c.text).join('\n'), error: !!r.result.isError }
    },
  }
}

const W = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"'
const OFFICE = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
const t = (text, look = '') => `<w:r>${look && `<w:rPr>${look}</w:rPr>`}<w:t xml:space="preserve">${text}</w:t></w:r>`
const mark = (kind) => `<w:r><w:fldChar w:fldCharType="${kind}"/></w:r>`
const TERMS = [
  t('The '),
  t('total cost', '<w:b/>'),
  t(' is due within 30 days'),
  '<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="2"/></w:r>',
  t(' of '),
  `<w:hyperlink r:id="rLink">${t('signing', '<w:u w:val="single"/>')}</w:hyperlink>`,
  t(', as section '),
  `${mark('begin')}<w:r><w:instrText xml:space="preserve"> REF _Ref1 \\r \\h </w:instrText></w:r>${mark('separate')}${t('4.2')}${mark('end')}`,
  t(' says, on delivery.'),
].join('')
const NOTE = `<w:footnote w:type="separator" w:id="0"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="1"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote><w:footnote w:id="2"><w:p><w:r><w:footnoteRef/></w:r>${t(' Working days.')}</w:p></w:footnote>`

/** A Word file with the paragraph to rewrite. */
async function contract() {
  const zip = new JSZip()
  const main = 'application/vnd.openxmlformats-officedocument.wordprocessingml'
  zip.file('[Content_Types].xml', `<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="${main}.document.main+xml"/><Override PartName="/word/footnotes.xml" ContentType="${main}.footnotes+xml"/></Types>`)
  zip.file('_rels/.rels', `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="${OFFICE}/officeDocument" Target="word/document.xml"/></Relationships>`)
  zip.file('word/_rels/document.xml.rels', `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rNotes" Type="${OFFICE}/footnotes" Target="footnotes.xml"/><Relationship Id="rLink" Type="${OFFICE}/hyperlink" Target="https://example.com/sign" TargetMode="External"/></Relationships>`)
  zip.file('word/document.xml', `<w:document ${W}><w:body><w:p>${t('Terms')}</w:p><w:p>${TERMS}</w:p><w:p>${t('The end.')}</w:p><w:sectPr/></w:body></w:document>`)
  zip.file('word/footnotes.xml', `<w:footnotes ${W}>${NOTE}</w:footnotes>`)
  return [...(await zip.generateAsync({ type: 'uint8array' }))]
}

/** The document as it would be saved: its second paragraph's markup. */
async function saved() {
  const bytes = await a.page.evaluate(async () => {
    const s = window.__workspace.useWorkspace.getState()
    return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
  })
  const xml = await (await JSZip.loadAsync(Uint8Array.from(bytes))).file('word/document.xml').async('string')
  // (A change that came from another copy can say the namespace again.)
  return xml.match(/<w:p[ >][\s\S]*?<\/w:p>/g)[1].replace(/ xmlns:w="[^"]*"/g, '')
}
const KEPT = {
  'bold text': /<w:b\/>[^§]*?<w:t[^>]*>total cost<\/w:t>/,
  'the footnote': /<w:footnoteReference[^>]*w:id="\d+"/,
  'the link': /<w:hyperlink[^>]*>[\s\S]*?signing[\s\S]*?<\/w:hyperlink>/,
  'the cross-reference': /<w:instrText[^>]*> REF _Ref1/,
}
const words = (xml, tag) => [...xml.matchAll(new RegExp(`<w:${tag} [^>]*>([\\s\\S]*?)</w:${tag}>`, 'g'))].map((m) => [...m[1].matchAll(/<w:(?:t|delText)[ >][^<]*|<w:(?:t|delText)>[^<]*/g)].map((x) => x[0].replace(/^<[^>]*>/, '')).join(''))

const NEW = 'The total cost is due within 45 days[footnote 1] of signing, as section 4.2 says, after delivery.'

try {
  await start(a.page)
  for (const tracking of [false, true]) {
    const name = tracking ? 'Tracked.docx' : 'Contract.docx'
    const tab = await a.page.evaluate(([bytes, name]) => window.__workspace.useWorkspace.getState().openUnsaved(Uint8Array.from(bytes), name), [await contract(), name])
    await a.page.waitForFunction((id) => window.__workspace.useWorkspace.getState().activeId === id && window.__docxEditor, tab)
    if (tracking) await a.page.evaluate(() => window.__docxEditor.setTracking(true, 'Ada'))
    const agent = await mcpClient('codex', 'codex-mcp-client')
    const list = await agent.call('list_documents')
    const document = new RegExp(`${name.replace('.', '\\.')} {2}document: "([^"]+)"`).exec(list.text)?.[1]
    const read = await agent.call('read_document', { document })
    check(`${name}: the agent reads the paragraph with its footnote`, read.text.includes('within 30 days[footnote 1] of signing, as section 4.2 says'), read.text)
    const before = await saved()

    const answer = await agent.call('replace_paragraphs', { document, from: 2, text: NEW })
    check(`${name}: the rewrite is done`, !answer.error && answer.text.startsWith('Replaced.'), answer.text)
    check(`${name}: the answer says what the paragraph is now`, answer.text.includes('within 45 days[footnote 1] of signing, as section 4.2 says, after delivery.'), answer.text)
    await a.page.waitForFunction(() => window.__docxEditor.doc.paragraphs().includes('after'))
    const xml = await saved()
    for (const [what, is] of Object.entries(KEPT)) check(`${name}: ${what} is kept`, is.test(xml), xml)
    if (tracking) {
      check('only the words that differ are tracked', JSON.stringify([words(xml, 'del'), words(xml, 'ins')]) === JSON.stringify([['30', 'on'], ['45', 'after']]), JSON.stringify([words(xml, 'del'), words(xml, 'ins')]))
    }

    // Changing what a cross-reference says would leave plain text in its place.
    const field = await agent.call('replace_paragraphs', { document, from: 2, text: NEW.replace('4.2', '5') })
    check(`${name}: changing a field’s words is refused, and says why`, field.error && field.text.includes('“4.2”'), field.text)
    check(`${name}: and changes nothing`, (await saved()) === xml)

    // Leaving the footnote out of a text that changes keeps it, and says how to take it out.
    const bare = NEW.replace('[footnote 1]', '')
    const kept = await agent.call('replace_paragraphs', { document, from: 2, text: bare.replace('signing,', 'signing it,') })
    check(`${name}: a footnote that’s left out stays, and the answer says so`, !kept.error && kept.text.includes('Kept [footnote 1]') && kept.text.includes('45 days[footnote 1] of signing it,'), kept.text)
    const out = await agent.call('replace_paragraphs', { document, from: 2, text: bare.replace('signing,', 'signing it,') })
    check(`${name}: leaving out only that takes it out`, !out.error && out.text.includes('Took out [footnote 1].') && out.text.includes('45 days of signing it,'), out.text)
    for (let i = 0; i < 2; i++) await agent.call('undo', { document })
    check(`${name}: and undo brings it back`, await settled(saved, (now) => now === xml), await saved())

    const undone = await agent.call('undo', { document })
    check(`${name}: one undo takes it back`, !undone.error && (await settled(saved, (now) => now === before)), `${undone.text}\n${await saved()}\n${before}`)
  }
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}

await done(a.browser, a.logs)
