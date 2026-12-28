// An AI agent in a document nobody shared, then shared: the agent opens it to itself, the person
// sharing it later keeps the agent in, and everyone else sees the agent as that person's
// ("Ada’s Codex") while Ada sees "Codex". Also the popup that asks to let someone in.
//
// Shares through a relay of its own with MCP on (startRelay in harness.mjs), built first with:
//   cd src-tauri && cargo build -p collab-relay
// SHOTS=dir saves screenshots.
import JSZip from 'jszip'
import { launch, start, check, done, giveName, startRelay, AGENTS } from './harness.mjs'

const relay = await startRelay(AGENTS)
const MCP = relay.mcp
const shots = process.env.SHOTS

const a = await launch({
  tauri: false,
  init: () => {
    localStorage.setItem('workspace.agentsBridgeKey', 'agents-test-key')
    localStorage.setItem('workspace.ai', JSON.stringify({ agents: true, token: 'agents-test-token' }))
    // A copy's goodbye takes a while, so the document can end while the relay still counts it in.
    // The end then reaches an agent's copy that's already gone.
    const { send, close } = WebSocket.prototype
    WebSocket.prototype.send = function (data) {
      if (data === '{"t":"bye"}') setTimeout(() => send.call(this, data), 200)
      else send.call(this, data)
    }
    WebSocket.prototype.close = function (...args) {
      setTimeout(() => close.apply(this, args), 250)
    }
  },
})
await relay.share(a.page)
const b = await launch({ tauri: false })
await relay.share(b.page)
const logs = []
a.page.on('pageerror', (e) => logs.push(`[pageerror a] ${e.message}`))
b.page.on('pageerror', (e) => logs.push(`[pageerror b] ${e.message}`))

/** An answer as the checks written before paragraph ids read it: without the ids, and without
 * the marks on the agent's own and its person's paragraphs. `raw` keeps them. */
