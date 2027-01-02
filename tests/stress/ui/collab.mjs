// Two copies of the app editing one document through the relay: a Word document, a
// presentation and a workbook, each shared from one browser and joined from another.
//
// Shares through a relay of its own (startRelay in harness.mjs), which has to be built first:
//   cd src-tauri && cargo build -p collab-relay
// SHOTS=dir saves screenshots.
import { launch, start, check, done, giveName, settled, startRelay } from './harness.mjs'

const PNG = 'iVBORw0KGgoAAAANSUhEUgAAAAoAAAAKCAYAAACNMs+9AAAAFUlEQVR42mNk+M9Qz0AEYBxVSF+FAAhKDveksOjmAAAAAElFTkSuQmCC'

const a = await launch({ tauri: false })
const b = await launch({ tauri: false })
const relay = await startRelay()
await relay.share(a.page)
await relay.share(b.page)
const logs = []
a.page.on('pageerror', (e) => logs.push(`[pageerror a] ${e.message}`))
b.page.on('pageerror', (e) => logs.push(`[pageerror b] ${e.message}`))

// The pages' text, without the name tags over them.
const bodyText = (page) => page.locator('.docx-pages').innerText()

async function shareActive(page, name) {
  await page.getByRole('button', { name: 'Share on your network' }).click()
  // A document that isn't saved is saved first.
  await giveName(page, name)
  const invite = page.getByLabel('Invite link', { exact: true })
  await invite.waitFor()
  await page.waitForFunction(() => document.querySelector('.share-panel h2')?.textContent === 'Shared on your network')
  return invite.inputValue()
}

async function joinFrom(page, invite, name) {
  await page.getByRole('tab', { name: 'Home' }).click()
  await page.getByRole('button', { name: 'Join a shared document…' }).click()
  const dialog = page.getByRole('dialog', { name: 'Join a shared document' })
  await dialog.getByLabel('Code or link').fill(invite)
  await dialog.getByRole('button', { name: 'Join' }).click()
  await giveName(page, name)
  await dialog.waitFor({ state: 'detached' })
}

const closePanel = (page) => page.keyboard.press('Escape')

