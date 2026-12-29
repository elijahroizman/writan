// Two people changing the same thing at the same moment while sharing: a Word paragraph, shapes
// on one slide, cells of one table there, one cell of a sheet. The guest's changes are held back on
// their way to the relay until the host's have gone, so the host's always come first. Then the guest
// undoes what the host has changed around, or in, since.
//
// Shares through a relay of its own (startRelay in harness.mjs), which has to be built first:
//   cd src-tauri && cargo build -p collab-relay
// SHOTS=dir saves screenshots.
import { launch, start, check, done, giveName, startRelay } from './harness.mjs'

const a = await launch({ tauri: false })
const b = await launch({ tauri: false })
const relay = await startRelay()
await relay.share(a.page)
await relay.share(b.page)
const logs = []
a.page.on('pageerror', (e) => logs.push(`[pageerror a] ${e.message}`))
b.page.on('pageerror', (e) => logs.push(`[pageerror b] ${e.message}`))

// The guest's connection to the relay, with its changes held while `hold` is on.
let hold = false
let held = []
let toRelay = null
await b.page.routeWebSocket((url) => url.href.startsWith(relay.url), (ws) => {
  const server = ws.connectToServer()
  toRelay = server
  ws.onMessage((m) => {
    if (hold && typeof m === 'string' && m.startsWith('{"t":"op"')) held.push(m)
    else server.send(m)
  })
  server.onMessage((m) => ws.send(m))
})
const release = () => {
  hold = false
  for (const m of held) toRelay.send(m)
  held = []
}

const bodyText = (page) => page.locator('.docx-pages').innerText()

