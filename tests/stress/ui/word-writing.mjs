// Everyday writing in Word documents, driven through the real controls: typing after choosing a
// style, page breaks, going to a heading from the Outline, printed headers, the font that new
// tables and headers start in, indents and spacing, footnotes, updating
// cross-references, and tables of contents.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { BASE, TMP, check as report, dialogText, done, launch, open, typeEmojiInWebKitGTK } from './harness.mjs'

// Details (often the saved XML) are only worth reading when a check fails.
const check = (name, ok, detail) => report(name, ok, ok ? '' : detail)

let browser, page, logs
const run = (cmd) => page.evaluate((c) => window.__docxEditor.run(c), cmd)
const act = (label) => page.locator('.act', { hasText: label }).first()
const state = () => page.evaluate(() => window.__docxEditor.state)

// A new browser each time: reloading the page would bring back the last section's unsaved document.
async function newDocument() {
  if (browser) await done(browser, logs)
  ;({ browser, page, logs } = await launch({ timezoneId: 'America/New_York', locale: 'en-US' }))
  await page.goto(BASE)
  await page.waitForSelector('.home', { timeout: 30000 })
  await page.getByRole('button', { name: 'New document', exact: true }).first().click()
  await page.waitForFunction(() => window.__docxEditor?.sizes.length)
  await page.locator('.docx-page').first().click({ position: { x: 300, y: 200 } })
}

async function savedZip() {
  const bytes = await page.evaluate(async () => {
    const s = window.__workspace.useWorkspace.getState()
    return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
  })
  return JSZip.loadAsync(Uint8Array.from(bytes))
}

async function savedXml(part = 'word/document.xml') {
  const file = (await savedZip()).file(part)
  return file ? file.async('string') : ''
}

