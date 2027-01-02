// A person's own undo history when the first agent joins their document, in a document, a presentation and a
// workbook: Ctrl+Z goes on past the moment it joined, the agent's edits stay, redo brings the person's back, and
// it lasts when the agent leaves and comes back. Also through Ask at the caret, and for the person who starts
// sharing with someone else.
//
// Shares through a relay of its own with MCP on (startRelay in harness.mjs), built first with:
//   cd src-tauri && cargo build -p collab-relay
// SHOTS=dir saves screenshots.
import { launch, start, check, done, giveName, settled, startRelay, AGENTS } from './harness.mjs'

const relay = await startRelay(AGENTS)
const shots = process.env.SHOTS

const a = await launch({
  tauri: false,
  init: () => {
    localStorage.setItem('workspace.agentsBridgeKey', 'agents-test-key')
    localStorage.setItem('workspace.ai', JSON.stringify({ agents: true, token: 'agents-test-token' }))
    window.__launches = []
    const listeners = []
    window.__ended = (payload) => listeners.forEach((f) => f({ payload }))
    window.__askNative = {
      listen: async (event, f) => event === 'agent-run-ended' && listeners.push(f),
      invoke: async (cmd, args) => {
        if (cmd === 'agents_installed') return { mcp: true, present: true }
        if (cmd === 'agents_launch') window.__launches.push(args)
        return null
      },
    }
  },
})
const { page } = a
await relay.share(page)
const b = await launch({ tauri: false })
await relay.share(b.page)
const errors = []
for (const p of [page, b.page]) p.on('pageerror', (e) => errors.push(e.message))

async function agentAt(url, name) {
  let session = null
  let id = 0
  const request = async (method, body) => {
    const res = await fetch(url, {
      method,
      headers: { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream', ...(session ? { 'Mcp-Session-Id': session } : {}) },
      ...(body ? { body: JSON.stringify(body) } : {}),
    })
    if (res.headers.get('mcp-session-id')) session = res.headers.get('mcp-session-id')
    return method === 'DELETE' || res.status === 202 ? null : res.json()
  }
  await request('POST', { jsonrpc: '2.0', id: ++id, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name, version: '1' } } })
  await request('POST', { jsonrpc: '2.0', method: 'notifications/initialized' })
  return {
    call: async (tool, args = {}) => {
      const r = await request('POST', { jsonrpc: '2.0', id: ++id, method: 'tools/call', params: { name: tool, arguments: args } })
      const text = r.error ? JSON.stringify(r.error) : r.result.content.map((c) => c.text).join('\n')
      if (r.error || r.result.isError) throw new Error(`${tool}: ${text}`)
      return text
    },
    leave: () => request('DELETE'),
  }
}

const active = () => page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)
const run = (id, cmd) => page.evaluate(([id, cmd]) => window.__collab.tabEngines.get(id).run(cmd), [id, cmd])
const opened = (id) => page.waitForFunction((id) => window.__collab?.tabEngines.get(id), id)
const shared = (id) => page.evaluate((id) => !!window.__collab.useCollab.getState()[id], id)
const gone = (id) => page.waitForFunction((id) => !window.__collab.useCollab.getState()[id], id)
/** Undoes or redoes until nothing's left to, as Ctrl+Z held down does. */
const all = async (id, cmd) => {
  let n = 0
  while ((await run(id, { cmd })) === true) n++
  return n
}
const body = (p = page) => p.locator('.docx-pages').innerText()
const has = (text, p = page) => p.waitForFunction((t) => document.querySelector('.docx-pages')?.textContent?.includes(t), text)
const hasNot = (text, p = page) => p.waitForFunction((t) => !document.querySelector('.docx-pages')?.textContent?.includes(t), text)

