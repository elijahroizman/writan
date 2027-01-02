// “Let agents in” in a tab's menu, turned off for one document: agents' tools, Ask at the caret, names for
// new documents and pictures of the window all leave it out, and it stays so when it's renamed, saved
// somewhere else, copied or brought back after a crash. Sharing it is in agents-kept-out-shared.mjs.
// SHOTS=dir saves screenshots.
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { launch, start, open, check, crash, done, settled, shot } from './harness.mjs'

const sample = readFileSync(resolve(import.meta.dirname, '../samples/S2-docx-css-font-names.docx')).toString('base64')
const PICTURES = ['letter-page.png', 'letter-page-2.png'].map((name) => resolve('/work', name))
const picture = readFileSync(resolve(import.meta.dirname, '../../fixtures/ocr/letter-page.png')).toString('base64')
const SECRET = '/work/Secret.docx'
const OPEN = '/work/Open.docx'

const { browser, page, logs } = await launch({
  viewport: { width: 1100, height: 760 },
  initArg: [[[sample, [SECRET, OPEN, '/other/Elsewhere.docx']], [picture, PICTURES]], SECRET],
  init: ([files, secret]) => {
    // On disk, also after a reload.
    for (const [b64, paths] of files) for (const path of paths) window.__fake.files.set(path, Uint8Array.from(atob(b64), (c) => c.charCodeAt(0)))
    window.__fake.links.set('/work/Link.docx', secret)
    // The same file, as a mapped drive or a linked folder gives it.
    window.__fake.links.set('/mapped/Secret.docx', secret)
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false } }))
    localStorage.getItem('workspace.provider') ?? localStorage.setItem('workspace.provider', 'claude')
    window.__asked = []
    window.__askNative = {
      listen: async () => {},
      invoke: async (cmd, args) => {
        if (cmd === 'agents_installed') return { mcp: false, present: true }
        if (cmd === 'agents_ask') window.__asked.push(args.prompt)
        return 'NONE'
      },
    }
    // What's in the window each time an agent gets a picture of it, and what the person does meanwhile.
    window.__pictured = []
    window.__meanwhile = null
    // How long comparing two files takes, as on a drive that's slow to answer.
    window.__compare = 0
    const real = window.__TAURI_INTERNALS__.invoke
    window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
      if (cmd === 'same_file' && window.__compare) await new Promise((r) => setTimeout(r, window.__compare))
      if (cmd === 'window_snapshot') {
        await window.__meanwhile?.()
        window.__pictured.push({
          previews: [...document.querySelectorAll('.recent-thumb')].map((t) => !!t.querySelector('img')),
          behind: [...document.querySelectorAll('.view[data-active="false"]')].map((v) => getComputedStyle(v).opacity),
        })
      }
      return real(cmd, args, opts)
    }
  },
})

/** What a tool answers an agent on this computer. */
const tool = (name, args = {}) =>
  page.evaluate(
    async ([name, args]) => {
      const { AgentSession, runTool } = await window.__loadAgentToolsTestApi()
      window.__agent ??= new AgentSession({ id: 'claude', name: 'Claude' })
      return runTool(window.__agent, name, args, true).then(
        (a) => ({ text: a.text, pictures: a.pictures?.length ?? 0 }),
        (e) => ({ error: e.message }),
      )
    },
    [name, args],
  )
const ws = (f, arg) => page.evaluate(`(${f})(window.__workspace.useWorkspace.getState(), ${JSON.stringify(arg)})`)
const activate = (id) => ws((s, id) => s.activate(id), id)
const active = () => ws((s) => s.activeId)
const idOf = (path) => ws((s, path) => s.tabs.find((t) => t.path === path)?.id, path)
const item = page.getByRole('menuitemcheckbox', { name: 'Let agents in' })
const menu = (name) => page.locator('.tab', { has: page.getByText(name, { exact: true }) }).first().click({ button: 'right' })
const closeMenu = async () => {
  await page.keyboard.press('Escape')
  await page.getByRole('menu').waitFor({ state: 'hidden' })
}
const toggle = async (name) => {
  await menu(name)
  await item.click()
  await page.getByRole('menu').waitFor({ state: 'hidden' })
}
page.setDefaultTimeout(8000)
const REFUSED = 'Your person doesn’t let agents into this document.'

