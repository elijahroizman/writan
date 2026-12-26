// Documents nobody has looked at yet, opened together with their workbook and holding no saved links.
import assert from 'node:assert/strict'
import JSZip from 'jszip'
import { fakeHaiku } from '../fakeHaiku.mjs'
import { launch, start, done } from './harness.mjs'

const { browser, page, logs } = await launch({ tauri: true, init: fakeHaiku })
await page.addInitScript(() => localStorage.setItem('workspace.settings', JSON.stringify({ version: 3, autosave: { enabled: false, kinds: {} } })))
const view = page.locator('.view[data-active=true]')
const input = view.locator('[aria-label=Cells], [aria-label=Document][data-engine-input], .sc-input').first()
const path = ext => '/living/Seats.' + ext
const create = async name => {
  await page.getByRole('tab', { name: 'Home' }).click()
  await page.getByRole('button', { name, exact: true }).first().click()
  await input.waitFor({ state: 'attached' })
  if (name === 'New presentation') await view.getByRole('button', { name: 'Text box', exact: true }).click()
  await input.focus()
}
// Saves the file, closes it, and drops any links it was saved with.
async function finish(ext) {
  const bytes = await page.evaluate(async file => {
    window.__fake.savePath = file
    const ws = window.__workspace.useWorkspace.getState()
    if (!await ws.save()) throw Error('save ' + file)
    await ws.closeTab(ws.activeId)
    return [...window.__fake.files.get(file)]
  }, path(ext))
  const zip = await JSZip.loadAsync(new Uint8Array(bytes))
  zip.remove('writan/excel-links.json')
  const clean = [...await zip.generateAsync({ type: 'nodebuffer', compression: 'DEFLATE' })]
  await page.evaluate(([file, bytes]) => window.__fake.files.set(file, new Uint8Array(bytes)), [path(ext), clean])
}
const set = (row, col, text) => page.evaluate(([row, col, text]) => {
  window.__sheets.run({ cmd: 'input', sheet: 0, row, col, text })
}, [row, col, text])
const open = (...exts) => page.evaluate(files => {
  void window.__workspace.useWorkspace.getState().openPaths(files)
}, exts.map(path))
const says = text => page.waitForFunction(text => window.__docxEditor?.doc.paragraphs().includes(text)
  && window.__slides?.doc.elements(0).includes(text), text, { timeout: 8000 })
