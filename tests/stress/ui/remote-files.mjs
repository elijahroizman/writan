// Files on the person's paired computers (src/lib/remote.ts): the folder sidebar lists a paired
// computer and its shared folder, the folder opens like a local one, a file opens in a tab and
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
  const remote = (window.__remote = { allFolders: true, writes: [], sent: [], told: [], bridge: null, pairing: null, index: new Map(), files })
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
        return { name: 'prodesk', allFolders: remote.allFolders, folders: ['/home/eli/notes'], machines: [{ id, name: 'bbb' }] }
      case 'remote_share_all':
        remote.allFolders = args.all
        return { name: 'prodesk', allFolders: remote.allFolders, folders: ['/home/eli/notes'], machines: [{ id, name: 'bbb' }] }
      case 'remote_folders':
        return [{ name: 'reports', path: `remote:${id}:/home/eli/reports` }]
      case 'remote_pair_show':
        remote.pairing = args.events
        return { code: '482913' }
      case 'remote_pair_stop':
      case 'remote_pair_answer':
        return null
      case 'remote_tailnet_offers':
        return [{ name: 'macbook', invite: 'writan-pair://x' }]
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
  // The sidebar shows the computers even with no folder open.
  const computers = page.locator('.explorer-computers')
  await computers.waitFor()
  check('the sidebar lists the paired computer', (await computers.textContent())?.includes('bbb'))
  await computers.getByRole('treeitem', { name: 'bbb' }).click()
  const folder = computers.getByRole('treeitem', { name: 'reports' })
  await folder.waitFor()
  check('expanding it lists its shared folder', true)
  await folder.click()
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

  // Settings › Other computers shows the folders and a pairing code.
  await page.keyboard.press('Control+Comma')
  await page.getByRole('button', { name: /Other computers/ }).first().click()
  await page.waitForSelector('text=Add a computer')
  await picture('remote-settings', '.settings-column')
  const settingsText = async () => (await page.locator('.settings-column').textContent()) ?? ''
  check('Settings shares all folders by default', (await page.getByRole('radio', { name: 'All folders' }).getAttribute('aria-checked')) === 'true')
  check('and says the paired computer can open the home folder', (await settingsText()).includes('every folder in your home folder') && (await settingsText()).includes('bbb'))
  check('without listing chosen folders', !(await settingsText()).includes('~/notes'))
  await page.getByRole('radio', { name: 'Chosen folders' }).click()
  await page.waitForSelector('.settings-column >> text=~/notes')
  await picture('remote-settings-chosen', '.settings-column')
  check('Chosen folders lists the shared folder and can add one', (await page.getByRole('button', { name: /Add folder/ }).count()) === 1)
  await page.getByRole('radio', { name: 'All folders' }).click()
  await page.waitForFunction(() => !document.querySelector('.settings-column')?.textContent?.includes('~/notes'))
  check('and All folders shares them all again', await page.evaluate(() => window.__remote.allFolders === true))
  await page.getByRole('button', { name: 'Add a computer' }).click()
  await page.waitForSelector('.pair-dialog .share-code-digits')
  check('Add a computer shows this computer’s code', (await page.locator('.pair-dialog .share-code-digits').textContent()) === '482913')
  check('and how a server pairs', ((await page.locator('.pair-dialog').textContent()) ?? '').includes('writan pair 482913'))
  await page.waitForSelector('.pair-dialog >> text=macbook')
  check('and the Writans on the tailnet', true)
  await page.evaluate(() => window.__remote.emit(window.__remote.pairing, { type: 'request', request: 'r1', name: 'bbb' }))
  await page.waitForSelector('.pair-dialog >> text=wants to pair')
  await picture('remote-pairing', '.pair-dialog')
  check('a request to pair asks first', (await page.locator('.pair-dialog').getByRole('button', { name: 'Allow' }).count()) === 1)
} catch (err) {
  check('run finished', false, String(err?.stack ?? err))
} finally {
  await done(browser, logs)
}