try {
  await start(page)
  await open(page, [OPEN])
  await open(page, [SECRET])
  await page.locator('.view[data-active="true"] .docx-pages').waitFor()
  const [secret, other] = [await idOf(SECRET), await idOf(OPEN)]

  // The menu
  check('agents are let into every document at first', (await tool('list_documents')).text.includes('Secret.docx'))
  await menu('Secret')
  check('the tab’s menu says so', (await item.getAttribute('aria-checked')) === 'true')
  if (process.env.SHOTS) await shot(page, `${process.env.SHOTS}/menu-on.png`, page.getByRole('menu'))
  await item.click()
  await menu('Secret')
  check('a click keeps them out of this one', (await item.getAttribute('aria-checked')) === 'false')
  if (process.env.SHOTS) {
    await shot(page, `${process.env.SHOTS}/menu-off.png`, page.getByRole('menu'))
    await ws((s) => s.setThemeMode('dark'))
    await shot(page, `${process.env.SHOTS}/menu-off-dark.png`, page.getByRole('menu'))
    await ws((s) => s.setThemeMode('light'))
    await closeMenu()
    await page.setViewportSize({ width: 560, height: 480 })
    await menu('Secret')
    await shot(page, `${process.env.SHOTS}/menu-off-small.png`)
    await page.setViewportSize({ width: 1100, height: 760 })
  }
  await closeMenu()
  // In the app the menu is the system's own, here a stand-in that picks the item.
  await page.evaluate(() => {
    const drawn = window.__TAURI_INTERNALS__.invoke
    window.__shown = []
    window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
      if (cmd !== 'popup_menu') return drawn(cmd, args, opts)
      const at = args.items.findIndex((i) => i.label === 'Let agents in')
      window.__shown.push(args.items[at].checked)
      if (window.__shown.length === 3) window.__TAURI_INTERNALS__.invoke = drawn
      else window.__menuPicked(at)
      return { shown: true }
    }
  })
  for (let i = 1; i <= 3; i++) {
    await menu('Secret')
    await page.waitForFunction((n) => window.__shown.length === n, i)
    await page.waitForTimeout(150)
  }
  check('the system’s menu has it too, and it works there', JSON.stringify(await page.evaluate(() => window.__shown)) === '[false,true,false]' && (await page.getByRole('menu').count()) === 0)
  check('nothing is written to the file', await page.evaluate(() => window.__fake.writes.length === 0))

  // Agents' tools
  const list = (await tool('list_documents')).text
  check('agents aren’t told of it, and are of the other', !list.includes('Secret') && list.includes('Open.docx'), list)
  for (const [name, args] of [['read_document'], ['view_document'], ['find_text', { text: 'a' }], ['replace_text', { find: 'a', replace: 'b' }], ['wait_for_changes', { seconds: 0 }], ['save_document'], ['list_documents'], ['check_document']]) {
    const r = await tool(name, { document: secret, ...args })
    check(`${name} is refused`, r.error === REFUSED, JSON.stringify(r))
  }
  for (const path of [SECRET, '/work/Link.docx']) check(`open_document is refused for ${path}`, (await tool('open_document', { path })).error === REFUSED)

  // Ask at the caret
  await page.keyboard.press('Control+J')
  await page.waitForTimeout(300)
  check('⌘J does nothing in it', (await page.getByRole('dialog', { name: 'Ask an agent' }).count()) === 0)
  await activate(other)
  await page.keyboard.press('Control+J')
  await page.getByRole('dialog', { name: 'Ask an agent' }).waitFor()
  check('and works in the other', true)
  // Kept out while the box is open, it closes.
  await page.evaluate(async (id) => {
    const tab = window.__workspace.useWorkspace.getState().tabs.find((t) => t.id === id)
    window.__workspace.letAgentsIn(tab, false)
  }, other)
  await page.getByRole('dialog', { name: 'Ask an agent' }).waitFor({ state: 'hidden' })
  await page.evaluate((id) => window.__workspace.letAgentsIn(window.__workspace.useWorkspace.getState().tabs.find((t) => t.id === id), true), other)

  // Pictures of the window
  const pictured = () => page.evaluate(() => window.__pictured.splice(0))
  const view = await tool('view_app')
  check('view_app shows the window while it’s behind, see-through', view.pictures === 1 && (await pictured())[0].behind.every((o) => o === '0'), JSON.stringify(view))
  check('and only for the picture', await page.evaluate(() => [...document.querySelectorAll('.view')].every((v) => !v.style.opacity)))
  await activate(secret)
  check('view_app is refused while it’s in front', (await tool('view_app')).error?.includes('on screen') && !(await pictured()).length)
  await activate(other)
  await ws((s, id) => s.splitWith(id), secret)
  await activate(other)
  check('and while it’s beside another', (await tool('view_app')).error?.includes('on screen') && !(await pictured()).length)
  await ws((s) => s.splitWith(null))
  await activate(other)
  await page.evaluate(([secret, other]) => {
    window.__meanwhile = () => {
      window.__workspace.useWorkspace.getState().activate(secret)
      window.__workspace.useWorkspace.getState().activate(other)
    }
  }, [secret, other])
  check('or came to the front for a moment meanwhile', (await tool('view_app')).error?.includes('on screen'))
  await page.evaluate(() => (window.__meanwhile = null))
  await pictured()
  await activate('home')
  await settled(() => page.locator('.recent-thumb img').count(), (n) => n === 2, 20_000)
  const before = await page.locator('.recent-thumb img').count()
  const home = await tool('view_app')
  const [{ previews }] = await pictured()
  check('Home’s picture of it isn’t shown to agents', before === 2 && home.pictures === 1 && previews.filter(Boolean).length === 1, JSON.stringify({ before, home, previews }))
  // One agent's is done while another's is being taken.
  await page.evaluate(() => {
    let first = true
    window.__meanwhile = () => new Promise((r) => setTimeout(r, first ? ((first = false), 0) : 600))
  })
  await Promise.all([tool('view_app'), tool('view_app')])
  await page.evaluate(() => (window.__meanwhile = null))
  const both = await pictured()
  check('nor when two look at once', both.length === 2 && both.every((p) => p.previews.filter(Boolean).length === 1), JSON.stringify(both))
  check('and is back after', (await settled(() => page.locator('.recent-thumb img').count(), (n) => n === 2)) === 2)

  // Pictures opened together are listed beside the one in front.
  await ws((s, paths) => s.openPaths(paths), PICTURES)
  await page.locator('.img-picture').first().waitFor()
  check('view_app shows pictures opened together', (await tool('view_app')).pictures === 1)
  await ws((s, path) => window.__workspace.letAgentsIn(s.tabs.find((t) => t.path === path), false), PICTURES[1])
  await activate(await idOf(PICTURES[0]))
  await pictured()
  check('and not when agents are kept out of one that’s listed', (await tool('view_app')).error?.includes('on screen') && !(await pictured()).length)
  await ws((s, path) => s.closeGroup(s.tabs.find((t) => t.path === path).group), PICTURES[0])

  // A dialog about it stays when an agent brings another tab to the front.
  await activate(secret)
  await menu('Secret')
  await page.getByRole('menuitem', { name: 'Version history…' }).click()
  const history = page.getByRole('dialog', { name: /[Vv]ersion/ }).first()
  await history.waitFor()
  await tool('open_document', { new: 'docx' })
  const made = await active()
  check('nor while its version history is open over another tab', made !== secret && (await history.isVisible()) && (await tool('view_app')).error?.includes('on screen') && !(await pictured()).length)
  await page.keyboard.press('Escape')
  await history.waitFor({ state: 'hidden' })
  await ws((s, id) => s.closeTab(id), made)

  // A workbook's cells, in the dialog that links to them and in a link
  const WORKBOOK = 'button[title="Link a live range or chart from an open Excel workbook"]'
  const cell = (text) => page.evaluate((text) => window.__book.run({ cmd: 'paste', sheet: 0, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text }), text)
  await ws((s) => s.newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  await page.evaluate(async () => (await window.__sheets.loadCommands(), (window.__book = window.__sheets)))
  const book = await active()
  await cell('first figure')
  await ws((s) => s.newDocument('docx'))
  const report = await active()
  await page.waitForFunction((id) => window.__workspace.getEditor(id), report)
  const front = page.locator('.view[data-active="true"]')
  const link = page.getByRole('dialog', { name: 'Link from Excel' })
  const keep = (id, on) => ws((s, [id, on]) => window.__workspace.letAgentsIn(s.tabs.find((t) => t.id === id), on), [id, on])
  const keepBook = (on) => keep(book, on)
  // With that one out, no dialog is shown at all.
  await keep(secret, true)
  await front.locator(WORKBOOK).click()
  await link.waitFor()
  check('view_app shows the dialog that links to a workbook', (await tool('view_app')).pictures === 1)
  await keepBook(false)
  await pictured()
  check('and not when agents are kept out of one it can list', (await tool('view_app')).error?.includes('on screen') && !(await pictured()).length)
  await keepBook(true)
  await link.locator('[data-testid="excel-link-range"]').fill('A1:A1')
  await link.locator('.dialog-actions .primary').click()
  await link.waitFor({ state: 'detached' })
  const pages = front.locator('.docx-pages')
  await pages.getByText('first figure').waitFor()
  await keepBook(false)
  await cell('second figure')
  await settled(() => page.getByText('Agents aren’t let into').count(), (n) => n > 0, 3000)
  check('a link doesn’t bring what’s typed in it into a document agents can read', !(await pages.innerText()).includes('second figure'))
  await keepBook(true)
  await cell('third figure')
  await pages.getByText('third figure').waitFor()
  check('and follows it again once they’re let in', true)
  // It's saved and closed while the first of two links updates, so the second would read its file.
  await page.evaluate(() => (window.__fake.savePath = '/work/Book.xlsx'))
  await ws((s, id) => s.save(id), book)
  await front.locator(WORKBOOK).click()
  await link.locator('[data-testid="excel-link-range"]').fill('A1:A1')
  await link.locator('.dialog-actions .primary').click()
  await link.waitFor({ state: 'detached' })
  await keepBook(false)
  await page.evaluate((id) => {
    const s = window.__workspace.useWorkspace.getState()
    window.__closed = false
    window.__book.ensureEvaluated = async () => {
      if (window.__closed) return
      window.__closed = true
      await s.save(id)
      await s.closeTab(id)
    }
  }, book)
  await cell('fourth figure')
  await settled(() => ws((s, id) => s.tabs.some((t) => t.id === id), book), (there) => !there)
  await page.waitForTimeout(1200)
  check('nor when the workbook closes meanwhile', (await page.evaluate(() => new TextDecoder().decode(window.__fake.files.get('/work/Book.xlsx')).length > 0)) && !(await pages.innerText()).includes('fourth figure'))
  await page.evaluate(([report, book]) => {
    for (const id of [report, book]) window.__workspace.useWorkspace.getState().markDirty(id, false)
  }, [report, book])
  await ws((s, id) => s.closeTab(id), report)
  await ws((s, id) => s.closeTab(id), book)
  await keep(secret, false)

  // The same file under another path
  await open(page, ['/mapped/Secret.docx'])
  const mapped = await active()
  check('it stays out when its file is opened by another path', mapped !== secret && (await tool('read_document', { document: mapped })).error === REFUSED)
  await toggle('Secret')
  check('and is let in under each of them', await settled(async () => (await tool('list_documents')).text, (t) => t.split('Secret.docx').length === 3).then((t) => t.split('Secret.docx').length === 3))
  await toggle('Secret')
  await settled(async () => (await tool('list_documents')).text, (t) => !t.includes('Secret'))
  check('and kept out under each', (await tool('read_document', { document: secret })).error === REFUSED && (await tool('read_document', { document: mapped })).error === REFUSED)
  // A slow comparison from before doesn't undo a later choice, on either path.
  const compare = (ms) => page.evaluate((ms) => (window.__compare = ms), ms)
  const isOut = async (id) => (await tool('read_document', { document: id })).error === REFUSED
  await compare(1500)
  await toggle('Secret')
  await compare(0)
  await toggle('Secret')
  await page.waitForTimeout(1800)
  check('kept out again right after, it stays out under each', (await isOut(secret)) && (await isOut(mapped)))
  // The other tab closes while its file is compared.
  await toggle('Secret')
  await settled(async () => (await tool('list_documents')).text, (t) => t.split('Secret.docx').length === 3)
  await compare(1000)
  await toggle('Secret')
  await ws((s, id) => s.closeTab(id), mapped)
  await page.waitForTimeout(1300)
  await compare(0)
  const empty = await tool('replace_text', { document: other, find: 'not in it', replace: '' })
  check('closing the other tab meanwhile leaves other documents alone', (await isOut(secret)) && empty.error !== REFUSED, JSON.stringify(empty))

  // It follows the document
  await ws((s, path) => s.rename({ path }, 'Hidden'), SECRET)
  check('a renamed document stays out', (await tool('read_document', { document: secret })).error === REFUSED && (await tool('open_document', { path: '/work/Hidden.docx' })).error === REFUSED)
  await activate(secret)
  await page.evaluate(() => (window.__fake.savePath = '/other/Elsewhere.docx'))
  await ws((s, id) => s.save(id, { saveAs: true }), secret)
  check('so does one saved somewhere else, and where it was', (await idOf('/other/Elsewhere.docx')) === secret && (await tool('read_document', { document: secret })).error === REFUSED && (await tool('open_document', { path: '/work/Hidden.docx' })).error === REFUSED)
  await ws((s, id) => s.duplicateTab(id), secret)
  check('and a copy of its tab', (await tool('read_document', { document: await active() })).error === REFUSED)
  await ws((s, id) => s.closeTab(id), await active())

  // Names for new documents
  const write = async (n) => {
    await page.locator('.view[data-active="true"] .cm-content').click()
    await page.keyboard.insertText(` ${Array.from({ length: n }, (_, i) => `word${i}`).join(' ')}`)
  }
  await ws((s) => s.newDocument('txt'))
  const draft = await active()
  await toggle('Untitled Text')
  await write(90)
  await page.waitForTimeout(3600)
  check('a new document that agents are kept out of isn’t sent for a name', (await page.evaluate(() => window.__asked.length)) === 0)

  // A crash
  await crash(page)
  await page.waitForFunction(() => window.__workspace?.useWorkspace.getState().tabs.length >= 3)
  await settled(() => ws((s) => s.tabs.some((t) => t.recovered)), (ok) => ok)
  const back = await ws((s) => s.tabs.find((t) => t.recovered)?.id)
  check('it comes back after a crash with its choice', !!back && back !== draft && (await tool('read_document', { document: back })).error === REFUSED)
  const again = await idOf('/other/Elsewhere.docx')
  check('and so does one with a file', (await tool('read_document', { document: again })).error === REFUSED && (await tool('list_documents')).text.includes('Open.docx'))

  // Letting them in again
  await activate(back)
  await toggle('Untitled Text')
  await write(5)
  await page.waitForFunction(() => window.__asked.length === 1, null, { timeout: 8000 })
  check('let in again, it’s sent for a name', true)
  await toggle('Elsewhere')
  check('and agents are told of a document again', (await tool('list_documents')).text.includes('Elsewhere.docx'))

  // With nothing to keep out there's no item.
  await page.evaluate(() => {
    window.__ai.useAi.setState({ agents: false })
    window.__ask.choose(null)
  })
  await menu('Elsewhere')
  await page.getByRole('menuitem', { name: 'Duplicate tab' }).waitFor()
  check('without agents or a provider the menu doesn’t have it', (await item.count()) === 0)
  if (process.env.SHOTS) await shot(page, `${process.env.SHOTS}/menu-without.png`, page.getByRole('menu'))
  await closeMenu()
  // But the owner does while someone else has the document, as on their own computer.
  await page.evaluate((id) => window.__collab.useCollab.setState({ [id]: { role: 'guest', own: true, status: 'live', you: null, invite: null, code: null, addresses: [], peers: [], message: null } }), again)
  await menu('Elsewhere')
  await page.getByRole('menuitem', { name: 'Duplicate tab' }).waitFor()
  check('with someone else having it for its owner, the owner’s does', (await item.count()) === 1)
  await closeMenu()
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}
await done(browser, logs)
