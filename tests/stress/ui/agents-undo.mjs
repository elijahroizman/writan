// A person undoing an AI agent's edits, in a document, a presentation and a workbook: Ctrl+Z with
// nothing of their own left offers the agent's, undoing takes back only those (the last edit or
// all), the person's stay, Ctrl+Z after it brings the agent's back, and it all still works once
// the agent has left.
//
// Shares through a relay of its own with MCP on (startRelay in harness.mjs), built first with:
//   cd src-tauri && cargo build -p collab-relay
// SHOTS=dir saves screenshots.
import { launch, start, check, done, settled, startRelay, AGENTS } from './harness.mjs'

const relay = await startRelay(AGENTS)
const MCP = relay.mcp
const shots = process.env.SHOTS

const a = await launch({
  tauri: false,
  init: () => {
    localStorage.setItem('workspace.agentsBridgeKey', 'agents-test-key')
    localStorage.setItem('workspace.ai', JSON.stringify({ agents: true, token: 'agents-test-token' }))
  },
})
const { page } = a
await relay.share(page)
const errors = []
page.on('pageerror', (e) => errors.push(e.message))

async function mcpClient(agent) {
  let session = null
  let id = 0
  const request = async (method, body) => {
    const res = await fetch(`${MCP}?agent=${agent}`, {
      method,
      headers: { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream', ...(session ? { 'Mcp-Session-Id': session } : {}) },
      ...(body ? { body: JSON.stringify(body) } : {}),
    })
    if (res.headers.get('mcp-session-id')) session = res.headers.get('mcp-session-id')
    return method === 'DELETE' || res.status === 202 ? null : res.json()
  }
  await request('POST', { jsonrpc: '2.0', id: ++id, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: agent, version: '1' } } })
  await request('POST', { jsonrpc: '2.0', method: 'notifications/initialized' })
  return {
    call: async (name, args = {}) => {
      const r = await request('POST', { jsonrpc: '2.0', id: ++id, method: 'tools/call', params: { name, arguments: args } })
      const text = r.error ? JSON.stringify(r.error) : r.result.content.map((c) => c.text).join('\n')
      if (r.error || r.result.isError) throw new Error(`${name}: ${text}`)
      return text
    },
    leave: () => request('DELETE'),
  }
}

const active = () => page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)
const button = page.locator('.agent-undo .icon-btn')
const panel = page.getByRole('dialog', { name: 'Undo agents’ edits' })
/** Between two edits long enough that they aren't one (`ONE_EDIT` in agentEdits.ts). */
const pause = () => page.waitForTimeout(1700)
const undo = async (which) => {
  if (!(await panel.isVisible())) await button.click()
  await panel.getByRole('button', { name: which === 'all' ? /^Undo all of/ : /last edit$/ }).click()
}