const plain = (t) => t.replace(/\[(\d+) #[a-z][0-9a-z]{5}(?:-\d+)?\]/g, '[$1]').replace(/ \{by (?:you|[^{}]+, your person)\}/g, '')

async function mcpClient(agent, clientName) {
  let session = null
  let id = 0
  const post = async (body) => {
    const res = await fetch(`${MCP}${agent ? `?agent=${agent}` : ''}`, {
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

const DOT = 'iVBORw0KGgoAAAANSUhEUgAAAAoAAAAKCAYAAACNMs+9AAAAFUlEQVR42mNk+M9Qz0AEYBxVSF+FAAhKDveksOjmAAAAAElFTkSuQmCC'

/** A document with a floating box in its first paragraph. */
function drawing() {
  const zip = new JSZip()
  zip.file('[Content_Types].xml', '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>')
  zip.file('_rels/.rels', '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>')
  const box = (id, x, descr) => `<w:drawing><wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="1" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>${x}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>190500</wp:posOffset></wp:positionV><wp:extent cx="952500" cy="476250"/><wp:wrapNone/><wp:docPr id="${id}" name="Box ${id}"${descr}/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="952500" cy="476250"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing>`
  zip.file('word/document.xml', `<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><w:body><w:p><w:r>${box(1, 1905000, ' descr="An old box"')}${box(2, 3810000, '')}</w:r><w:r><w:t>Words</w:t></w:r></w:p></w:body></w:document>`)
  return zip.generateAsync({ type: 'base64' })
}

const share = (page) => page.evaluate(() => window.__collab.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId] ?? null)
const bodyText = (page) => page.locator('.docx-pages').innerText()

try {
  await start(a.page)
  await start(b.page)
  const codex = await mcpClient('codex', 'codex-mcp-client')
  check('with nothing open, list_documents says so', (await codex.call('list_documents')).text.includes('is open in Writan'))

  // A document nobody shared, with unsaved typing.
  await a.page.getByRole('button', { name: /New document/ }).first().click()
  await a.page.waitForFunction(() => window.__docxEditor)
  await a.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await a.page.keyboard.type('Draft by Ada.')
  await a.page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.id === window.__workspace.useWorkspace.getState().activeId)?.dirty)

  const list = await codex.call('list_documents')
  const docId = /document: "([^"]+)"/.exec(list.text)?.[1]
  check('a document that isn’t shared is listed as such', !!docId && list.text.includes('not shared'), list.text)
  const read = await codex.call('read_document', { document: docId })
  check('the agent reads it, unsaved typing included', read.text.includes('Draft by Ada.'), read.text)

  const s1 = await share(a.page)
  check('it’s open to this computer’s agents only', s1?.role === 'host' && s1.private === true && s1.status === 'live' && !s1.code && !s1.invite, JSON.stringify(s1))
  check('the tab isn’t marked shared', (await a.page.locator('.tab-shared').count()) === 0)
  await a.page.waitForFunction(() => document.querySelector('.share-faces .share-avatar.agent img'))
  check('the title bar shows the agent’s logo', true)
  check('the share button still says Share', (await a.page.locator('.share-btn').getAttribute('aria-label')) === 'Share on your network')
  const dirty = await a.page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.id === window.__workspace.useWorkspace.getState().activeId))
  check('the document stays unsaved', dirty.dirty && dirty.recovered, JSON.stringify({ dirty: dirty.dirty, recovered: dirty.recovered }))

  const ins = await codex.call('insert_paragraphs', { document: docId, after: 1, text: 'Codex added this.' })
  check('the agent edits it', !ins.error, ins.text)
  await a.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Codex added this.'))
  check('its edit shows in the tab', true)
  const peersA = (await share(a.page)).peers
  check('here the agent is just “Codex”', peersA.some((p) => p.agent === 'codex' && p.name === 'Codex'), JSON.stringify(peersA))

  // The panel offers to share, and says the agent is in it.
  await a.page.locator('.share-btn').click()
  const panel = a.page.getByRole('dialog', { name: 'Share on your network' })
  await panel.waitFor()
  check('the panel says Codex is working in it', (await panel.innerText()).includes('Codex is working in it from this computer.'), await panel.innerText())
  if (shots) await a.page.screenshot({ path: `${shots}/unshared-panel.png` })
  await panel.getByRole('button', { name: /^(Save and )?Share$/ }).click()
  await giveName(a.page, 'Ada')
  const invite = a.page.getByLabel('Invite link', { exact: true })
  await invite.waitFor()
  const link = await invite.inputValue()
  await a.page.keyboard.press('Escape')
  const s2 = await share(a.page)
  check('sharing it gives it a link', s2.private === false && !!s2.invite, JSON.stringify(s2))

  // Joined from another browser: the agent shows as Ada's.
  await b.page.getByRole('tab', { name: 'Home' }).click()
  await b.page.getByRole('button', { name: 'Join a shared document…' }).click()
  const dialog = b.page.getByRole('dialog', { name: 'Join a shared document' })
  await dialog.getByLabel('Code or link').fill(link)
  await dialog.getByRole('button', { name: 'Join' }).click()
  await giveName(b.page, 'Bo')
  await dialog.waitFor({ state: 'detached' })
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Codex added this.'))
  const peersB = (await share(b.page)).peers
  const agentB = peersB.find((p) => p.agent === 'codex')
  check('someone else sees it as Ada’s Codex', agentB?.name === 'Ada’s Codex' && agentB.owner === 'Ada', JSON.stringify(peersB))
  check('the agent stayed in when Ada shared', (await share(a.page)).peers.some((p) => p.agent === 'codex' && p.name === 'Codex'))

  // Bo's own agent, on Bo's computer, is Bo's to everyone else and just “Claude” to Bo.
  // (Both pages answer the same MCP bridge key here, so this one goes through page A again; what
  // matters is that whoever's app it joined through owns it.)
  const ed = await codex.call('insert_paragraphs', { document: docId, after: 2, text: 'And this, once shared.' })
  check('the agent goes on editing once shared', !ed.error, ed.text)
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('And this, once shared.'))
  await b.page.waitForFunction(() => [...document.querySelectorAll('.docx-overlay .peer-tag')].some((t) => t.textContent.includes('Ada’s Codex')))
  check('Bo sees its caret named Ada’s Codex', true)
  if (shots) await b.page.screenshot({ path: `${shots}/guest-sees-owner.png` })
  const [ta, tb] = [await bodyText(a.page), await bodyText(b.page)]
  check('both copies agree', ta === tb, JSON.stringify([ta, tb]))

  // Leaving a shared document doesn't stop the share.
  await codex.call('leave_document', { document: docId })
  await new Promise((r) => setTimeout(r, 1000))
  check('the share goes on after the agent leaves', (await share(a.page))?.status === 'live')

  // A second, unshared document: once the agent leaves, it's back to an ordinary tab.
  await a.page.getByRole('tab', { name: 'Home' }).click()
  await a.page.getByRole('button', { name: /New workbook/ }).first().click()
  await a.page.waitForFunction(() => window.__sheets)
  const books = await codex.call('list_documents')
  const book = /\.xlsx {2}document: "([^"]+)"/.exec(books.text)?.[1]
  const wrote = await codex.call('write_cells', { document: book, cells: { A1: '20', A2: '22', A3: '=A1+A2' } })
  check('the agent writes cells in an unshared workbook', !wrote.error, wrote.text)
  await a.page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 2, 0)).display === '42')
  await codex.call('leave_document', { document: book })
  await a.page.waitForFunction(() => !window.__collab.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId])
  check('when the agent leaves, the workbook isn’t open to anyone any more', true)
  check('what the agent wrote stays', await a.page.evaluate(() => JSON.parse(window.__sheets.doc.cell(0, 2, 0)).display === '42'))

  // A tab nobody has looked at yet: its editor loads in the background for the agent, and the tab
  // in front stays in front.
  const hidden = await a.page.evaluate(async () => {
    const ws = window.__workspace
    const bytes = await ws.getEditor(ws.useWorkspace.getState().tabs.find((t) => t.kind === 'docx').id).getBytes()
    const id = ws.useWorkspace.getState().openUnsaved(bytes, 'Unseen.docx')
    ws.useWorkspace.getState().newDocument('docx')
    return id
  })
  await a.page.waitForFunction(() => window.__docxEditor)
  const front = await a.page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)
  check('the unseen tab has no editor yet', await a.page.evaluate((id) => !window.__workspace.getEditor(id), hidden))
  const unseen = await codex.call('list_documents')
  check('an unseen tab is listed', unseen.text.includes(`Unseen.docx  document: "${hidden}"`), unseen.text)
  const unseenRead = await codex.call('read_document', { document: hidden })
  check('the agent reads an unseen tab', unseenRead.text.includes('And this, once shared.'), unseenRead.text)
  check('the tab in front stays in front', (await a.page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)) === front)
  await codex.call('leave_document', { document: hidden })

  // A drawing that floats, from a file: agents read, change and clear its alt text.
  const drawn = await a.page.evaluate((b64) => window.__workspace.useWorkspace.getState().openUnsaved(Uint8Array.from(atob(b64), (c) => c.charCodeAt(0)), 'Drawn.docx'), await drawing())
  await a.page.locator('.view[data-active="true"] .docx-pages').getByText('Words').waitFor()
  const readDrawn = async () => (await codex.call('read_document', { document: drawn })).text
  const first = await readDrawn()
  check('read_document gives a drawing’s alt text', first.includes('[picture, alt text “An old box”][picture]Words'), first)
  const boxed = await codex.call('edit_picture', { document: drawn, paragraph: 1, alt_text: 'A box of tea', reset: false })
  check('edit_picture gives a floating drawing alt text', !boxed.error && boxed.text.includes('alt text “A box of tea”') && (await readDrawn()).includes('[picture, alt text “A box of tea”]'), boxed.text)
  const second = await codex.call('edit_picture', { document: drawn, paragraph: 1, picture: 2, alt_text: 'A lid' })
  check('…and another anchored with it its own', !second.error && (await readDrawn()).includes('[picture, alt text “A box of tea”][picture, alt text “A lid”]Words'), second.text)
  const alike = await codex.call('edit_picture', { document: drawn, paragraph: 1, picture: 2, like: 1 })
  check('…and the look of another', !alike.error, alike.text)
  const plainBox = await codex.call('edit_picture', { document: drawn, paragraph: 1, decorative: true })
  check('…and marks it decorative', !plainBox.error && (await readDrawn()).includes('[picture, decorative]'), plainBox.text)
  const before = await readDrawn()
  const both = await codex.call('add_picture', { document: drawn, after: 1, data: DOT, alt_text: 'A dot', decorative: true })
  check('add_picture refuses alt text on something decorative, and adds nothing', both.error && (await readDrawn()) === before, both.text)
  await codex.call('leave_document', { document: drawn })

  // A form: agents add, list and fill in its controls, and can't write over one that's locked.
  const form = await a.page.evaluate(() => (window.__workspace.useWorkspace.getState().newDocument('docx'), window.__workspace.useWorkspace.getState().activeId))
  await a.page.waitForFunction((id) => window.__workspace.getEditor(id), form)
  const edit = (args) => codex.call('edit_form_control', { document: form, ...args })
  await codex.call('insert_paragraphs', { document: form, after: 0, text: 'Size: \nDay: \nAgree: ' })
  const size = await edit({ add: 'drop_down', paragraph: 1, title: 'Size', choices: ['S', 'M'] })
  check('edit_form_control adds a list', !size.error && size.text.includes('drop_down “Size” in paragraph 1: empty, asks “Choose an item” (choices: “S”, “M”)'), size.text)
  await edit({ add: 'date', paragraph: 2, value: '2026-12-28', date_format: 'd MMMM yyyy' })
  await edit({ add: 'check_box', paragraph: 3, value: 'checked' })
  const wrongSize = await edit({ number: 1, value: 'XL' })
  check('…and says what the choices are', wrongSize.error && wrongSize.text.includes('S, M'), wrongSize.text)
  await edit({ number: 1, value: 'M', cant_be_edited: true })
  const filled = (await codex.call('read_document', { document: form })).text
  check('…and fills them in', ['Size: M', 'Day: 28 December 2026', 'Agree: ☒'].every((t) => filled.includes(t)), filled)
  const locked = await codex.call('replace_text', { document: form, find: 'M', replace: 'L', match_case: true })
  const still = (await codex.call('read_document', { document: form })).text
  check('a locked one stays as it is', still.includes('Size: M'), `${locked.text}\n${still}`)
  const relock = await edit({ number: 1, value: 'S' })
  check('…and says why', relock.error && relock.text.includes('can’t be edited'), relock.text)
  await a.page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), form)
  await a.page.evaluate(() => window.__docxEditor.run({ cmd: 'restrict', draft: { kind: 'forms' } }))
  const closed = await codex.call('insert_paragraphs', { document: form, after: 1, text: 'Not here' })
  check('in a form to fill in, the rest can’t be changed', closed.error && closed.text.includes('only its form can be filled in') && !(await codex.call('read_document', { document: form })).text.includes('Not here'), closed.text)
  const day = await edit({ number: 2, value: '2027-01-02' })
  check('…and its controls can', !day.error && day.text.includes('2 January 2027'), day.text)
  await codex.call('leave_document', { document: form })
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}

a.logs.push(...logs)
await b.browser.close()
await done(a.browser, a.logs)