try {
  await start(page)
  await start(b.page)
  const claude = await agentAt(`${relay.mcp}?agent=claude`, 'claude')

  // ── A Word document, by keyboard
  await page.getByRole('button', { name: /New document/ }).first().click()
  await page.waitForFunction(() => window.__docxEditor)
  await page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await page.keyboard.type('First line.')
  await page.keyboard.press('Enter')
  await page.keyboard.press('Control+b')
  await page.keyboard.type('Bold line.')
  await page.keyboard.press('Control+b')
  const doc = await active()
  await claude.call('read_document', { document: doc })
  check('the document is open to the agent', await shared(doc))
  await claude.call('insert_paragraphs', { document: doc, after: 1, text: 'From the agent.' })
  await has('From the agent.')
  await page.locator('.docx-content-mount').getByText('Bold line.').click()
  await page.keyboard.press('End')
  await page.keyboard.type(' Since.')
  await has('Since.')
  await page.keyboard.press('Control+z')
  await hasNot('Since.')
  check('undo takes back what was typed since the agent joined', (await body()).includes('Bold line.'))
  await page.keyboard.press('Control+z')
  await hasNot('Bold line.')
  check('and goes on to what was typed before', (await body()).includes('From the agent.') && (await body()).includes('First line.'), await body())
  for (let i = 0; i < 4; i++) await page.keyboard.press('Control+z')
  await hasNot('First line.')
  check('all of it, and the agent’s stays', (await body()).includes('From the agent.'), await body())
  if (shots) await page.screenshot({ path: `${shots}/history-undone.png` })
  await page.keyboard.press('Escape')
  await page.locator('.docx-content-mount').getByText('From the agent.').click()
  for (let i = 0; i < 6; i++) await page.keyboard.press('Control+Shift+z')
  await has('Since.')
  check('redo brings it all back around the agent’s', /First line\.\s+From the agent\.\s+Bold line\. Since\./.test(await body()), await body())
  const whole = /First line\.[^]*From the agent\.[^]*Bold line\. Since\./
  const read = await settled(() => claude.call('read_document', { document: doc }), (t) => whole.test(t))
  check('the agent reads the same', whole.test(read), read)

  // It leaves and comes back.
  await claude.call('leave_document', { document: doc })
  await gone(doc)
  await claude.call('insert_paragraphs', { document: doc, after: 1, text: 'Back again.' })
  await has('Back again.')
  await all(doc, 'undo')
  await hasNot('Bold line.')
  check('it lasts when the agent leaves and comes back', !(await body()).includes('First line.') && (await body()).includes('Back again.') && (await body()).includes('From the agent.'), await body())
  await all(doc, 'redo')
  await has('Since.')
  await claude.call('leave_document', { document: doc })
  await gone(doc)

  // ── The first use of Ask at the caret, in a document of its own
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
  await page.waitForFunction((was) => window.__workspace.useWorkspace.getState().activeId !== was, doc)
  const asked = await active()
  await opened(asked)
  await page.locator('.view[data-active="true"] .docx-content-mount').click({ position: { x: 200, y: 120 } })
  await page.keyboard.type('Typed before asking.')
  await page.evaluate(() => window.__ask?.settings?.(true))
  const provider = page.locator('.settings-row').getByRole('button', { name: /^(Choose a provider|Provider: )/ })
  await provider.click()
  await page.getByRole('menu').getByRole('menuitemcheckbox', { name: 'Claude Code', exact: true }).click()
  await page.evaluate(() => window.__ask?.settings?.(false))
  await page.locator('.view[data-active="true"] .docx-content-mount').click({ position: { x: 200, y: 120 } })
  await page.keyboard.press('Control+End')
  await page.keyboard.press('Control+J')
  await page.getByRole('dialog', { name: 'Ask an agent' }).waitFor()
  await page.keyboard.type('Add a line')
  await page.keyboard.press('Enter')
  await page.waitForFunction(() => window.__launches.length === 1)
  const [{ run: runId, url }] = await page.evaluate(() => window.__launches)
  const asking = await agentAt(url, 'claude-code')
  await asking.call('insert_paragraphs', { document: asked, after: 1, text: 'Asked for.' })
  const text = () => page.evaluate((id) => JSON.parse(window.__collab.tabEngines.get(id).doc.paragraphs()).map((p) => p.text), asked)
  const arrived = (want) => page.waitForFunction(([id, want]) => window.__collab.tabEngines.get(id).doc.paragraphs().includes(want), [asked, want])
  await arrived('Asked for.')
  await page.evaluate((run) => window.__ended({ run, code: 0, stopped: false, reply: 'Done.', error: '' }), runId)
  await all(asked, 'undo')
  check('asking at the caret keeps it too', !(await text()).join().includes('Typed before') && (await text()).join().includes('Asked for.'), JSON.stringify(await text()))
  await all(asked, 'redo')
  check('with redo', (await text()).join().includes('Typed before asking.'), JSON.stringify(await text()))

  // ── A presentation
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.waitForFunction((was) => window.__workspace.useWorkspace.getState().activeId !== was, asked)
  const deck = await active()
  await opened(deck)
  const slides = () => page.evaluate((id) => {
    const e = window.__collab.tabEngines.get(id)
    return e.slides.map((_, i) => JSON.parse(e.doc.elements(i)).length)
  }, deck)
  const first = await slides()
  await run(deck, { cmd: 'insertTextBox', slide: 0 })
  await run(deck, { cmd: 'addSlide', after: 0 })
  await run(deck, { cmd: 'insertTextBox', slide: 1 })
  const made = await slides()
  await claude.call('add_slide', { document: deck, title: 'Agent slide' })
  await page.waitForFunction(([id, n]) => window.__collab.tabEngines.get(id)?.slides.length === n, [deck, made.length + 1])
  const undone = await all(deck, 'undo')
  check('in a presentation the person’s slide and shapes go back, and the agent’s slide stays', undone >= 3 && (await slides()).length === first.length + 1 && (await slides())[0] === first[0], JSON.stringify([undone, first, made, await slides()]))
  await all(deck, 'redo')
  const again = await slides()
  check('and come again', again.length === made.length + 1 && made.every((n, i) => n === again[i]), JSON.stringify([made, again]))

  // ── A workbook
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction((was) => window.__workspace.useWorkspace.getState().activeId !== was, deck)
  const book = await active()
  await opened(book)
  const cell = (r, c) => page.evaluate(([id, r, c]) => JSON.parse(window.__collab.tabEngines.get(id).doc.cell(0, r, c)).input, [book, r, c])
  await run(book, { cmd: 'input', sheet: 0, row: 0, col: 0, text: '5' })
  await run(book, { cmd: 'input', sheet: 0, row: 1, col: 0, text: '=A1*2' })
  await claude.call('write_cells', { document: book, cells: { C1: 'agent' } })
  await page.waitForFunction((id) => JSON.parse(window.__collab.tabEngines.get(id).doc.cell(0, 0, 2)).input === 'agent', book)
  check('a workbook’s goes back too', (await all(book, 'undo')) === 2 && (await cell(0, 0)) === '' && (await cell(1, 0)) === '' && (await cell(0, 2)) === 'agent', JSON.stringify([await cell(0, 0), await cell(1, 0)]))
  await all(book, 'redo')
  check('and comes again', (await cell(0, 0)) === '5' && (await cell(1, 0)) === '=A1*2')

  // ── Sharing with someone else
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
  await page.waitForFunction((was) => window.__workspace.useWorkspace.getState().activeId !== was, book)
  const ours = await active()
  await opened(ours)
  await page.locator('.view[data-active="true"] .docx-content-mount').click({ position: { x: 200, y: 120 } })
  await page.keyboard.type('Ada wrote this alone.')
  await page.keyboard.press('Shift+Home')
  await page.getByRole('button', { name: /Add comment/ }).click()
  await page.getByPlaceholder('Add a comment').fill('Is it done?')
  await page.getByRole('button', { name: 'Comment', exact: true }).click()
  await giveName(page, 'Ada')
  await page.locator('.view[data-active="true"] .comment').waitFor()
  await page.locator('.share-btn').click()
  const invite = page.getByLabel('Invite link', { exact: true })
  await invite.waitFor()
  const link = await invite.inputValue()
  await page.keyboard.press('Escape')
  await b.page.getByRole('button', { name: 'Join a shared document…' }).click()
  const dialog = b.page.getByRole('dialog', { name: 'Join a shared document' })
  await dialog.getByLabel('Code or link').fill(link)
  await dialog.getByRole('button', { name: 'Join' }).click()
  await giveName(b.page, 'Bo')
  await dialog.waitFor({ state: 'detached' })
  await has('Ada wrote this alone.', b.page)
  await b.page.locator('.docx-content-mount').getByText('Ada wrote this alone.').click()
  await b.page.keyboard.press('End')
  await b.page.keyboard.press('Enter')
  await b.page.keyboard.type('Bo’s line.')
  await page.waitForFunction((id) => window.__collab.tabEngines.get(id).doc.paragraphs().includes('Bo’s line.'), ours)
  const comments = (p) => p.locator('.view[data-active="true"] .comment')
  await comments(b.page).waitFor()
  await all(ours, 'undo')
  await hasNot('Ada wrote this alone.', b.page)
  await comments(b.page).waitFor({ state: 'detached' })
  check('with the comment on it', (await comments(page).count()) === 0)
  check('what was typed before sharing goes back for everyone, and theirs stays', (await body(b.page)).includes('Bo’s line.'), await body(b.page))
  await all(ours, 'redo')
  await has('Ada wrote this alone.', b.page)
  await comments(b.page).waitFor()
  check('and comes again', (await body(b.page)).includes('Bo’s line.') && (await comments(b.page).innerText()).includes('Is it done?'))

  check('no errors', !errors.length, errors.join('\n'))
} catch (err) {
  check('ran to the end', false, err.stack)
  if (shots) await page.screenshot({ path: `${shots}/history-failed.png` })
}
await b.browser.close()
await done(a.browser, a.logs)
