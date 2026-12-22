// A guest whose connection is down when Writan quits, or crashes: what they typed is kept, and
// comes back as an unsaved copy of their own that isn't shared, in Word, PowerPoint and Excel.
//
// Only what hasn't reached the person sharing is kept: not a document whose changes went while the
// question was open, nor, for Install and restart, the others' documents next to it.
//
// The app's Rust side is faked, and so is following someone's document: the tab only looks as it
// does after the connection dropped.
import { launch, start, check, done, settled } from './harness.mjs'

const { browser, page, logs } = await launch()
const ws = (f, arg) => page.evaluate(f, arg)
const kinds = {
  docx: {
    make: /New document/,
    ready: () => !!window.__docxEditor,
    type: (w) => window.__docxEditor.run({ cmd: 'insertText', text: `${w} ` }),
    read: () => document.querySelector('.docx-pages')?.innerText ?? '',
  },
  pptx: {
    make: /New presentation/,
    ready: () => window.__slides?.slides?.length >= 1,
    type: (w) => window.__slides.run({ cmd: 'notes', index: 0, text: `${window.__slides.slides[0].notes ?? ''}${w} ` }),
    read: () => window.__slides?.slides?.[0]?.notes ?? '',
  },
  xlsx: {
    make: /New workbook/,
    ready: () => !!window.__sheets,
    type: (w) => window.__sheets.run({ cmd: 'input', sheet: 0, row: w === 'one' ? 0 : 1, col: 0, text: w }),
    read: () => (window.__sheets ? [0, 1].map((r) => JSON.parse(window.__sheets.doc.cell(0, r, 0)).display).join(' ') : ''),
  },
}
const tabs = () => ws(() => window.__workspace.useWorkspace.getState().tabs.map((t) => ({ title: t.title, path: t.path, dirty: t.dirty })))
const quits = () => ws(() => window.__fake.calls.filter((c) => (Array.isArray(c) ? c[0] : c) === 'quit_app').length)

try {
  await start(page)
  for (const [kind, { make, ready, type, read }] of Object.entries(kinds)) {
    for (const how of ['quits', 'crashes']) {
      await page.getByRole('button', { name: make }).first().click()
      await page.waitForFunction(ready)
      await ws(() => {
        const id = window.__workspace.useWorkspace.getState().activeId
        window.__collab.useCollab.setState({ [id]: { role: 'guest', status: 'connecting', you: null, invite: null, code: null, addresses: [], peers: [{ client: 'h', name: 'Sam', color: '#f00', host: true }], message: 'Lost the connection to Sam.' } })
      })
      await ws(type, 'one')
      if (how === 'crashes') await page.waitForTimeout(1500)
      await ws(type, 'two')
      if (how === 'quits') {
        const quit = () => ws(() => window.__fake.emit('menu', 'quit'))
        await quit()
        const ask = page.locator('.dialog').filter({ hasText: 'Quit before Sam has your last changes?' })
        await ask.waitFor()
        const text = await ask.innerText()
        check(`${kind}: quitting says what happens to it`, /keeps your copy of “.+”, with everything you typed, and opens it again next time/.test(text) && text.includes('isn’t added to Sam’s'), text)
        await ask.getByRole('button', { name: 'Cancel' }).click()
        await page.waitForTimeout(100)
        check(`${kind}: Cancel doesn’t quit`, (await quits()) === 0)
        await quit()
        await ask.getByRole('button', { name: 'Quit', exact: true }).click()
        check(`${kind}: Quit does`, (await settled(quits, (n) => n === 1)) === 1)
      } else await page.waitForTimeout(1500)
      await page.reload()
      await page.waitForFunction(() => window.__workspace?.useWorkspace.getState().tabs.length === 1)
      const [tab] = await tabs()
      check(`${kind}: once it ${how}, a copy comes back that says it’s theirs`, / \(your copy\)$/.test(tab.title) && !tab.path && tab.dirty, JSON.stringify(tab))
      check(`${kind}: not shared`, await ws(() => !Object.keys(window.__collab?.useCollab.getState() ?? {}).length))
      await ws(() => window.__workspace.useWorkspace.getState().activate(window.__workspace.useWorkspace.getState().tabs[0].id))
      await page.waitForFunction(ready)
      const back = await settled(() => ws(read), (t) => t.includes('one') && t.includes('two'))
      check(`${kind}: with everything they typed`, back.includes('one') && back.includes('two'), back)
      // Its copy goes with it.
      await ws(() => void window.__workspace.useWorkspace.getState().closeTab(window.__workspace.useWorkspace.getState().tabs[0].id))
      await page.getByRole('button', { name: 'Don’t Save' }).click()
      check(`${kind}: and closing it is the end of it`, (await settled(tabs, (t) => !t.length)).length === 0)
      await page.waitForTimeout(200)
    }
  }

  // ── The connection comes back while the question is open, and everything goes.
  const guest = (page) => page.evaluate(() => {
    const id = window.__workspace.useWorkspace.getState().activeId
    window.__sent ??= new Set()
    // Also once the page's own is loaded.
    Object.defineProperty(window.__workspace.collabHooks, 'settled', { get: () => async (tab) => window.__sent.has(tab), set() {}, configurable: true })
    window.__collab.useCollab.setState({ [id]: { role: 'guest', status: 'connecting', you: null, invite: null, code: null, addresses: [], peers: [{ client: 'h', name: 'Sam', color: '#f00', host: true }], message: 'Lost the connection to Sam.' } })
    return id
  })
  const word = kinds.docx
  await page.getByRole('button', { name: word.make }).first().click()
  await page.waitForFunction(word.ready)
  const tab = await guest(page)
  await ws(word.type, 'one')
  await page.waitForTimeout(1500)
  await ws(() => window.__fake.emit('menu', 'quit'))
  const ask = page.locator('.dialog').filter({ hasText: 'Quit before Sam has your last changes?' })
  await ask.waitFor()
  await ws((id) => window.__sent.add(id), tab)
  await ask.getByRole('button', { name: 'Quit', exact: true }).click()
  check('sent while it asked: it quits', (await settled(quits, (n) => n === 1)) === 1)
  await page.reload()
  await page.waitForFunction(() => window.__workspace)
  await page.waitForTimeout(1000)
  check('and no copy comes back', (await tabs()).length === 0, JSON.stringify(await tabs()))
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}