try {
  await start(a.page)
  await start(b.page)

  // ── Word
  await a.page.getByRole('button', { name: /New document/ }).first().click()
  await a.page.waitForFunction(() => window.__docxEditor)
  await a.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await a.page.keyboard.type('Hello from Ada.')
  await a.page.keyboard.press('Enter')
  await a.page.keyboard.type('Second line.')
  const invite = await shareActive(a.page, 'Ada')
  await closePanel(a.page)

  await joinFrom(b.page, invite, 'Bo')
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Second line.'))
  check('the guest opens what the host had typed', (await bodyText(b.page)).includes('Hello from Ada.'))

  // The guest types at the end of the second paragraph; the host at the end of the first.
  await b.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await b.page.keyboard.press('Control+End')
  await b.page.keyboard.type(' Bo was here.')
  await a.page.keyboard.press('Control+Home')
  await a.page.keyboard.press('End')
  await a.page.keyboard.type(' Ada again.')
  await a.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Bo was here.'))
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Ada again.'))
  const [ta, tb] = [await bodyText(a.page), await bodyText(b.page)]
  check('both copies end with the same text', ta === tb, JSON.stringify([ta, tb]))
  check('each edit landed in its own paragraph', /Hello from Ada\. Ada again\.\s+Second line\. Bo was here\./.test(ta), JSON.stringify(ta))
  check('the host tab is unsaved, with everyone’s changes to save', await a.page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.some((t) => t.kind === 'docx' && t.dirty)))
  check('sharing didn’t need a file', await a.page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.every((t) => !t.path)), JSON.stringify(await a.page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.map((t) => [t.kind, t.path, t.title]))))

  // Undo on the guest takes back only the guest's typing, on both copies.
  await b.page.keyboard.press('Control+z')
  await a.page.waitForFunction(() => !document.querySelector('.docx-pages')?.textContent?.includes('Bo was here.'))
  const undone = await settled(async () => [await bodyText(a.page), await bodyText(b.page)], ([x, y]) => x === y)
  check('undo takes back the guest’s typing everywhere', undone[0].includes('Ada again.') && undone[0] === undone[1], JSON.stringify(undone))

  // Alt text the guest gives a picture the host put in.
  await a.page.evaluate((png) => {
    const e = window.__docxEditor
    e.run({ cmd: 'select', anchor: [[1], 0], focus: [[1], 0] })
    e.doc.insertImage(Uint8Array.from(atob(png), (c) => c.charCodeAt(0)), 'image/png', 40, 40)
    e.refresh()
  }, PNG)
  const pictureAlt = (page) =>
    page.evaluate(() => {
      window.__docxEditor.run({ cmd: 'select', anchor: [[1], 0], focus: [[1], 1] })
      return window.__docxEditor.state.alt
    })
  await settled(() => pictureAlt(b.page), (alt) => !!alt)
  await b.page.evaluate(() => window.__docxEditor.run({ cmd: 'altText', alt: { text: 'A dot', decorative: false } }))
  const wordAlt = await settled(() => pictureAlt(a.page), (alt) => alt?.text === 'A dot')
  check('alt text the guest gives a picture reaches the host', wordAlt?.text === 'A dot', JSON.stringify(wordAlt))

  // The host stops; the guest's tab stays, with a bar that says so and offers to save a copy.
  await a.page.getByRole('button', { name: 'Shared on your network' }).click()
  await a.page.getByRole('button', { name: 'Stop sharing' }).click()
  await b.page.waitForFunction(() => !document.querySelector('.tab-shared'))
  const stopped = b.page.locator('.collab-banner')
  await stopped.waitFor()
  check('the guest is told sharing stopped', /Sharing has stopped/.test(await stopped.innerText()), await stopped.innerText())
  check('the bar offers to save a copy', (await stopped.getByRole('button', { name: 'Save a copy…' }).count()) === 1)
  await a.page.locator('.share-panel').waitFor({ state: 'detached' })
  const tabOf = (page) => page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)
  const stoppedTab = await tabOf(a.page)
  for (const tab of ['home', stoppedTab]) await a.page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), tab)
  await a.page.waitForTimeout(500)
  check('and isn’t shared again by going back to its tab', (await a.page.evaluate((id) => !window.__collab.useCollab.getState()[id], stoppedTab)) && (await a.page.locator('.share-panel').count()) === 0)
  check('the guest keeps its copy', await b.page.locator('.docx-pages').isVisible() && (await b.page.locator('.dialog').count()) === 0)

  // ── PowerPoint
  await a.page.getByRole('tab', { name: 'Home' }).click()
  await a.page.getByRole('button', { name: 'New presentation', exact: true }).first().click()
  await a.page.waitForFunction(() => window.__slides?.slides?.length >= 1)
  const deckInvite = await shareActive(a.page, 'Ada')
  await closePanel(a.page)
  await joinFrom(b.page, deckInvite, 'Bo')
  await b.page.waitForFunction(() => window.__slides?.slides?.length >= 1 && document.querySelector('.tab.active .tab-shared'))
  const slidesOf = (page) => page.evaluate(() => window.__slides.slides.length)
  check('the guest gets the deck', (await slidesOf(b.page)) === (await slidesOf(a.page)), `${await slidesOf(a.page)} vs ${await slidesOf(b.page)}`)
  // The guest adds a slide; the host sees it.
  const before = await slidesOf(a.page)
  await b.page.evaluate(() => window.__slides.run({ cmd: 'addSlide', after: 0, layout: null }))
  await a.page.waitForFunction((n) => window.__slides.slides.length === n + 1, before)
  check('a slide the guest adds shows up for the host', (await slidesOf(a.page)) === before + 1)
  await a.page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.some((t) => t.kind === 'pptx' && t.dirty))
  // One marks a shape decorative while the other describes the next one.
  const mark = (page, n, alt) => page.evaluate(([n, alt]) => { const s = window.__slides; s.run({ cmd: 'setActive', index: 0 }); s.run({ cmd: 'altText', id: Number(s.elements[n].id), alt }) }, [n, alt])
  await Promise.all([mark(b.page, 0, { text: '', decorative: true }), mark(a.page, 1, { text: 'Who it’s by', decorative: false })])
  const deckAlts = (page) => page.evaluate(() => window.__slides.elements.slice(0, 2).map((e) => e.alt))
  const marked = ([one, two]) => one.decorative && two.text === 'Who it’s by'
  const both = await settled(async () => [await deckAlts(a.page), await deckAlts(b.page)], (xs) => xs.every(marked))
  check('alt text both give at once is there for both', both.every(marked), JSON.stringify(both))

  // The host closes the shared tab: the guest is told, and its tab stays.
  const guestTabs = await b.page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.length)
  await a.page.evaluate(async () => {
    const ws = window.__workspace.useWorkspace.getState()
    ws.markDirty(ws.activeId, false)
    await ws.closeTab(ws.activeId)
  })
  const closedDeck = b.page.locator('.collab-banner')
  await closedDeck.waitFor()
  check('the guest is told the host stopped sharing', /Sharing has stopped/.test(await closedDeck.innerText()), await closedDeck.innerText())
  check('the guest’s tab stays', (await b.page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.length)) === guestTabs)

  // ── Excel
  await a.page.getByRole('tab', { name: 'Home' }).click()
  await a.page.getByRole('button', { name: /New workbook/ }).first().click()
  await a.page.waitForFunction(() => window.__sheets)
  await a.page.evaluate(() => window.__sheets.run({ cmd: 'input', sheet: 0, row: 0, col: 0, text: '2' }))
  const bookInvite = await shareActive(a.page, 'Ada')
  await closePanel(a.page)
  await joinFrom(b.page, bookInvite, 'Bo')
  await b.page.waitForFunction(() => window.__sheets && document.querySelector('.tab.active .tab-shared'))
  await b.page.evaluate(() => window.__sheets.run({ cmd: 'input', sheet: 0, row: 1, col: 0, text: '=A1*21' }))
  await a.page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 1, 0)).display === '42')
  check('a formula the guest types computes on the host', true)
  await a.page.evaluate(async () => {
    await window.__sheets.loadCommands()
    window.__sheets.run({ cmd: 'addChart', sheet: 0, range: { r0: 0, c0: 0, r1: 1, c1: 0 }, kind: 'column' })
  })
  await b.page.waitForFunction(() => window.__sheets.chartsOf(0).length === 1)
  await b.page.evaluate(async () => {
    await window.__sheets.loadCommands()
    window.__sheets.run({ cmd: 'setChart', sheet: 0, index: 0, patch: { alt: { text: 'Two columns', decorative: false } } })
  })
  const chartAlt = await settled(() => a.page.evaluate(() => window.__sheets.chartsOf(0)[0].alt), (alt) => alt.text === 'Two columns')
  check('alt text the guest gives a chart reaches the host', chartAlt.text === 'Two columns', JSON.stringify(chartAlt))

  // A guest that closes its tab right after an edit isn't asked to save, and the edit still
  // reaches the host.
  const closed = await b.page.evaluate(async () => {
    window.__sheets.run({ cmd: 'input', sheet: 0, row: 5, col: 0, text: 'last word' })
    const ws = window.__workspace.useWorkspace.getState()
    return ws.closeTab(ws.activeId)
  })
  check('the guest’s tab closes without asking', closed === true && (await b.page.locator('.dialog').count()) === 0)
  await a.page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 5, 0)).display === 'last word')
  check('what the guest did just before closing reached the host', true)
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}

a.logs.push(...logs)
await b.browser.close()
await done(a.browser, a.logs)