async function shareActive(page, name) {
  await page.getByRole('button', { name: 'Share on your network' }).click()
  const panel = page.getByRole('dialog', { name: 'Share on your network' })
  await panel.getByRole('button', { name: /^(Save and )?Share$/ }).click()
  await giveName(page, name)
  const invite = page.getByRole('textbox', { name: 'Invite link' })
  await invite.waitFor()
  await page.waitForFunction(() => document.querySelector('.share-panel h2')?.textContent === 'Shared on your network')
  const value = await invite.inputValue()
  await page.keyboard.press('Escape')
  return value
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

/** Both pages' copies of something, once they're the same. */
async function agree(read) {
  for (let i = 0; i < 100; i++) {
    const [x, y] = [await read(a.page), await read(b.page)]
    if (JSON.stringify(x) === JSON.stringify(y)) return x
    await a.page.waitForTimeout(50)
  }
  return [await read(a.page), await read(b.page)]
}

const note = (page) => page.locator('.arrival.lost-change')

try {
  await start(a.page)
  await start(b.page)

  // ── Word: typing in one paragraph at once.
  await a.page.getByRole('button', { name: /New document/ }).first().click()
  await a.page.waitForFunction(() => window.__docxEditor)
  await a.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await a.page.keyboard.type('Hello world')
  const invite = await shareActive(a.page, 'Ada')
  await joinFrom(b.page, invite, 'Bo')
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Hello world'))
  await b.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })

  hold = true
  await b.page.keyboard.press('Control+End')
  await b.page.keyboard.type(' from Bo')
  await a.page.keyboard.press('Control+Home')
  await a.page.keyboard.type('Oh, ')
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Oh,'))
  release()
  const typed = await agree(bodyText)
  check('two people typing in one paragraph both keep their text', typeof typed === 'string' && typed.trim() === 'Oh, Hello world from Bo', JSON.stringify(typed))
  check('nobody is told anything was lost', (await note(a.page).count()) === 0 && (await note(b.page).count()) === 0)

  // The guest deletes what the host changes a word of: the note says what wasn't deleted.
  const selectText = (page, from, to) => page.evaluate(([f, t]) => window.__docxEditor.run({ cmd: 'select', anchor: [[0], f], focus: [[0], t] }), [from, to])
  hold = true
  await selectText(b.page, 4, 21)
  await b.page.evaluate(() => window.__docxEditor.run({ cmd: 'backspace', word: false }))
  await selectText(a.page, 10, 15)
  await a.page.evaluate(() => window.__docxEditor.run({ cmd: 'insertText', text: 'there' }))
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('there'))
  release()
  await note(b.page).waitFor()
  check('a deletion that lost says what wasn’t deleted', /Your deletion of “Hello world from” didn’t go through/.test(await note(b.page).innerText()), await note(b.page).innerText())
  await note(b.page).getByRole('button', { name: 'Dismiss' }).click()
  await a.page.evaluate(() => window.__docxEditor.run({ cmd: 'undo' }))
  check('and the text is as it was', (await agree(bodyText)).trim() === 'Oh, Hello world from Bo')
  // The button had the focus.
  await b.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })

  // The same word, changed two ways: the guest's goes second and can't merge.
  hold = true
  await b.page.keyboard.press('Control+End')
  await b.page.keyboard.press('Control+Shift+ArrowLeft')
  await b.page.keyboard.type('Cy')
  await a.page.keyboard.press('Control+End')
  await a.page.keyboard.press('Control+Shift+ArrowLeft')
  await a.page.keyboard.type('Ada')
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('from Ada'))
  release()
  await note(b.page).waitFor()
  const replaced = await agree(bodyText)
  check('the first change to the same word counts', typeof replaced === 'string' && replaced.trim() === 'Oh, Hello world from Ada', JSON.stringify(replaced))
  check('the guest is told its change didn’t go in', /Your change didn’t go in/.test(await note(b.page).innerText()), await note(b.page).innerText())
  check('the host is told nothing', (await note(a.page).count()) === 0)
  await note(b.page).getByRole('button', { name: 'Put back' }).click()
  await note(b.page).waitFor({ state: 'detached' })
  const back = await agree(bodyText)
  check('putting it back reaches both copies', typeof back === 'string' && back.trim() === 'Oh, Hello world from Cy', JSON.stringify(back))

  // Undo takes back the guest's own change, though the host has typed in its paragraph since.
  await a.page.keyboard.press('Control+Home')
  await a.page.keyboard.type('Well: ')
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Well:'))
  await b.page.evaluate(() => window.__docxEditor.run({ cmd: 'undo' }))
  const undone = await agree(bodyText)
  check('undo works in a paragraph someone has typed in since', typeof undone === 'string' && undone.trim() === 'Well: Oh, Hello world from Ada', JSON.stringify(undone))
  // What's left of the guest's typing has the host's word in it now: undo says why it stays.
  const undoNote = b.page.locator('.arrival.undo-left')
  check('nothing is said when undo works', (await undoNote.count()) === 0)
  await b.page.evaluate(() => { while (window.__docxEditor.run({ cmd: 'undo' }) === true); })
  await undoNote.waitFor()
  check('the guest is told why undo leaves a change', /can’t be undone/.test(await undoNote.innerText()) && /Someone changed the same thing/.test(await undoNote.innerText()), await undoNote.innerText())
  check('what the host wrote stays', (await agree(bodyText)).includes('Ada'))

  // ── PowerPoint: different shapes on one slide, then one shape moved two ways.
  await a.page.getByRole('tab', { name: 'Home' }).click()
  await a.page.getByRole('button', { name: 'New presentation', exact: true }).first().click()
  await a.page.waitForFunction(() => window.__slides?.elements?.length >= 2)
  const deck = await shareActive(a.page, 'Ada')
  await joinFrom(b.page, deck, 'Bo')
  await b.page.waitForFunction(() => window.__slides?.elements?.length >= 2 && document.querySelector('.tab.active .tab-shared'))
  const ids = await a.page.evaluate(() => window.__slides.elements.map((e) => Number(e.id)))
  const boxes = (page) => page.evaluate(() => window.__slides.elements.map((e) => [e.id, Math.round(e.x), Math.round(e.y)]))
  const start0 = await boxes(a.page)
  hold = true
  await b.page.evaluate((id) => window.__slides.run({ cmd: 'moveFrames', ids: [id], dx: 0, dy: 40 }), ids[1])
  await a.page.evaluate((id) => window.__slides.run({ cmd: 'moveFrames', ids: [id], dx: 40, dy: 0 }), ids[0])
  await b.page.waitForFunction((n) => Math.round(window.__slides.elements[0].x) !== n, start0[0][1])
  release()
  const moved = await agree(boxes)
  check('two people moving different shapes on one slide both keep their moves', moved[0][1] === start0[0][1] + 40 && moved[1][2] === start0[1][2] + 40, JSON.stringify([start0, moved]))
  check('nobody is told anything was lost on the slide', (await note(a.page).count()) === 0 && (await note(b.page).count()) === 0)

  hold = true
  await b.page.evaluate((id) => window.__slides.run({ cmd: 'moveFrames', ids: [id], dx: 0, dy: 40 }), ids[0])
  await a.page.evaluate((id) => window.__slides.run({ cmd: 'moveFrames', ids: [id], dx: 40, dy: 0 }), ids[0])
  await b.page.waitForFunction((n) => Math.round(window.__slides.elements[0].x) !== n, moved[0][1])
  release()
  await note(b.page).waitFor()
  const first = await agree(boxes)
  check('the first move of one shape counts', first[0][1] === moved[0][1] + 40 && first[0][2] === moved[0][2], JSON.stringify([moved, first]))
  check('the guest is told about slide 1', /slide 1/.test(await note(b.page).innerText()), await note(b.page).innerText())
  await note(b.page).getByRole('button', { name: 'Put back' }).click()
  const second = await agree(boxes)
  check('putting the move back reaches both copies', second[0][1] === moved[0][1] && second[0][2] === moved[0][2] + 40, JSON.stringify([moved, second]))

  // Different cells of one table. The guest goes on typing where it was.
  const table = Number(await a.page.evaluate(() => window.__slides.run({ cmd: 'insertTable', rows: 2, cols: 2 })))
  await b.page.waitForFunction((id) => window.__slides.elements.some((e) => Number(e.id) === id), table)
  const cells = (page) => page.evaluate((id) => window.__slides.elements.find((e) => Number(e.id) === id).text, table)
  const inCell = async (page, r, c, text) => {
    await page.evaluate(([id, at]) => window.__slides.run({ cmd: 'selectText', id, anchor: at, focus: at }), [table, [[0, r, c, 0], 0]])
    await page.getByRole('textbox', { name: 'Slide', exact: true }).focus()
    await page.keyboard.type(text)
  }
  hold = true
  await inCell(b.page, 1, 1, 'Bo')
  await inCell(a.page, 0, 0, 'Ada')
  await b.page.waitForFunction((id) => window.__slides.elements.find((e) => Number(e.id) === id).text.includes('Ada'), table).catch(() => {})
  release()
  await b.page.keyboard.type(' too')
  await a.page.waitForFunction((id) => window.__slides.elements.find((e) => Number(e.id) === id).text.includes('Bo too'), table).catch(() => {})
  const typedCells = await agree(cells)
  check('two people typing in different cells of a table both keep their text', typedCells === 'Ada\n\n\nBo too', JSON.stringify(typedCells))
  check('nobody is told anything was lost in the table', (await note(a.page).count()) === 0 && (await note(b.page).count()) === 0)

  // ── Excel: two values in one cell.
  await a.page.getByRole('tab', { name: 'Home' }).click()
  await a.page.getByRole('button', { name: /New workbook/ }).first().click()
  await a.page.waitForFunction(() => window.__sheets)
  const book = await shareActive(a.page, 'Ada')
  await joinFrom(b.page, book, 'Bo')
  await b.page.waitForFunction(() => window.__sheets && document.querySelector('.tab.active .tab-shared'))
  const a1 = (page) => page.evaluate(() => JSON.parse(window.__sheets.doc.cell(0, 0, 0)).display)
  hold = true
  await b.page.evaluate(() => window.__sheets.run({ cmd: 'input', sheet: 0, row: 0, col: 0, text: 'second' }))
  await a.page.evaluate(() => window.__sheets.run({ cmd: 'input', sheet: 0, row: 0, col: 0, text: 'first' }))
  await b.page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 0, 0)).display === 'first')
  release()
  await note(b.page).waitFor()
  check('the first value in a cell counts', (await agree(a1)) === 'first')
  check('the guest is told about A1', /A1 on Sheet1/.test(await note(b.page).innerText()), await note(b.page).innerText())
  await note(b.page).getByRole('button', { name: 'Put back' }).click()
  check('putting the value back reaches both copies', (await agree(a1)) === 'second')
  // The button had the focus, so undo goes to the workbook directly.
  await b.page.evaluate(() => window.__sheets.run({ cmd: 'undo' }))
  check('undo takes the put-back value back', (await agree(a1)) === 'first')

  // A row goes in above a cell the guest is typing in: what's typed stays with its row.
  const run = (page, cmd) => page.evaluate((c) => window.__sheets.run(c), cmd)
  const cell = (row, col) => (page) => page.evaluate(([r, c]) => JSON.parse(window.__sheets.doc.cell(0, r, c)).input, [row, col])
  for (let r = 0; r < 5; r++) await run(a.page, { cmd: 'input', sheet: 0, row: r, col: 0, text: `item${r + 1}` })
  await run(a.page, { cmd: 'input', sheet: 0, row: 2, col: 1, text: '8 hours each' })
  await b.page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 2, 1)).input === '8 hours each')
  // Put back had the focus.
  await b.page.locator('.sg-input').focus()
  await run(b.page, { cmd: 'select', sheet: 0, anchor: [3, 1], focus: [3, 1] })
  await b.page.keyboard.type('=A4&" ra')
  await run(a.page, { cmd: 'shiftRows', sheet: 0, at: 1, n: 1 })
  await b.page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 4, 0)).input === 'item4')
  await b.page.keyboard.type('te"')
  await b.page.keyboard.press('Enter')
  check('typing in a cell goes with its row', (await agree(cell(4, 1))) === '=A5&" rate"', JSON.stringify(await agree(cell(4, 1))))
  check('the cell that took its place is as it was', (await agree(cell(3, 1))) === '8 hours each')

  // The guest only looks at a formula. A row goes in above it, and then the host writes over it.
  await run(a.page, { cmd: 'input', sheet: 0, row: 4, col: 2, text: '=A5' })
  await b.page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 4, 2)).input === '=A5')
  await run(b.page, { cmd: 'select', sheet: 0, anchor: [4, 2], focus: [4, 2] })
  await b.page.keyboard.press('F2')
  await run(a.page, { cmd: 'shiftRows', sheet: 0, at: 1, n: 1 })
  await run(a.page, { cmd: 'input', sheet: 0, row: 5, col: 2, text: 'theirs' })
  await b.page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 5, 2)).input === 'theirs')
  await b.page.keyboard.press('Enter')
  check('a formula only looked at doesn’t go over what someone put there', (await agree(cell(5, 2))) === 'theirs', JSON.stringify(await agree(cell(5, 2))))
  await run(a.page, { cmd: 'shiftRows', sheet: 0, at: 1, n: -1 })
  await b.page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 4, 2)).input === 'theirs')

  // The row goes while the guest types in it: the text stays to copy.
  await run(b.page, { cmd: 'select', sheet: 0, anchor: [5, 1], focus: [5, 1] })
  await b.page.keyboard.type('County ')
  await run(a.page, { cmd: 'shiftRows', sheet: 0, at: 5, n: -1 })
  await b.page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 5, 0)).input === '')
  await b.page.keyboard.type('rate')
  await b.page.keyboard.press('Enter')
  await note(b.page).waitFor()
  check('what was typed in a deleted cell is kept', /You typed “County rate”/.test(await note(b.page).innerText()) && /Copy text/.test(await note(b.page).innerText()), await note(b.page).innerText())
  check('and isn’t put in another', (await agree(cell(5, 1))) === '')
  await note(b.page).getByRole('button', { name: 'Dismiss' }).click()

  // The guest, whose changes are held back, writes a formula about a row the host deletes.
  await run(a.page, { cmd: 'input', sheet: 0, row: 6, col: 0, text: 'rate' })
  await b.page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 6, 0)).input === 'rate')
  hold = true
  await run(b.page, { cmd: 'input', sheet: 0, row: 1, col: 3, text: '=A7*2' })
  await run(a.page, { cmd: 'shiftRows', sheet: 0, at: 6, n: -1 })
  await b.page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 6, 0)).input === '')
  release()
  await note(b.page).waitFor()
  const said = await note(b.page).innerText()
  check('a formula about a deleted row is kept to copy', /your change to D2 on Sheet1 refers to/.test(said) && /You typed “=A7\*2”/.test(said) && /Copy text/.test(said) && !/Put back/.test(said), said)
  check('and isn’t left on #REF!', (await agree(cell(1, 3))) === '', JSON.stringify(await agree(cell(1, 3))))
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}

a.logs.push(...logs)
await b.browser.close()
await done(a.browser, a.logs)
