// Files on the person's paired computers (src/lib/remote.ts): Open from another computer shows a
// paired computer's shared folder, the folder opens in the sidebar like a local one, a file opens in a tab and
// autosaves back to that computer, Settings shows a pairing code, and an agent on that computer
// sees only the documents opened from it. The app's remote_* commands are faked here.
import { fileURLToPath } from 'node:url'
import { join } from 'node:path'
import { launch, start, check, done, tabs, shot } from './harness.mjs'

const DOCX = fileURLToPath(new URL('../samples/table-content-controls.docx', import.meta.url))
const ID = 'k3f9x2ab'
const init = ({ id, docx }) => {
  const real = window.__TAURI_INTERNALS__.invoke
  const fake = window.__fake
  const files = new Map([['/home/eli/reports/notes.md', new TextEncoder().encode('# Report\n\nHello from bbb\n')]])
  const remote = (window.__remote = { allFolders: false, writes: [], sent: [], told: [], bridge: null, pairing: null, index: new Map(), files })
  const strip = (p) => p.replace(/^remote:[^:]+:/, '')
  const emit = (channel, message) => {
    const i = remote.index.get(channel.id) ?? 0
    remote.index.set(channel.id, i + 1)
    window[`_${channel.id}`]?.({ message, index: i })
  }
  remote.emit = emit
  window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
    const path = args?.path
    if (typeof path === 'string' && path.startsWith('remote:')) {
      const p = strip(path)
      if (cmd === 'list_dir') {
        if (p !== '/home/eli/reports') return []
        return [
          { name: 'notes.md', path: `remote:${id}:/home/eli/reports/notes.md`, isDir: false },
          { name: 'plan.docx', path: `remote:${id}:/home/eli/reports/plan.docx`, isDir: false },
        ]
      }
      if (cmd === 'path_info') {
        if (p === '/home/eli/reports') return { exists: true, isDir: true, size: 0, modifiedMs: 1 }
        if (files.has(p) || p.endsWith('plan.docx')) return { exists: true, isDir: false, size: files.get(p)?.length ?? 1, modifiedMs: 1 }
        return { exists: false, isDir: false, size: 0, modifiedMs: 0 }
      }
      if (cmd === 'read_file') {
        if (p.endsWith('plan.docx')) return (await fetch(fake.fsUrl(docx))).arrayBuffer()
        const bytes = files.get(p)
        if (!bytes) throw 'No such file'
        return bytes.buffer.slice(0)
      }
    }
    if (cmd === 'write_file' && decodeURIComponent(opts.headers['x-path']).startsWith('remote:')) {
      const to = decodeURIComponent(opts.headers['x-path'])
      remote.writes.push(to)
      files.set(strip(to), new Uint8Array(args))
      return 'abc'
    }
    switch (cmd) {
      case 'remote_status':
        return { name: 'prodesk', allFolders: remote.allFolders, folders: [], machines: [{ id, name: 'bbb', kind: 'paired', bothWays: true }], letIn: [{ id, name: 'bbb', kind: 'paired', bothWays: true }] }
      case 'remote_share_all':
        remote.allFolders = args.all
        return { name: 'prodesk', allFolders: remote.allFolders, folders: [], machines: [{ id, name: 'bbb', kind: 'paired', bothWays: true }], letIn: [{ id, name: 'bbb', kind: 'paired', bothWays: true }] }
      case 'remote_folders':
        return ['reports', ...(remote.two ? ['plans'] : [])].map((name) => ({ name, path: `remote:${id}:/home/eli/${name}` }))
      case 'remote_documents':
        return ['notes.md', '2026/plan.docx'].map((name) => ({ path: `${args.root}/${name}`, modifiedMs: Date.now() }))
      case 'remote_pair_show':
        remote.pairing = args.events
        remote.showing = args.showing
        return { code: '482913' }
      case 'remote_pair_stop':
        remote.stopped = args.showing
        return null
      case 'remote_pair_answer':
        remote.answered = args
        // Held, for an answer that comes after what followed from it.
        return remote.hold ? new Promise((resolve) => (remote.release = resolve)) : null
      case 'remote_pair_agree':
        remote.agreed = args.attempt
        return null
      case 'remote_pair_join':
        remote.joined = args.code
        remote.attempt = args.attempt
        return new Promise((resolve, reject) => {
          remote.words = (words) => remote.emit(args.events, { type: 'words', words })
          remote.allow = () => resolve({ id: 'nas', name: 'nas', kind: 'paired' })
          remote.deny = () => reject('The other computer didn\'t allow it.')
        })
      case 'remote_pair_cancel':
        remote.cancelled = args.attempt
        remote.deny?.()
        return null
      case 'remote_bridge':
        remote.bridge = args.events
        return null
      case 'remote_bridge_machines':
        remote.told.push(args.machines)
        return null
      case 'remote_bridge_send':
        remote.sent.push({ machine: args.machine, data: JSON.parse(args.data) })
        return null
    }
    return real(cmd, args, opts)
  }
}

