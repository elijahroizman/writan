// Files with a password stay out of Living Documents until Settings › Labs lets them in.
import assert from 'node:assert/strict'
import { fakeHaiku } from '../fakeHaiku.mjs'
import { launch, start, done } from './harness.mjs'

const { browser, page, logs } = await launch({ tauri: true, init: fakeHaiku })
const view = page.locator('.view[data-active=true]')
const input = view.locator('[aria-label=Cells], [aria-label=Document][data-engine-input]').first()
const path = ext => '/living/Seats.' + ext
const panel = page.getByRole('dialog', { name: 'Files that update together' })
const create = async name => {
  await page.getByRole('tab', { name: 'Home' }).click()
  await page.getByRole('button', { name, exact: true }).first().click()
  await input.waitFor({ state: 'attached' })
  await input.focus()
}
const front = ext => page.evaluate(file => {
  const ws = window.__workspace.useWorkspace.getState()
  ws.activate(ws.tabs.find(t => t.path === file).id)
}, path(ext))
// `password`: null takes it off.
const save = (ext, password) => page.evaluate(async ([file, password]) => {
  window.__fake.savePath = file
  const ws = window.__workspace.useWorkspace.getState()
  if (!await ws.save(ws.tabs.find(t => t.path === file)?.id, { password })) throw Error('save ' + file)
}, [path(ext), password])
const close = ext => page.evaluate(async file => {
  const ws = window.__workspace.useWorkspace.getState()
  await ws.closeTab(ws.tabs.find(t => t.path === file).id)
}, path(ext))
const book = text => page.evaluate(text => { window.__sheets.run({ cmd: 'input', sheet: 0, row: 1, col: 1, text }) }, text)
const says = text => page.waitForFunction(text => window.__docxEditor?.doc.paragraphs().includes(text), text, { timeout: 8000 })
const questions = () => page.evaluate(() => window.__haiku.questions.length)
// Longer than Writan waits before it asks Haiku or rewrites.
const stays = async text => {
  const before = await questions()
  await page.waitForTimeout(2500)
  assert.ok(await page.evaluate(text => window.__docxEditor.doc.paragraphs().includes(text), text), 'still says ' + text)
  assert.equal(await questions(), before, 'nothing is sent')
}
const include = page.getByRole('switch', { name: 'Include files with a password' })
async function labs(action) {
  await page.keyboard.press('Control+,')
  await page.getByRole('button', { name: 'Labs', exact: true }).click()
  await action()
  await page.keyboard.press('Escape')
}
// What the Group panel says of each file.
async function group() {
  await page.getByRole('button', { name: 'Group', exact: true }).click()
  const rows = await panel.locator('.check').evaluateAll(all => all.map(el => [el.textContent, el.querySelector('input').checked, el.querySelector('input').disabled]))
  const note = await panel.getByText('Files with a password are left out.').count()
  await page.keyboard.press('Escape')
  return { rows: Object.fromEntries(rows.map(([text, ...state]) => [text, state])), note }
}
try {
  await start(page)
  await create('New workbook')
  await page.waitForFunction(() => !!window.__sheets)
  await page.evaluate(() => {
    for (const [row, col, text] of [[0, 0, 'Capacity'], [0, 1, '100'], [1, 0, 'Booked'], [1, 1, '96'], [2, 0, 'Available'], [2, 1, '=B1-B2']]) window.__sheets.run({ cmd: 'input', sheet: 0, row, col, text })
  })
  await save('xlsx', 'secret')
  await create('New document')
  await page.keyboard.insertText('We have four seats left.')
  await save('docx')
  await stays('four seats left')
  assert.equal(await questions(), 0)
  assert.deepEqual(await group(), { rows: { 'Seats.docx': [true, true], 'Seats.xlsxHas a password': [false, true] }, note: 1 })
  console.log('ok a workbook with a password is left out')

  await labs(async () => {
    await include.waitFor()
    assert.equal(await include.isChecked(), false)
    const main = page.getByRole('switch', { name: 'Living Documents' })
    await main.click()
    await include.waitFor({ state: 'detached' })
    await main.click()
    await include.click()
  })
  await page.waitForFunction(() => window.__docxLinks.prose.links.length === 1)
  await book('99')
  await says('one seat left')
  assert.equal((await group()).note, 0)
  console.log('ok the setting shows only with Living Documents, and lets it in')

  await labs(() => include.click())
  await book('96')
  await stays('one seat left')
  await save('xlsx', null)
  await says('four seats left')
  console.log('ok turning it off stops one already connected, and taking the password off brings it back')

  // The document has it instead. It opens locked, next to its workbook.
  await save('docx', 'secret')
  await book('99')
  await stays('four seats left')
  await front('docx')
  assert.deepEqual(await group(), { rows: { 'Seats.docxHas a password': [false, true], 'Seats.xlsx': [false, true] }, note: 1 })
  await close('docx')
  await page.evaluate(file => { window.__docxEditor = undefined; void window.__workspace.useWorkspace.getState().openPaths([file]) }, path('docx'))
  await view.getByLabel('Password', { exact: true }).fill('secret')
  assert.deepEqual((await group()).rows['Seats.docxHas a password'], [false, true])
  await view.getByRole('button', { name: 'Unlock' }).click()
  await says('four seats left')
  await stays('four seats left')
  await labs(() => include.click())
  await says('one seat left')
  console.log('ok a document with a password is left out until the setting lets it in')
} catch (e) {
  console.log(await page.evaluate(() => JSON.stringify({ asked: window.__haiku.questions.length, doc: window.__docxEditor?.doc.livingParagraphs(), links: window.__docxLinks?.prose, settings: localStorage.getItem('workspace.settings') }, null, 1)))
  throw e
} finally {
  await done(browser, logs)
}
