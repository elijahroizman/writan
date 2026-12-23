// Servers reached with ssh (src/lib/servers.ts, src/components/Servers.tsx): adding one from the
// ssh settings, ssh's questions, a failure with Retry, Open from another computer, the sidebar (which
// never has the computers or a server's whole home folder), a file another program saves,
// and an agent on the server. The app's commands are faked here; `cargo test over_ssh` runs the real ssh.
import { fileURLToPath } from 'node:url'
import { join } from 'node:path'
import { launch, start, check, done, shot } from './harness.mjs'

const ID = 's123456789'
const HOME = '/home/eli'
const DOCX = fileURLToPath(new URL('../samples/table-content-controls.docx', import.meta.url))
const init = ({ id, home, docx }) => {
  localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: true, delay: 1, kinds: {} } }))
  const real = window.__TAURI_INTERNALS__.invoke
  const text = (s) => new TextEncoder().encode(s)
  const dir = `${home}/reports`
  const files = new Map([[`${dir}/notes.md`, text('# Notes\n\nFirst version\n')]])
  const f = (window.__ssh = { files, machines: [], answers: [], watched: [], events: null, index: 0, add: null, offline: false, hosts: ['bbb', 'nas'], bridge: null, told: [], sent: [] })
  // A start with the server away, and its folder in the sidebar from last time.
  if (localStorage.getItem('test.away')) {
    f.offline = true
    f.machines = [{ id, name: 'bbb', kind: 'ssh' }]
  }
  f.emit = (message) => window[`_${f.events.id}`]?.({ message, index: f.index++ })
  const sha = async (b) => [...new Uint8Array(await crypto.subtle.digest('SHA-256', b))].map((x) => x.toString(16).padStart(2, '0')).join('')
  f.saveElsewhere = async (path, s) => {
    files.set(path, text(s))
    f.emit({ type: 'changed', path: `remote:${id}:${path}`, sha256: await sha(text(s)) })
  }
  const down = () => { if (f.offline) throw '__WRITAN_OFFLINE__ssh: connect to host bbb port 22: No route to host' }
  window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
    const there = (p) => (typeof p === 'string' && p.startsWith('remote:') ? p.replace(/^remote:[^:]+:/, '') : null)
    const path = there(args?.path)
    if (path) {
      if (/^(list_dir|path_info|read_file)$/.test(cmd)) down()
      if (cmd === 'list_dir' && path === `${home}/clone`) { f.refused = (f.refused ?? 0) + 1; throw 'Couldn’t open the folder “clone”: Permission denied' }
      if (cmd === 'list_dir' && path === home) return ['.agents', 'clone', 'reports', 'toolchain'].map((name) => ({ name, path: `remote:${id}:${home}/${name}`, isDir: true }))
      if (cmd === 'list_dir') return [...files.keys()].map((p) => ({ name: p.split('/').pop(), path: `remote:${id}:${p}`, isDir: false }))
      if (cmd === 'path_info') return { exists: files.has(path) || path === dir || path === `${home}/plan.docx`, isDir: path === dir, size: 1, modifiedMs: 1 }
      if (cmd === 'read_file' && path.endsWith('.docx')) return (await fetch(window.__fake.fsUrl(docx))).arrayBuffer()
      if (cmd === 'read_file') return files.get(path).buffer.slice(0)
      if (cmd === 'history_list') return [{ id: 'v1', hash: 'x', time: Date.now(), size: 5, source: 'save' }]
    }
    const to = cmd === 'write_file' && there(decodeURIComponent(opts.headers['x-path']))
    if (to) {
      down()
      const expected = opts.headers['x-expected-sha256']
      const now = await sha(files.get(to))
      if (expected && expected !== now) throw `__WRITAN_CONFLICT__:${now}`
      files.set(to, new Uint8Array(args))
      return sha(new Uint8Array(args))
    }
    switch (cmd) {
      case 'remote_status': return { name: 'laptop', allFolders: true, folders: [], machines: f.machines }
      case 'remote_folders': down(); return [{ name: 'eli', path: `remote:${id}:${home}` }]
      case 'remote_documents': down(); return [...files.keys()].map((p) => ({ path: `remote:${id}:${p}`, modifiedMs: Date.now() - 7_200_000 }))
      case 'remote_events': f.events = args.events; return null
      case 'remote_watch': f.watched = args.paths; return null
      case 'remote_wake': f.wakes = (f.wakes ?? 0) + 1; return null
      case 'server_hosts': return f.hosts
      case 'server_answer': f.answers.push(args); return null
      case 'server_retry': f.retries = (f.retries ?? 0) + 1; down(); return null
      case 'remote_bridge': f.bridge = args.events; return null
      case 'remote_bridge_machines': f.told.push(args.machines); return null
      case 'remote_bridge_send': f.sent.push({ machine: args.machine, data: JSON.parse(args.data) }); return null
      case 'server_add':
        await new Promise((resolve, reject) => (f.add = { host: args.host, resolve, reject }))
        f.machines = [{ id, name: 'bbb', kind: 'ssh' }]
        return f.machines[0]
    }
    if (/^unsaved_/.test(cmd)) return cmd === 'unsaved_hold' ? true : null
    return real(cmd, args, opts)
  }
}

