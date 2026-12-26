// Real editor engines and the in-memory desktop file bridge. No link setup.
import assert from 'node:assert/strict'
import { resolve } from 'node:path'
import JSZip from 'jszip'
import { fakeHaiku } from '../fakeHaiku.mjs'
import { launch, start, done } from './harness.mjs'

const { browser, page, logs } = await launch({ tauri: true, init: fakeHaiku })
const view = page.locator('.view[data-active=true]')
const button = (name) => view.getByRole('button', { name, exact: true })
const input = view.locator('[aria-label=Cells], [aria-label=Document][data-engine-input], .sc-input').first()
const press = (key) => page.keyboard.press(key)
const folder = resolve('dev-samples/living')
const path = ext => folder + '/Attendance.' + ext
const original = 'We have four seats left.'
const prefix = 'Update — '
const suffix = ' See you there.'
const newFile = async name => {
  await page.getByRole('tab', { name: 'Home' }).click()
  await page.getByRole('button', { name, exact: true }).first().click()
  await input.waitFor({ state: 'attached' })
  await input.focus()
}
async function save(ext) {
  const result = await page.evaluate(async file => {
    window.__fake.savePath = file
    return window.__workspace.useWorkspace.getState().save()
  }, path(ext))
  assert.ok(result, 'save ' + ext)
  return Buffer.from(await page.evaluate(file => [...window.__fake.files.get(file)], path(ext)))
}
const groupButton = page.getByRole('button', { name: 'Group', exact: true })
const panel = page.getByRole('dialog', { name: 'Files that update together' })
// Ticks or unticks a file in the group of the one in front.
async function group(ext, on) {
  await groupButton.click()
  await panel.getByLabel('Attendance.' + ext).setChecked(on)
  await page.keyboard.press('Escape')
}
const change = (booked, row = 1) => page.evaluate(([text, row]) => {
  window.__sheets.run({ cmd: 'input', sheet: 0, row, col: 1, text })
}, [String(booked), row])
async function both(text) {
  await page.waitForFunction(([text, full]) =>
    JSON.parse(window.__docxEditor.doc.paragraphs())[0].text === full &&
    JSON.parse(window.__slides.doc.elements(0)).some(e => e.text === text), [text, prefix + text + suffix], { timeout: 5000 })
  console.log('ok Word + PowerPoint', text)
}
try {
  await start(page)
  await newFile('New workbook')
  await page.waitForFunction(() => !!window.__sheets)
  await input.evaluate(el => {
    const transfer = new DataTransfer()
    transfer.setData('text/plain', 'Capacity\t100\nBooked\t96\nAvailable\t=B1-B2\nBudget\t1000\nSpent\t850\nRemaining\t=B4-B5\nDays ahead\t3')
    el.dispatchEvent(new ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true }))
  })
  await page.waitForFunction(() => window.__sheets.doc.linkedNumber(0, 2, 1) === 4)
  await save('xlsx')
  await newFile('New document')
  await page.keyboard.insertText(prefix)
  await press('Control+b')
  await page.keyboard.insertText(original)
  await press('Control+b')
  await page.keyboard.insertText(suffix)
  await page.waitForFunction(() => window.__docxLinks.prose.links.length === 1, null, { timeout: 4500 })
  const word = await save('docx')
  await newFile('New presentation')
  await button('Text box').click()
  await input.focus()
  await page.keyboard.insertText(original)
  await page.waitForFunction(() => window.__slidesLinks.prose.links.length === 1, null, { timeout: 4500 })
  const slides = await save('pptx')
  for (const bytes of [word, slides]) {
    const zip = await JSZip.loadAsync(bytes)
    const manifest = JSON.parse(await zip.file('writan/excel-links.json').async('string'))
    assert.equal(manifest.text[0].workbookPath, path('xlsx'))
  }
  await both(original)
  await page.evaluate(() => window.__slides.run({ cmd: 'setActive', index: 1 }))
  await page.context().setOffline(true)
  for (const [n, expected] of [[99, 'We have one seat left.'], [100, "We're fully booked."], [114, "We're over capacity by 14."], [100, "We're fully booked."], [99, 'We have one seat left.'], [96, original]]) {
    await change(n)
    await both(expected)
  }
  await page.context().setOffline(false)
  assert.equal(await page.evaluate(() => window.__slides.state.active), 1)
  console.log('ok inactive slide stays inactive')
  const selectTab = async ext => {
    await page.evaluate(file => {
      const ws = window.__workspace.useWorkspace.getState()
      ws.activate(ws.tabs.find(t => t.path === file).id)
    }, path(ext))
    await input.focus()
  }
  const close = ext => page.evaluate(file => {
    const ws = window.__workspace.useWorkspace.getState()
    return ws.closeTab(ws.tabs.find(t => t.path === file).id)
  }, path(ext))
  const open = async ext => {
    await page.evaluate(file => window.__workspace.useWorkspace.getState().openPaths([file]), path(ext))
    await input.waitFor({ state: 'attached' })
    await page.waitForFunction(() => {
      const w = window.__workspace
      return !!w.getEditor(w.useWorkspace.getState().activeId)
    })
  }
  await selectTab('docx')
  await press('Control+End')
  await press('Enter')
  await page.keyboard.insertText("We're $150 under budget.")
  await page.waitForFunction(() => window.__docxLinks.prose.links.length === 2)
  const budget = text => page.waitForFunction(text => JSON.parse(window.__docxEditor.doc.paragraphs())[1].text === text, text, { timeout: 3500 })
  await change('1070.25', 4)
  await budget("We're $70.25 over budget.")
  await change(1000, 4)
  await budget("We're on budget.")
  await change(850, 4)
  await budget("We're $150 under budget.")
  console.log('ok budget crosses zero in both directions')
  await save('docx')
  await selectTab('pptx')
  await save('pptx')
  await selectTab('xlsx')
  await save('xlsx')
  for (const ext of ['pptx', 'docx', 'xlsx']) await close(ext)
  await open('docx')
  await page.waitForFunction(() => window.__docxLinks?.prose.links.length === 2)
  assert.ok(await page.evaluate(() => window.__docxEditor.doc.paragraphs().includes('four seats left')))
  await open('xlsx')
  await page.waitForFunction(() => window.__sheets?.doc.linkedNumber(0, 2, 1) === 4)
  await change(114)
  await open('pptx')
  await both("We're over capacity by 14.")
  await change(99)
  await both('We have one seat left.')
  await change(1050, 4)
  await budget("We're $50 over budget.")
  console.log('ok save/close/reopen in either order, including a missing source')
  const savedSlide = await JSZip.loadAsync(await save('pptx'))
  const slideXml = await savedSlide.file('ppt/slides/slide1.xml').async('string')
  assert.match(slideXml, /<a:t[^>]*>We have one seat left\.<\/a:t>/)
  await selectTab('docx')
  const savedWord = await JSZip.loadAsync(await save('docx'))
  const xml = await savedWord.file('word/document.xml').async('string')
  const runs = xml.match(/<w:r\b[^>]*>[\s\S]*?<\/w:r>/g)
  assert.ok(runs.some(r => r.includes('We have one seat left.') && /<w:b[ />]/.test(r)), xml)
  assert.ok(runs.some(r => r.includes(prefix) && !/<w:b[ />]/.test(r)))
  assert.ok(runs.some(r => r.includes(suffix) && !/<w:b[ />]/.test(r)))
  console.log('ok Office text and distinct run formatting')
  await change(100)
  await both("We're fully booked.")
  await press('Control+z')
  await page.waitForFunction(() => JSON.parse(window.__docxEditor.doc.paragraphs())[0].text.includes('one seat'))
  await change(102)
  await page.waitForFunction(() => window.__slides.doc.elements(0).includes('over capacity by 2'))
  assert.ok(await page.evaluate(() => window.__docxEditor.doc.paragraphs().includes('one seat')))
  await press('Control+Shift+z')
  await change(96)
  await both(original)
  console.log('ok undo pauses the passage and redo restores it')
  // Typing beside the statement leaves it connected, straight away.
  await press('Control+Home')
  await press('End')
  await page.keyboard.insertText(' New plans.')
  await change(99)
  await page.waitForFunction(() => window.__docxEditor.doc.paragraphs().includes('one seat left. See you there. New plans.'), null, { timeout: 1500 })
  await change('=1/0')
  await change(950, 4)
  await budget("We're $50 under budget.")
  assert.ok(await page.evaluate(() => window.__slides.doc.elements(0).includes('one seat')))
  await change(100)
  await page.waitForFunction(() => window.__slides.doc.elements(0).includes('fully booked'))
  console.log('ok typing beside a statement and an unusable formula result')
  await selectTab('pptx')
  await groupButton.click()
  assert.ok(await panel.getByLabel('Attendance.pptx').isDisabled())
  for (const ext of ['pptx', 'docx', 'xlsx']) assert.ok(await panel.getByLabel('Attendance.' + ext).isChecked())
  assert.equal(await panel.getByText('Choose automatically').count(), 0)
  await page.keyboard.press('Escape')

  // On its own, the presentation stays as it is while the document keeps following.
  await group('docx', false)
  await group('xlsx', false)
  await change(95)
  await change(875, 4)
  await budget("We're $125 under budget.")
  assert.ok(await page.evaluate(() => window.__slides.doc.elements(0).includes('fully booked')))
  await group('xlsx', true)
  await page.waitForFunction(() => window.__slides.doc.elements(0).includes('five seats'))
  // Now the workbook is the presentation's, and the document is the one left out.
  await change(93)
  await change(920, 4)
  await page.waitForFunction(() => window.__slides.doc.elements(0).includes('seven seats'))
  await budget("We're $125 under budget.")
  await groupButton.click()
  await panel.getByText('Choose automatically').click()
  await page.keyboard.press('Escape')
  await budget("We're $80 under budget.")
  console.log('ok ticking files changes what updates together, and automatic puts it back')
  await selectTab('docx')
  await press('Control+End')
  await press('Enter')
  await page.keyboard.insertText('We are three days ahead of schedule.')
  await page.waitForFunction(() => window.__docxLinks.prose.links.some(l => l.cell === 'B7'))
  for (const [n, expected] of [[-2, 'two days behind schedule'], [-1, 'one day behind schedule'], [0, 'on schedule'], [3, 'three days ahead of schedule']]) {
    await change(n, 6)
    await page.waitForFunction(text => window.__docxEditor.doc.paragraphs().includes(text), expected, { timeout: 5000 })
  }
  await input.focus()
  await press('Control+End')
  await press('Shift+Home')
  await page.keyboard.insertText("We're now three days ahead of schedule.")
  await page.waitForFunction(() => window.__docxLinks.prose.links.some(l => l.rule.above?.includes("We're now")))
  await change(-1, 6)
  await page.waitForFunction(() => window.__docxEditor.doc.paragraphs().includes("We're now one day behind schedule."))
  console.log('ok a natural edit teaches the new wording')

  await page.evaluate(() => {
    const input = (row, col, text) => window.__sheets.run({ cmd: 'input', sheet: 0, row, col, text })
    input(7, 0, 'Members')
    input(7, 1, '23')
    input(8, 0, 'Days ahead')
    input(8, 1, '9')
  })
  await press('Control+End')
  await press('Enter')
  await page.keyboard.insertText('The team has 23 members.')
  await page.waitForFunction(() => window.__docxLinks.prose.links.some(l => l.cell === 'B8'))
  await change(2, 6)
  await change(1, 7)
  await page.waitForFunction(() => window.__docxEditor.doc.paragraphs().includes('The team has 1 member.'))
  // Two rows with the same heading: the statement keeps its own.
  assert.ok(await page.evaluate(() => window.__docxEditor.doc.paragraphs().includes('two days ahead of schedule')))
  console.log('ok a second row with the same heading and independent counts')
  // A sentence Haiku can't connect stays exactly as it was typed.
  await press('Control+End')
  await press('Shift+Home')
  await page.keyboard.insertText('The team has plenty of members.')
  await page.waitForTimeout(1900)
  await change(5, 7)
  await page.waitForTimeout(400)
  assert.ok(await page.evaluate(() => window.__docxEditor.doc.paragraphs().includes('The team has plenty of members.')))
  await input.focus()
  await press('Control+End')
  await press('Shift+Home')
  await page.keyboard.insertText('The team has 5 members.')
  await page.waitForFunction(() => window.__docxLinks.prose.links.some(l => l.cell === 'B8' && l.value === 5))
  await change(1, 7)
  await page.waitForFunction(() => window.__docxEditor.doc.paragraphs().includes('The team has 1 member.'))
  console.log('ok rewording to something else stops the updates, and back starts them')
  await selectTab('xlsx')
  await group('docx', false)
  await change(24, 7)
  await change(99)
  await save('xlsx')
  await close('xlsx')
  await open('xlsx')
  await groupButton.click()
  assert.ok(!await panel.getByLabel('Attendance.docx').isChecked())
  assert.ok(await page.evaluate(() => window.__docxEditor.doc.paragraphs().includes('1 member.')))
  await panel.getByLabel('Attendance.docx').check()
  await page.keyboard.press('Escape')
  await page.waitForFunction(() => window.__docxEditor.doc.paragraphs().includes('24 members.'))
  console.log('ok a group survives reopening, then a file added to it catches up')
  // A new row above moves the cells, and nothing is asked again just because numbers changed.
  await page.evaluate(() => window.__sheets.run({ cmd: 'shiftRows', sheet: 0, at: 0, n: 1 }))
  await change(97, 2)
  await page.waitForFunction(() => window.__slides.doc.elements(0).includes('three seats'))
  console.log('ok statements follow their cells when rows go in above')
} catch (e) {
  console.log(await page.evaluate(() => JSON.stringify({
    doc: window.__docxEditor?.doc.livingParagraphs(), slides: window.__slides?.doc.livingParagraphs(),
    cells: window.__sheets?.doc.livingCells(), haiku: window.__haiku.questions.length, links: [window.__docxLinks?.prose, window.__slidesLinks?.prose],
  }, null, 2)))
  throw e
} finally {
  await done(browser, logs)
}