const { browser, page, logs } = await launch({ viewport: { width: 1280, height: 900 } })
/** SHOTS=<folder> saves pictures of the sidebar and the pairing dialog there. */
const picture = (name, target) => (process.env.SHOTS ? shot(page, join(process.env.SHOTS, `${name}.png`), target) : null)
await page.addInitScript(init, { id: ID, docx: DOCX })

/** Sends a tool call from an agent on bbb and waits for the answer. */
async function agentCall(callId, name, args = {}, local = true) {
  await page.evaluate(
    ({ callId, name, args, id, local }) =>
      window.__remote.emit(window.__remote.bridge, {
        machine: id,
        data: JSON.stringify({ t: 'call', id: callId, session: 's1', agent: null, client: 'claude-code', local, method: 'tools/call', params: { name, arguments: args } }),
      }),
    { callId, name, args, id: ID, local },
  )
  await page.waitForFunction((callId) => window.__remote.sent.some((s) => s.data.t === 'result' && s.data.id === callId), callId, { timeout: 20000 })
  return page.evaluate((callId) => window.__remote.sent.find((s) => s.data.t === 'result' && s.data.id === callId).data.result.content[0].text, callId)
}

try {
  await start(page)
  // The computers are never in the sidebar.
  const button = page.getByRole('button', { name: 'Open from another computer…' })
  await button.waitFor()
  check('with no folder open there’s no sidebar', (await page.locator('.explorer').count()) === 0)
  const from = page.getByRole('dialog', { name: 'Open from another computer' })
  await page.evaluate(() => (window.__remote.two = true))
  await button.click()
  await from.getByRole('textbox').fill('home')
  await from.getByText('No documents match').waitFor()
  await from.getByRole('textbox').fill('plan.docx')
  const details = await from.locator('.open-from-detail').allTextContents()
  check('with several shared folders, a document’s folder starts with its shared one', details.join() === 'reports/2026,plans/2026', details.join())
  await page.keyboard.press('Escape')
  await page.evaluate(() => (window.__remote.two = false))
  await button.click()
  await from.getByRole('button', { name: /^plan\.docx$/ }).waitFor()
  check('it starts in the only folder the paired computer shares', (await from.getByRole('tab', { name: 'bbb' }).count()) === 1 && (await from.textContent()).includes('notes.md'))
  await from.getByRole('button', { name: 'Open this folder' }).click()
  const head = page.locator('.explorer-head .title').first()
  await page.waitForFunction(() => document.querySelector('.explorer-head .title')?.textContent === 'reports on bbb')
  check('the folder opens with its computer in the header', (await head.textContent()) === 'reports on bbb')
  check('its header shows where it is', (await head.getAttribute('title')) === 'bbb: ~/reports', await head.getAttribute('title'))

  // A file opens in a tab, with the computer in the tab's tooltip.
  await page.locator('.explorer-tree').first().getByRole('treeitem', { name: 'notes.md' }).click()
  await page.waitForFunction((id) => window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === `remote:${id}:/home/eli/reports/notes.md`), ID)
  const tab = page.locator('.tab', { hasText: 'notes' }).first()
  check('the file opens in a tab', (await tabs(page)).some((t) => t.path === `remote:${ID}:/home/eli/reports/notes.md`))
  await picture('remote-sidebar', '.explorer')
  check('the tab says which computer it’s on', (await tab.getAttribute('title')) === 'bbb: ~/reports/notes.md', await tab.getAttribute('title'))
  await page.waitForSelector('.view[data-active="true"] .md-preview .md-body h1', { timeout: 15000 })
  check('it shows the other computer’s text', ((await page.locator('.view[data-active="true"] .md-body').textContent()) ?? '').includes('Hello from bbb'))

  // An edit autosaves to the other computer.
  await page.evaluate(() => window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId)?.viewMode?.('write'))
  const cm = page.locator('.view[data-active="true"] .md-split.mode-write .cm-content')
  await cm.waitFor()
  await cm.click()
  await page.keyboard.press('Control+End')
  await page.keyboard.type(' Edited here.')
  await page.waitForFunction((id) => window.__remote.writes.includes(`remote:${id}:/home/eli/reports/notes.md`), ID, { timeout: 20000 })
  const saved = await page.evaluate(() => new TextDecoder().decode(window.__remote.files.get('/home/eli/reports/notes.md')))
  check('the edit autosaves to the other computer', saved.includes('Edited here.'), saved)

  // An agent on bbb sees only documents from bbb, plus the ones it opens.
  await page.waitForFunction(() => window.__remote.bridge, null, { timeout: 10000 })
  await page.waitForFunction((id) => window.__remote.told.at(-1)?.join() === id, ID, { timeout: 10000 })
  check('the app reaches the agents of the computer it has a tab from', true)
  await page.evaluate((docx) => window.__workspace.useWorkspace.getState().openPaths([docx]), DOCX)
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.some((t) => t.kind === 'docx'))
  const before = await agentCall(1, 'list_documents')
  check('an agent on the other computer doesn’t see this computer’s documents', !before.includes('table-content-controls'), before)
  const opened = await agentCall(2, 'open_document', { path: '/home/eli/reports/plan.docx' })
  check('it opens a document by its path on its own computer', /Opened “plan/.test(opened), opened)
  check('which opens from that computer', (await tabs(page)).some((t) => t.path === `remote:${ID}:/home/eli/reports/plan.docx`))
  const after = await agentCall(3, 'list_documents')
  check('and then lists it', after.includes('plan') && !after.includes('table-content-controls'), after)
  const localId = await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.path?.endsWith('table-content-controls.docx')).id)
  const refused = await agentCall(4, 'read_document', { document: localId })
  check('it can’t read this computer’s document by id', /No document/.test(refused), refused)
  const own = await agentCall(5, 'open_document', { path: DOCX.replace(/^\/home\/eli\/reports/, '') })
  check('a path it names is on its own computer, not this one', /no file at/i.test(own), own)
  const far = await agentCall(6, 'open_document', { path: '/home/eli/reports/notes.md' }, false)
  check('an agent that reached that computer over the network can’t open by path', /Only an agent on this computer/.test(far), far)
  check('the server heard the tool list', await page.evaluate(() => window.__remote.sent.some((s) => s.data.t === 'tools')))

  // Settings › Other computers: nothing is shared until someone chooses, and a code goes one way.
  await page.keyboard.press('Control+Comma')
  await page.getByRole('button', { name: /Other computers/ }).first().click()
  await page.waitForSelector('text=Open files from')
  await picture('remote-settings', '.settings-column')
  const settingsText = async () => (await page.locator('.settings-column').textContent()) ?? ''
  check('Settings lists the paired computer, from before codes went one way', /bbbYou can open each other’s files/.test(await settingsText()), await settingsText())
  const show = page.getByRole('button', { name: 'Show a code' })
  check('no code without a folder to share', (await show.isDisabled()) && /Nothing is shared until you add one/.test(await settingsText()))
  await page.getByRole('radio', { name: 'All folders' }).click()
  await page.waitForFunction(() => document.querySelector('.settings-column')?.textContent?.includes('every folder in your home folder'))
  check('all folders is a choice', await page.evaluate(() => window.__remote.allFolders === true))
  await show.click()
  await page.waitForSelector('.pair-dialog .share-code-digits')
  check('it shows this computer’s code', (await page.locator('.pair-dialog .share-code-digits').textContent()) === '482913')
  await page.evaluate(() => window.__remote.emit(window.__remote.pairing, { type: 'request', request: 'r1', name: 'macbook', words: 'lemon tornado' }))
  await page.waitForSelector('.pair-dialog >> text=wants to open your files')
  await picture('remote-pairing', '.pair-dialog')
  check('a computer that enters it asks first', (await page.locator('.pair-dialog').getByRole('button', { name: 'Allow' }).count()) === 1)
  const asking = page.getByRole('alertdialog', { name: 'macbook wants to open your files' })
  check('with the two words that computer shows too', /lemon tornado\s+Check that macbook shows the same words\./.test(await asking.innerText()), await asking.innerText())
  await asking.getByRole('button', { name: 'Allow' }).click()
  await asking.getByText('Now click “Yes, they match” on macbook.').waitFor()
  await page.waitForFunction(() => window.__remote.answered)
  check('after Allow it says that the other computer’s person is asked too', (await page.evaluate(() => window.__remote.answered.allow)) === true && (await asking.getByRole('button').count()) === 0 && (await page.evaluate(() => document.activeElement?.matches('.pair-dialog'))))
  await page.evaluate(() => window.__remote.emit(window.__remote.pairing, { type: 'request', request: 'r2', name: 'other', words: 'river suitcase' }))
  const second = page.getByRole('alertdialog', { name: 'other wants to open your files' })
  await second.waitFor()
  check('another computer can’t be allowed meanwhile', await second.getByRole('button', { name: 'Allow' }).isDisabled())
  await picture('remote-pairing-allowed', '.pair-dialog')
  await page.evaluate(() => window.__remote.emit(window.__remote.pairing, { type: 'gone', request: 'r1' }))
  await asking.waitFor({ state: 'detached' })
  check('a computer that stops waiting isn’t asked about any more, and the code is free again', await second.getByRole('button', { name: 'Allow' }).isEnabled())
  // It hears that a request is over before Allow has returned.
  await page.evaluate(() => (window.__remote.hold = true))
  await second.getByRole('button', { name: 'Allow' }).click()
  await page.waitForFunction(() => window.__remote.release)
  await page.evaluate(() => {
    const { emit, pairing } = window.__remote
    emit(pairing, { type: 'gone', request: 'r2' })
    emit(pairing, { type: 'request', request: 'r3', name: 'third', words: 'acorn fence' })
  })
  const third = page.getByRole('alertdialog', { name: 'third wants to open your files' })
  await third.waitFor()
  await page.evaluate(() => {
    window.__remote.hold = false
    window.__remote.release()
  })
  await page.waitForTimeout(50)
  check('a request that ended while it was being allowed doesn’t hold up the next', await third.getByRole('button', { name: 'Allow' }).isEnabled())
  await page.getByRole('button', { name: 'Cancel' }).click()
  await page.waitForFunction(() => window.__remote.stopped)
  check('closing it stops that code and no other', await page.evaluate(() => !!window.__remote.showing && window.__remote.stopped === window.__remote.showing))
  await page.getByRole('button', { name: 'Enter a code' }).click()
  const enter = async () => {
    await page.locator('.pair-dialog input').fill('123 456')
    await page.keyboard.press('Enter')
    await page.waitForFunction(() => window.__remote.words)
    await page.evaluate(() => window.__remote.words('lemon tornado'))
  }
  await enter()
  const compare = page.getByRole('dialog', { name: 'Do both computers show these words?' })
  await compare.waitFor()
  const said = await compare.evaluate((d) => ({ focus: document.activeElement === d, words: document.getElementById(d.getAttribute('aria-describedby'))?.innerText }))
  check('the computer that entered the code asks its person too, with the focus on neither answer', said.focus && /lemon tornado/.test(said.words), JSON.stringify(said))
  await page.keyboard.press('Enter')
  check('pressing Enter again agrees to nothing', (await page.evaluate(() => window.__remote.agreed ?? null)) === null && (await compare.isVisible()))
  await picture('remote-pairing-words', '.pair-dialog')
  await page.evaluate(() => Object.assign(window.__remote, { cancelled: null, words: null, refused: window.__remote.attempt }))
  await compare.getByRole('button', { name: 'No', exact: true }).click()
  await page.waitForFunction(() => window.__remote.cancelled === window.__remote.attempt && !document.querySelector('.pair-dialog'))
  check('No stops the pairing', (await page.evaluate(() => window.__remote.agreed ?? null)) === null)
  await page.getByRole('button', { name: 'Enter a code' }).click()
  await enter()
  await compare.getByRole('button', { name: 'Yes, they match' }).click()
  const wait = page.getByRole('dialog', { name: 'Waiting for the other computer…' })
  await wait.waitFor()
  await page.waitForFunction(() => window.__remote.agreed)
  const waits = await wait.evaluate((d) => ({ agreed: window.__remote.agreed, attempt: window.__remote.attempt, refused: window.__remote.refused, focus: document.activeElement === d, text: d.innerText }))
  check('Yes agrees for this attempt, and waits for the other computer', waits.agreed === waits.attempt && waits.attempt !== waits.refused && waits.focus && /lemon tornado\s+Click Allow on the other computer\./.test(waits.text), JSON.stringify(waits))
  await picture('remote-pairing-agreed', '.pair-dialog')
  await page.evaluate(() => window.__remote.allow())
  await page.locator('.pair-dialog').waitFor({ state: 'detached' })
  check('entering another computer’s code adds it', (await page.evaluate(() => window.__remote.joined)) === '123456')
} catch (err) {
  check('run finished', false, String(err?.stack ?? err))
} finally {
  await done(browser, logs)
}