try {
  await start(page)
  await create('New workbook')
  await page.waitForFunction(() => !!window.__sheets)
  for (const [row, name, value] of [[0, 'Capacity', '100'], [1, 'Booked', '96'], [2, 'Available', '=B1-B2']]) {
    await set(row, 0, name)
    await set(row, 1, value)
  }
  await finish('xlsx')
  for (const [name, ext] of [['New document', 'docx'], ['New presentation', 'pptx']]) {
    await create(name)
    await page.keyboard.insertText('We have four seats left.')
    await finish(ext)
  }

  // Off until it's turned on in Settings.
  const groupButton = page.getByRole('button', { name: 'Group', exact: true })
  await open('docx')
  await page.waitForFunction(() => window.__docxEditor?.doc.paragraphs().includes('four seats'))
  await open('xlsx')
  await page.waitForFunction(() => window.__sheets?.doc.linkedNumber(0, 2, 1) === 4)
  await set(1, 1, '99')
  await page.waitForTimeout(1000)
  assert.ok(await page.evaluate(() => window.__docxEditor.doc.paragraphs().includes('four seats')))
  assert.equal(await groupButton.count(), 0)
  assert.equal(await page.evaluate(() => window.__haiku.questions.length), 0)
  await set(1, 1, '96')
  await page.keyboard.press('Control+,')
  await page.getByRole('button', { name: 'Labs', exact: true }).click()
  await page.getByRole('switch', { name: 'Living Documents' }).click()
  await page.keyboard.press('Escape')
  await groupButton.waitFor()
  await page.waitForFunction(() => window.__docxLinks.prose.links.length === 1)
  await set(1, 1, '99')
  await page.waitForFunction(() => window.__docxEditor.doc.paragraphs().includes('one seat left'))
  await set(1, 1, '96')
  await page.waitForFunction(() => window.__docxEditor.doc.paragraphs().includes('four seats left'))
  console.log('ok nothing changes until Labs turns it on')
  await finish('xlsx')
  await finish('docx')

  // The workbook changes first. The documents still state what it said when it opened.
  await page.evaluate(() => { window.__sheets = window.__docxEditor = window.__slides = undefined })
  await open('xlsx')
  await page.waitForFunction(() => window.__sheets?.doc.linkedNumber(0, 2, 1) === 4)
  await set(1, 1, '114')
  await open('docx')
  await page.waitForFunction(() => window.__docxEditor?.doc.paragraphs().includes('over capacity by 14'))
  await open('pptx')
  await says("We're over capacity by 14.")
  await set(1, 1, '96')
  await says('We have four seats left.')
  console.log('ok documents opened after an edit catch up')

  for (const ext of ['docx', 'pptx', 'xlsx']) {
    await page.evaluate(file => {
      const ws = window.__workspace.useWorkspace.getState()
      ws.activate(ws.tabs.find(t => t.path === file).id)
    }, path(ext))
    await finish(ext)
  }
  await page.evaluate(() => { window.__sheets = window.__docxEditor = window.__slides = undefined })
  await open('docx', 'pptx', 'xlsx')
  await page.waitForFunction(() => window.__sheets?.doc.linkedNumber(0, 2, 1) === 4)
  const early = await page.evaluate(() => {
    const before = !window.__docxEditor && !window.__slides
    window.__sheets.run({ cmd: 'input', sheet: 0, row: 1, col: 1, text: '114' })
    return before
  })
  await says("We're over capacity by 14.")
  const front = await page.evaluate(() => {
    const { tabs, activeId } = window.__workspace.useWorkspace.getState()
    return tabs.find(t => t.id === activeId).kind
  })
  assert.equal(front, 'xlsx')
  await set(1, 1, '99')
  await says('We have one seat left.')
  console.log('ok unvisited documents follow the workbook', early ? '(edited before they loaded)' : '(edited after they loaded)')

  // The numbers change while Haiku is still reading, and then Claude Code isn't there.
  for (const ext of ['docx', 'pptx', 'xlsx']) {
    await page.evaluate(file => {
      const ws = window.__workspace.useWorkspace.getState()
      ws.activate(ws.tabs.find(t => t.path === file).id)
    }, path(ext))
    if (ext === 'xlsx') await set(1, 1, '99')
    await finish(ext)
  }
  await page.evaluate(() => { window.__sheets = window.__docxEditor = window.__slides = undefined; window.__haiku.delay = 1500; window.__haiku.slips = 2 })
  await open('docx', 'pptx', 'xlsx')
  await page.waitForFunction(() => window.__haiku.questions.at(-1).numbers.some(n => n.value === 1) && window.__docxEditor && window.__slides)
  await set(1, 1, '100')
  await groupButton.click()
  await page.getByText('Haiku is reading these files…').waitFor()
  await says("We're fully booked")
  await page.evaluate(() => { window.__haiku.fail = 'not-installed' })
  await set(6, 0, 'Another heading')
  await set(6, 1, '7')
  await page.getByText('Claude Code isn’t installed on this computer.').waitFor()
  console.log('ok changes while Haiku reads, a second try after a slip, and a missing Claude Code')
} catch (e) {
  console.log(await page.evaluate(() => JSON.stringify({ asked: window.__haiku.questions, doc: window.__docxEditor?.doc.livingParagraphs(), slides: window.__slides?.doc.livingParagraphs(),
    links: [window.__docxLinks?.prose, window.__slidesLinks?.prose], settings: localStorage.getItem('workspace.settings') }, null, 1)))
  throw e
} finally {
  await done(browser, logs)
}