const { browser, page, logs } = await launch({ viewport: { width: 1280, height: 900 } })
const picture = (name, target) => (process.env.SHOTS ? shot(page, join(process.env.SHOTS, `${name}.png`), target) : null)
await page.addInitScript(init, { id: ID, home: HOME, docx: DOCX })
const text = (selector) => page.locator(selector).first().textContent()

try {
  await start(page)
  check('without a server, none of its code is loaded', !(await page.evaluate(() => window.__ssh.events)))
  await page.keyboard.press('Control+Comma')
  await page.getByRole('button', { name: /Other computers/ }).first().click()
  await page.getByRole('button', { name: 'Add a server' }).first().click()
  const dialog = page.locator('.server-dialog')
  await page.waitForFunction(() => window.__ssh.events)
  await dialog.getByRole('button', { name: 'nas' }).waitFor()
  check('it offers the hosts in the ssh settings', (await dialog.locator('.server-hosts button').count()) === 2)
  await picture('server-add', '.server-dialog')

  await dialog.getByRole('button', { name: 'bbb' }).click()
  await page.waitForFunction(() => window.__ssh.add)
  await page.evaluate(() => { const a = window.__ssh.add; window.__ssh.add = null; a.reject('ssh: Could not resolve hostname bbb: Name or service not known') })
  await dialog.getByRole('alert').waitFor()
  check('a failure shows what ssh said', (await dialog.getByRole('alert').textContent()) === 'ssh: Could not resolve hostname bbb: Name or service not known')
  await picture('server-add-failed', '.server-dialog')
  await dialog.getByRole('button', { name: 'Retry' }).click()
  await page.waitForFunction(() => window.__ssh.add?.host === 'bbb')

  // ssh asks two things on the way.
  await page.evaluate(() => window.__ssh.emit({ type: 'question', question: 'q1', host: 'bbb', kind: 'yesNo', text: 'The authenticity of host ‘bbb’ can’t be established.\nED25519 key fingerprint is SHA256:abc.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ' }))
  const ask = page.getByRole('dialog', { name: 'Connect to bbb?' })
  await ask.waitFor()
  check('a new server shows its fingerprint', /SHA256:abc/.test(await ask.textContent()) && !/yes\/no/.test(await ask.textContent()))
  await picture('server-new-host', '[aria-labelledby="ask-title"]')
  await ask.getByRole('button', { name: 'Connect' }).click()
  await page.evaluate(() => window.__ssh.emit({ type: 'question', question: 'q2', host: 'bbb', kind: 'secret', text: 'eli@bbb’s password: ' }))
  const secret = page.getByRole('dialog', { name: 'Sign in to bbb' })
  await secret.locator('input[type=password]').fill('hunter2')
  await page.keyboard.press('Enter')
  await secret.waitFor({ state: 'detached' })
  await page.waitForFunction(() => window.__ssh.answers.length === 2, null, { timeout: 5000 }).catch(() => {})
  const answers = await page.evaluate(() => window.__ssh.answers)
  check('the answers go to ssh', JSON.stringify(answers) === JSON.stringify([{ question: 'q1', answer: 'yes' }, { question: 'q2', answer: 'hunter2' }]), JSON.stringify(answers))
  const kept = await page.evaluate(() => JSON.stringify({ ...localStorage }) + document.documentElement.outerHTML)
  check('and the password stays nowhere', !kept.includes('hunter2'))
  await page.evaluate((id) => { window.__ssh.emit({ type: 'state', id, state: 'online' }); window.__ssh.add.resolve() }, ID)

  // Its documents show, and nothing of it is in the sidebar.
  const from = page.getByRole('dialog', { name: 'Open from another computer' })
  await from.getByText('Recently changed').waitFor()
  check('a new server’s documents show, and the sidebar stays as it was', (await page.locator('.explorer').count()) === 0)
  check('with the folders that have some, and the rest behind a button', (await from.getByRole('button', { name: /^reports$/ }).count()) === 1 && !(await from.textContent()).includes('toolchain'), await from.textContent())
  check('its home folder can’t go in the sidebar', (await from.getByRole('button', { name: 'Open this folder' }).count()) === 0)
  await picture('open-from', '.open-from')
  await from.getByRole('button', { name: 'Show all folders' }).click()
  check('which shows them, and the hidden ones last', /reports.*clone.*toolchain.*\.agents/.test(await from.locator('.open-from-list').innerText().then((t) => t.replace(/\s+/g, ' '))))
  await from.getByRole('button', { name: /^clone$/ }).click()
  await from.getByRole('alert').waitFor()
  await page.waitForTimeout(300)
  check('a folder the server won’t open says why, once', /Permission denied/.test(await from.textContent()) && !/Can’t reach/.test(await from.textContent()) && (await page.evaluate(() => window.__ssh.refused)) === 1, await from.textContent())
  await from.getByRole('button', { name: 'Back' }).click()
  await from.getByRole('textbox').fill('nots')
  await from.getByRole('button', { name: /notes\.md/ }).waitFor()
  check('typing finds a document by name', (await from.locator('.open-from-list button').count()) === 1)
  await from.getByRole('textbox').fill('')
  await from.getByRole('button', { name: /^reports$/ }).click()
  await from.getByRole('button', { name: 'Open this folder' }).click()
  await page.waitForFunction(() => document.querySelector('.explorer-head .title')?.textContent === 'reports on bbb')
  check('one of its folders opens in the sidebar', true)
  await page.keyboard.press('Escape')
  await page.locator('.explorer-tree').first().getByRole('treeitem', { name: 'notes.md' }).click()
  await page.waitForFunction(() => document.querySelector('.view[data-active="true"]')?.textContent.includes('First version'))
  await page.waitForFunction((p) => window.__ssh.watched.join() === p, `remote:${ID}:${HOME}/reports/notes.md`)
  check('the server is told which files are open', true)

  // Another program saves it.
  await page.evaluate((p) => window.__ssh.saveElsewhere(p, '# Notes\n\nBy an agent\n'), `${HOME}/reports/notes.md`)
  await page.waitForFunction(() => document.querySelector('.view[data-active="true"]')?.textContent.includes('By an agent'))
  check('a tab with nothing unsaved shows the new version', true)

  // The connection drops while typing, and comes back.
  await page.evaluate((id) => { window.__ssh.offline = true; window.__ssh.emit({ type: 'state', id, state: 'offline', error: 'Timeout, server bbb not responding.' }) }, ID)
  await page.evaluate(() => window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId)?.viewMode?.('write'))
  await page.locator('.view[data-active="true"] .cm-content').click()
  await page.keyboard.press('Control+End')
  await page.keyboard.type('typed offline')
  await page.waitForSelector('.autosave-chip.error')
  const chip = await page.locator('.autosave-chip').first().getAttribute('title')
  check('the failed save says what ssh said', /No route to host/.test(chip) && !/__WRITAN/.test(chip), chip)
  const away = page.locator('.explorer .server-trouble')
  await away.waitFor()
  check('the sidebar says why, with Retry', /Can’t reach bbb/.test(await away.textContent()) && /not responding/.test(await away.textContent()) && (await away.getByRole('button', { name: 'Retry' }).count()) === 1)
  await picture('server-offline', '.explorer')
  await page.evaluate((id) => { window.__ssh.offline = false; window.__ssh.emit({ type: 'state', id, state: 'online' }) }, ID)
  await page.waitForFunction((p) => new TextDecoder().decode(window.__ssh.files.get(p)).includes('typed offline'), `${HOME}/reports/notes.md`, { timeout: 5000 })
  check('what was typed is saved as soon as the server is back', true)

  // The view stays as it was when another program saves the file.
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.every((t) => !t.dirty))
  await page.evaluate((p) => window.__ssh.saveElsewhere(p, '# Notes\n\nBy another agent\n'), `${HOME}/reports/notes.md`)
  await page.waitForFunction(() => document.querySelector('.view[data-active="true"] .cm-content')?.textContent.includes('By another agent'))
  check('Edit source stays when the file changes', await page.locator('.view[data-active="true"] .cm-content').isVisible())
  await page.locator('.view[data-active="true"] .cm-content').click()

  // A tab with unsaved edits is left alone when the file changes.
  await page.evaluate(() => (window.__ssh.offline = true))
  await page.keyboard.type(' mine')
  await page.evaluate((p) => window.__ssh.saveElsewhere(p, 'theirs'), `${HOME}/reports/notes.md`)
  await page.waitForTimeout(500)
  check('unsaved edits aren’t replaced', (await page.locator('.view[data-active="true"] .cm-content').textContent()).includes('mine'))

  await page.evaluate((p) => window.__ssh.emit({ type: 'progress', path: p, done: 5e6, total: 2e7 }), `remote:${ID}:${HOME}/reports/big.pdf`)
  check('a big file shows how far it is', (await text('.server-transfers')).includes('big.pdf'))
  await page.evaluate((p) => window.__ssh.emit({ type: 'progress', path: p, done: 2e7, total: 2e7 }), `remote:${ID}:${HOME}/reports/big.pdf`)
  await page.locator('.server-transfers').waitFor({ state: 'detached' })

  // An agent on the server works in the documents opened from it, and in no others.
  await page.evaluate((id) => { window.__ssh.offline = false; window.__ssh.emit({ type: 'state', id, state: 'online' }) }, ID)
  await page.waitForFunction((id) => window.__ssh.bridge && window.__ssh.told.at(-1)?.join() === id, ID)
  check('agents on a server can reach the page while it has a file from there', true)
  let calls = 0
  const agent = async (name, args = {}) => {
    const call = ++calls
    // It says it's on another computer, which only the connection can say.
    const data = JSON.stringify({ t: 'call', id: call, session: 's1', agent: null, client: 'claude-code', local: true, machine: 'other', method: 'tools/call', params: { name, arguments: args } })
    await page.evaluate(({ id, data }) => { const f = window.__ssh; f.calls ??= 0; window[`_${f.bridge.id}`]({ message: { machine: id, data }, index: f.calls++ }) }, { id: ID, data })
    const answered = await page.waitForFunction((call) => window.__ssh.sent.find((s) => s.data.t === 'result' && s.data.id === call), call, { timeout: 20000 })
    const { machine, data: { result } } = await answered.jsonValue()
    return machine === ID ? result.content[0].text : `answered ${machine}`
  }
  await page.evaluate((docx) => window.__workspace.useWorkspace.getState().openPaths([docx]), DOCX)
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.some((t) => t.kind === 'docx'))
  const none = await agent('list_documents')
  check('it doesn’t see this computer’s documents', !none.includes('table-content-controls'), none)
  const opened = await agent('open_document', { path: `${HOME}/plan.docx` })
  check('it opens a document by its path on the server', /Opened “plan/.test(opened), opened)
  const paths = await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.map((t) => t.path))
  check('which opens from the server', paths.includes(`remote:${ID}:${HOME}/plan.docx`), paths.join())
  const listed = await agent('list_documents')
  check('and then lists it', listed.includes('plan') && !listed.includes('table-content-controls'), listed)
  const localId = await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.path?.endsWith('table-content-controls.docx')).id)
  const refused = await agent('read_document', { document: localId })
  check('it can’t read this computer’s document by id', /No document/.test(refused), refused)

  // A folder that was empty isn't known to be, once the server's away.
  await page.evaluate(() => {
    window.__kept = [...window.__ssh.files]
    window.__ssh.files.clear()
  })
  const listing = page.locator('.explorer-tree').first()
  const refresh = async () => {
    await page.getByRole('button', { name: 'Folder options' }).click()
    await page.getByRole('menuitem', { name: 'Refresh' }).click()
  }
  await refresh()
  // Nor one with only files that Writan doesn't list.
  for (const [what, files] of [['an empty folder', []], ['a folder without documents', [`${HOME}/reports/data.bin`]]]) {
    await page.evaluate(({ id, files }) => {
      window.__ssh.offline = false
      window.__ssh.emit({ type: 'state', id, state: 'online' })
      window.__ssh.files.clear()
      for (const f of files) window.__ssh.files.set(f, new Uint8Array(1))
    }, { id: ID, files })
    await refresh()
    await listing.getByText('No documents in this folder.').waitFor()
    await page.evaluate(() => (window.__ssh.offline = true))
    await refresh()
    check(`${what} isn’t called empty when it can’t be read again`, await page.locator('.explorer').getByText('Can’t reach bbb').first().waitFor({ timeout: 3000 }).then(() => true, () => false), await listing.textContent())
  }

  // Started while the server is away, the sidebar doesn't call its folder empty, and fills once it's back.
  await page.evaluate(() => localStorage.setItem('test.away', '1'))
  await page.reload()
  await page.waitForFunction(() => window.__ssh?.events)
  const tree = page.locator('.explorer-tree').first()
  await tree.locator('.explorer-empty').waitFor()
  check('a folder on a server that’s away isn’t called empty', /Can’t reach bbb/.test(await tree.textContent()), await tree.textContent())
  await page.evaluate((id) => { window.__ssh.offline = false; window.__ssh.emit({ type: 'state', id, state: 'online' }) }, ID)
  await tree.getByRole('treeitem', { name: 'notes.md' }).waitFor({ timeout: 5000 }).catch(() => {})
  check('and shows its files once it’s back', (await tree.textContent()).includes('notes.md'), await tree.textContent())
  check('servers are connected at the start, without a file open from one', await page.evaluate(() => window.__ssh.wakes > 0))

  // Away, Open from another computer says why, and goes on by itself once it's back.
  await page.evaluate((id) => { window.__ssh.offline = true; window.__ssh.emit({ type: 'state', id, state: 'offline', error: 'No route to host' }) }, ID)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().activate('home'))
  await page.getByRole('button', { name: 'Open from another computer…' }).click()
  await from.locator('.server-trouble').waitFor()
  check('a server that’s away says why there too', /No route to host/.test(await from.textContent()))
  check('and its name is dimmed', (await from.getByRole('tab', { name: 'bbb' }).getAttribute('title')) === 'Can’t be reached')
  await page.evaluate((id) => { window.__ssh.offline = false; window.__ssh.emit({ type: 'state', id, state: 'online' }) }, ID)
  await from.getByText('Recently changed').waitFor()
  check('and shows its documents once it’s back', true)
  await page.keyboard.press('Escape')

  // A failed save marks it offline though the connection may be there: Retry says that it is.
  await page.evaluate((id) => window.__ssh.emit({ type: 'state', id, state: 'offline', error: 'x' }), ID)
  await away.getByRole('button', { name: 'Retry' }).click()
  await away.waitFor({ state: 'detached' })
  check('Retry clears it when the server was there all along', true)

  // Before 1.2, adding a server put its home folder in the sidebar and in Recent.
  await page.evaluate((root) => {
    const saved = JSON.parse(localStorage.getItem('workspace.folder'))
    localStorage.setItem('workspace.folder', JSON.stringify({ ...saved, root, recent: [{ path: root, openedAt: Date.now() }, ...saved.recent] }))
  }, `remote:${ID}:${HOME}`)
  await page.reload()
  await page.waitForFunction(() => window.__ssh?.events)
  await page.locator('.recent-name', { hasText: 'reports on bbb' }).waitFor()
  check('a home folder kept from before is gone from both', (await page.locator('.explorer').count()) === 0 && !(await page.locator('.recent-name').allTextContents()).includes('eli on bbb'))
} catch (err) {
  check('run finished', false, String(err?.stack ?? err))
} finally {
  await done(browser, logs)
}
