// A guest whose connection is down when Writan quits, or crashes: what they typed is kept, and
// comes back as an unsaved copy of their own that isn't shared, in Word, PowerPoint and Excel.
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
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}
await done(browser, logs)