try {
  await start(page)
  const claude = await mcpClient('claude')

  // ── A Word document
  await page.getByRole('button', { name: /New document/ }).first().click()
  await page.waitForFunction(() => window.__docxEditor)
  await page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await page.keyboard.type('Written by a person.')
  let doc = await active()
  await claude.call('read_document', { document: doc })
  check('nothing to undo before the agent edits', (await button.count()) === 0)
  await claude.call('insert_paragraphs', { document: doc, after: 1, text: 'First from the agent.' })
  await pause()
  await claude.call('insert_paragraphs', { document: doc, after: 2, text: 'Second from the agent.\nThird from the agent.' })
  const body = () => page.locator('.docx-pages').innerText()
  await page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Third from the agent.'))
  check('the title bar offers to undo the agent’s edits', (await button.getAttribute('aria-label')) === 'Undo Claude’s edits')

  // A person's edit after the agent's, in the agent's own paragraph, and one of their own.
  await page.locator('.docx-content-mount').getByText('Third from the agent.').click()
  await page.keyboard.press('End')
  await page.keyboard.type(' And a person.')
  await page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('And a person.'))
  await page.keyboard.press('Control+z')
  await page.waitForFunction(() => !document.querySelector('.docx-pages')?.textContent?.includes('And a person.'))
  // A word at a time, on through what they wrote before the agent came.
  for (let i = 0; i < 12 && !(await panel.isVisible()); i++) await page.keyboard.press('Control+z')
  await panel.waitFor()
  check('Ctrl+Z with nothing left of the person’s offers the agent’s', (await panel.innerText()).includes('You have no edits of your own left to undo.'), await panel.innerText())
  check('and changes nothing by itself', (await body()).includes('Third from the agent.'))
  if (shots) await page.screenshot({ path: `${shots}/undo-agent-panel.png` })
  check('what they wrote before it came went back first', !(await body()).includes('Written by a person.'), await body())
  for (let i = 0; i < 12 && !(await body()).includes('Written by a person.'); i++) await page.keyboard.press('Control+Shift+z')
  await page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Written by a person.'))
  await page.locator('.docx-content-mount').getByText('Third from the agent.').click()
  await page.keyboard.press('End')
  await page.keyboard.type(' Typed on.')
  await page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Typed on.'))
  check('typing goes on with the panel open', true)

  await undo('last')
  await page.waitForFunction(() => !document.querySelector('.docx-pages')?.textContent?.includes('Second from the agent.'))
  let text = await body()
  check('the last edit goes, the one before stays', text.includes('First from the agent.'), text)
  check('the paragraph the person changed stays, with both', text.includes('Third from the agent.') && text.includes('Typed on.'), text)
  check('and the panel says so', (await panel.getByRole('status').innerText()).includes('stay'), await panel.innerText())
  await undo('all')
  await page.waitForFunction(() => !document.querySelector('.docx-pages')?.textContent?.includes('First from the agent.'))
  text = await body()
  check('all edits go, the person’s stay', text.includes('Written by a person.') && text.includes('Typed on.'), text)
  if (shots) await page.screenshot({ path: `${shots}/undo-agent-done.png` })
  await page.keyboard.press('Escape')
  await panel.waitFor({ state: 'detached' })
  await page.locator('.docx-content-mount').getByText('Written by a person.').click()
  await page.keyboard.press('Control+z')
  await page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('First from the agent.'))
  check('Ctrl+Z brings the agent’s back', true)
  const read = await settled(() => claude.call('read_document', { document: doc }), (t) => t.includes('First from the agent.'))
  check('the agent reads what everyone has', read.includes('First from the agent.'), read)

  // The agent leaves; its edits can still be undone, around what the person does alone.
  await claude.call('leave_document', { document: doc })
  await page.waitForFunction((id) => !window.__collab.useCollab.getState()[id], doc)
  await page.locator('.docx-content-mount').getByText('Written by a person.').click()
  await page.keyboard.press('End')
  await page.keyboard.type(' Alone now.')
  await page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Alone now.'))
  await undo('all')
  await page.waitForFunction(() => !document.querySelector('.docx-pages')?.textContent?.includes('First from the agent.'))
  text = await body()
  check('undone after the agent left, the person’s stay', text.includes('Written by a person. Alone now.') && text.includes('Typed on.'), text)
  await page.keyboard.press('Escape')

  // ── A presentation
  const opened = await claude.call('open_document', { new: 'pptx' }).catch((e) => e.message)
  await page.waitForFunction((was) => window.__workspace.useWorkspace.getState().activeId !== was, doc)
  doc = await active()
  await claude.call('read_document', { document: doc }).catch((e) => check('the agent opened a presentation', false, `${opened} ${e.message}`))
  await claude.call('add_slide', { document: doc, title: 'Agent slide' })
  await pause()
  await claude.call('edit_slide', { document: doc, slide: 1, notes: 'Agent notes' })
  const deck = () => page.evaluate((id) => {
    const e = window.__collab.tabEngines.get(id)
    return e.slides.map((s, i) => `${e.doc.elements(i)} ${JSON.stringify(s)}`)
  }, doc)
  await page.waitForFunction((id) => window.__collab.tabEngines.get(id)?.slides.length > 1, doc)
  await page.evaluate((id) => window.__collab.tabEngines.get(id).run({ cmd: 'insertTextBox', slide: 0 }), doc)
  const before = await deck()
  await undo('all')
  await page.waitForFunction(([id, n]) => window.__collab.tabEngines.get(id).slides.length === n - 1, [doc, before.length])
  check('the agent’s slide goes and the person’s shape stays', (await deck()).length === before.length - 1 && JSON.parse((await deck())[0].split(' {')[0]).length === JSON.parse(before[0].split(' {')[0]).length, JSON.stringify(await deck()))
  await page.keyboard.press('Escape')

  // ── A workbook
  await claude.call('open_document', { new: 'xlsx' })
  await page.waitForFunction((was) => window.__workspace.useWorkspace.getState().activeId !== was, doc)
  doc = await active()
  await claude.call('write_cells', { document: doc, cells: { A1: 'Item', B1: 'Cost', A2: 'Rent', B2: '900', A3: 'Food', B3: '120' } })
  await pause()
  await claude.call('insert_rows_columns', { document: doc, row: 1, count: 2 })
  const cell = (r, c) => page.evaluate(([id, r, c]) => JSON.parse(window.__collab.tabEngines.get(id).doc.cell(0, r, c)).input, [doc, r, c])
  await page.waitForFunction((id) => JSON.parse(window.__collab.tabEngines.get(id).doc.cell(0, 3, 1)).input === '900', doc)
  await page.evaluate((id) => window.__collab.tabEngines.get(id).run({ cmd: 'input', sheet: 0, row: 6, col: 1, text: '=B4+B5' }), doc)
  await undo('last')
  await page.waitForFunction((id) => JSON.parse(window.__collab.tabEngines.get(id).doc.cell(0, 1, 1)).input === '900', doc)
  check('the agent’s rows go and the person’s formula moves with its cells', (await cell(4, 1)) === '=B2+B3', await cell(4, 1))
  await undo('all')
  await page.waitForFunction((id) => JSON.parse(window.__collab.tabEngines.get(id).doc.cell(0, 1, 1)).input === '', doc)
  check('every cell the agent wrote in one call goes', (await cell(0, 0)) === '' && (await cell(2, 1)) === '')
  check('the person’s cell stays', (await cell(4, 1)) === '=B2+B3')
  // The agent writes again once its copy has the undo, so the two don't meet.
  const gone = await settled(() => claude.call('read_document', { document: doc }), (text) => !text.includes('Rent'))
  check('the agent’s copy has the undo', !gone.includes('Rent'), gone)
  // Two edits that together change nothing: the last alone goes, not one from before them.
  for (const [cell, text] of [['D1', 'kept'], ['E1', 'x'], ['E1', '']]) {
    await claude.call('write_cells', { document: doc, cells: { [cell]: text } })
    await pause()
  }
  await undo('last')
  await page.waitForFunction((id) => JSON.parse(window.__collab.tabEngines.get(id).doc.cell(0, 0, 4)).input === 'x', doc)
  check('undoing the last edit leaves the ones before it', (await cell(0, 3)) === 'kept')
  await claude.leave()
  check('no errors', !errors.length, errors.join('\n'))
} catch (err) {
  check('ran to the end', false, err.stack)
  if (shots) await page.screenshot({ path: `${shots}/undo-agent-failed.png` })
}
await done(a.browser, a.logs)