// ── Install and restart, with one document everyone has and one they don't.
const update = await launch({
  init: () => {
    Object.defineProperty(navigator, 'platform', { value: 'Linux x86_64' })
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 3, kinds: {} } }))
    const bridge = window.__TAURI_INTERNALS__
    const invoke = bridge.invoke
    bridge.invoke = async (cmd, args, ...rest) => {
      if (cmd === 'plugin:process|restart') {
        window.__restarts = true
        return new Promise(() => {})
      }
      if (cmd === 'check_update') return { rid: 41, version: '99.0.0', body: 'Update notes', currentVersion: '1.0.0', rawJson: {} }
      if (cmd === 'plugin:updater|download' || cmd === 'plugin:updater|install') return null
      if (cmd === 'release_notes') return { version: '99.0.0', name: 'Writan 99.0.0', notes: 'Notes', url: 'https://github.com/elijahroizman/writan/releases', publishedAt: null, releases: [], truncated: false }
      if (cmd === 'linux_package') return { format: 'deb', manager: true, repo: true }
      if (cmd === 'package_upgrade') return null
      return invoke(cmd, args, ...rest)
    }
  },
})
try {
  const { page } = update
  await page.clock.install()
  await start(page)
  await page.clock.fastForward(15_000)
  await page.waitForFunction(() => window.__updates.useUpdate.getState().phase === 'ready', null, { timeout: 30_000 })
  const ids = []
  for (const words of ['they have this', 'not this']) {
    await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
    await page.waitForFunction((n) => window.__docxEditor && window.__workspace.useWorkspace.getState().tabs.length === n && window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId), ids.length + 1)
    await page.waitForTimeout(300)
    ids.push(await page.evaluate(() => {
      const id = window.__workspace.useWorkspace.getState().activeId
      window.__sent ??= new Set()
      // Also once the page's own is loaded.
      Object.defineProperty(window.__workspace.collabHooks, 'settled', { get: () => async (tab) => window.__sent.has(tab), set() {}, configurable: true })
      window.__collab.useCollab.setState({ [id]: { role: 'guest', status: 'connecting', you: null, invite: null, code: null, addresses: [], peers: [{ client: 'h', name: 'Sam', color: '#f00', host: true }], message: 'Lost the connection to Sam.' } })
      return id
    }))
    await page.evaluate((text) => window.__docxEditor.run({ cmd: 'insertText', text }), words)
    await page.waitForTimeout(1500)
  }
  await page.evaluate((id) => window.__sent.add(id), ids[0])
  await page.evaluate(() => window.__fake.emit('menu', 'install-update'))
  const ask = page.locator('.dialog').filter({ hasText: 'Restart before Sam has your last changes?' })
  await ask.waitFor()
  check('restarting asks about the one they don’t have only', /keeps your copy of “/.test(await ask.innerText()), await ask.innerText())
  await ask.getByRole('button', { name: 'Restart', exact: true }).click()
  await page.waitForFunction(() => window.__restarts, null, { timeout: 15_000 })
  check('it asks once, and restarts', (await page.locator('.dialog').count()) === 0)
  await page.reload()
  await page.waitForFunction(() => window.__workspace?.useWorkspace.getState().tabs.length)
  await page.waitForTimeout(1000)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().activate(window.__workspace.useWorkspace.getState().tabs[0].id))
  await page.waitForFunction(() => window.__docxEditor)
  const back = await settled(() => page.evaluate(() => document.querySelector('.docx-pages')?.innerText ?? ''), (t) => t.includes('this'))
  const all = await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.map((t) => t.title))
  check('only that one comes back', all.length === 1 && / \(your copy\)$/.test(all[0]) && back.includes('not this'), JSON.stringify([all, back]))
} catch (err) {
  check('the restart finished', false, String(err?.stack ?? err))
}
logs.push(...update.logs)
await update.browser.close()
await done(browser, logs)