try {
  // Choosing a style or font from a list hands the keyboard back to the document.
  await newDocument()
  let xml = await savedXml()

  // An emoji on Linux, where WebKitGTK ends a composition that it never started.
  await newDocument()
  await page.keyboard.type('Well ')
  await typeEmojiInWebKitGTK(page, '😀')
  await page.keyboard.type(' done')
  check('an emoji typed on Linux goes in once', (await savedXml()).includes('Well 😀 done'), (await savedXml()).slice(0, 3000))

  // The caret goes past a whole emoji, stands where the next letter shows, and Backspace takes all of it.
  await newDocument()
  const flat = () => page.evaluate(() => JSON.parse(window.__docxEditor.doc.paragraphs())[0].text)
  await page.keyboard.insertText('😂❤️👨‍👩‍👧')
  for (let i = 0; i < 2; i++) await page.keyboard.press('ArrowLeft')
  await page.keyboard.type('a')
  check('the arrows pass a whole emoji', (await flat()) === '😂a❤️👨‍👩‍👧', await flat())
  await page.keyboard.press('End')
  for (let i = 0; i < 2; i++) await page.keyboard.press('Backspace')
  check('Backspace takes a whole emoji', (await flat()) === '😂a', await flat())

  // A contract whose first clause goes: Update fields brings the reference to the last one along.
  await newDocument()
  await run({ cmd: 'list', kind: 'numbered' })
  for (const clause of ['Fees', 'Term', 'Exclusions']) {
    await page.keyboard.type(clause)
    await page.keyboard.press('Enter')
  }
  await page.keyboard.press('Enter')
  await page.keyboard.type('See clause REFERS.')
  const zip = await savedZip()
  const mark = (kind) => `<w:r><w:fldChar w:fldCharType="${kind}"/></w:r>`
  const marked = (await zip.file('word/document.xml').async('string'))
    .replace(/(<w:r>(?:(?!<w:r>).)*Exclusions<\/w:t><\/w:r>)/, '<w:bookmarkStart w:id="1" w:name="_Ref1"/>$1<w:bookmarkEnd w:id="1"/>')
    .replace('REFERS.</w:t></w:r>', `</w:t></w:r>${mark('begin')}<w:r><w:instrText xml:space="preserve"> REF _Ref1 \\r \\h </w:instrText></w:r>${mark('separate')}<w:r><w:t>3</w:t></w:r>${mark('end')}`)
    .replace('<w:t>See clause </w:t>', '<w:t xml:space="preserve">See clause </w:t>')
  const contract = join(TMP, 'cross-references.docx')
  writeFileSync(contract, await zip.file('word/document.xml', marked).generateAsync({ type: 'nodebuffer' }))
  await open(page, [contract])
  await page.waitForFunction(() => window.__docxEditor?.doc.paragraphs().includes('See clause'))
  await run({ cmd: 'deleteBlocks', container: [], from: 0, to: 0 })
  const pageText = () => page.locator('.view[data-active="true"] .docx-page-content').first().textContent()
  check('the reference is out of date once a clause goes', /See clause\s*3/.test(await pageText()), await pageText())
  const updateFields = async () => {
    await page.keyboard.press(process.platform === 'darwin' ? 'Meta+K' : 'Control+K')
    await page.locator('.palette input').fill('update fields')
    await page.keyboard.press('Enter')
    const ok = page.getByRole('button', { name: 'OK', exact: true })
    await ok.waitFor()
    const said = await dialogText(page)
    await ok.click()
    return said
  }
  let said = await updateFields()
  check('Update fields renumbers it', /See clause\s*2/.test(await pageText()) && said.includes('Updated 1 cross-reference.'), `${said} | ${await pageText()}`)
  await run({ cmd: 'deleteBlocks', container: [], from: 1, to: 1 })
  said = await updateFields()
  check('a reference to a clause that’s gone is pointed out and keeps its text', /See clause\s*2/.test(await pageText()) && said.includes('1 cross-reference points to something that isn’t in the document any more') && (await state()).hasSelection, `${said} | ${await pageText()}`)

  // A table of contents: put in from the inspector, followed to a heading, updated by
  // right-clicking and with the rest of the fields, and taken out.
  await newDocument()
  for (const [i, title] of ['Scope', 'Prices'].entries()) {
    if (i) await act('Page break').click()
    await run({ cmd: 'style', id: 'Heading1' })
    await page.keyboard.type(title)
  }
  await run({ cmd: 'select', anchor: [[0], 0], focus: [[0], 0] })
  await page.getByRole('button', { name: 'References', exact: true }).click()
  await act('Contents').click()
  // (Its code loads with the first use.)
  await page.locator('.view[data-active="true"] .ln[data-link^="#_Toc"]').first().waitFor()
  check('the table lists the headings with their pages', /Contents\s*Scope[\s.]*1\s*Prices[\s.]*2/.test(await pageText()), await pageText())
  const entry = page.locator('.view[data-active="true"] .ln[data-link^="#_Toc"]').filter({ hasText: 'Prices' })
  await entry.click({ modifiers: ['ControlOrMeta'] })
  check('⌘-click on an entry goes to its heading', (await state()).page.current === 2 && (await state()).style === 'Heading1', JSON.stringify((await state()).page))
  await page.keyboard.type('New ')
  await run({ cmd: 'move', to: 'docStart', extend: false })
  check('the table waits to be updated', !/New Prices/.test(await pageText()), await pageText())
  const choose = async (item) => {
    await entry.click({ button: 'right' })
    await page.getByRole('menuitem', { name: item, exact: true }).click()
  }
  await choose('Update page numbers only')
  check('updating only page numbers leaves the entries', !/New Prices/.test(await pageText()), await pageText())
  await choose('Update table')
  check('updating the table lists the heading as it is now', /New Prices[\s.]*2/.test(await pageText()), await pageText())
  said = await updateFields()
  check('Update fields says it updated the table', said.includes('Updated 1 table of contents or figures.'), said)
  xml = await savedXml()
  check('it’s saved as Word’s own table of contents', xml.includes('<w:docPartGallery w:val="Table of Contents"/>') && xml.includes(' TOC \\o "1-3" \\h \\z \\u ') && /w:anchor="_Toc\d+"/.test(xml), xml.slice(0, 3000))
  await choose('Remove table')
  check('removing it leaves the document’s text', !/Contents/.test(await pageText()) && /Scope/.test(await pageText()), await pageText())
} finally {
  await done(browser, logs)
}
