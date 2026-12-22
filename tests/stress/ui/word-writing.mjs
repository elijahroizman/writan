// Everyday writing in Word documents, driven through the real controls: typing after choosing a
// style, page breaks, going to a heading from the Outline, printed headers, the font that new
// tables and headers start in, indents and spacing, footnotes, updating
// cross-references, and tables of contents.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { BASE, TMP, check as report, dialogText, done, launch, open } from './harness.mjs'

// Details (often the saved XML) are only worth reading when a check fails.
const check = (name, ok, detail) => report(name, ok, ok ? '' : detail)

let browser, page, logs
const run = (cmd) => page.evaluate((c) => window.__docxEditor.run(c), cmd)
const section = (name) => page.locator('section.section', { has: page.getByText(name, { exact: true }) }).first()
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
  const lists = section('Text').locator('select')
  await lists.nth(0).focus()
  await lists.nth(0).selectOption({ label: 'Heading 1' })
  await page.keyboard.type('Typed after the style')
  let xml = await savedXml()
  check('typing after choosing a style goes into the document', xml.includes('Typed after the style'), xml.slice(-600))
  check('and the paragraph has the style chosen', (await state()).style === 'Heading1', JSON.stringify((await state()).style))

  // A page break starts a new paragraph, so styling what follows leaves what came before alone.
  await newDocument()
  await page.keyboard.type('Title page')
  await act('Page break').click()
  await page.keyboard.type('Introduction')
  await run({ cmd: 'style', id: 'Heading1' })
  xml = await savedXml()
  const paras = xml.match(/<w:p[ >].*?<\/w:p>/gs) ?? []
  const intro = paras.find((p) => p.includes('Introduction')) ?? ''
  check('the text after a page break is its own paragraph', intro && !intro.includes('Title page'), xml.slice(-900))
  check('styling it leaves the text before the break alone', intro.includes('Heading1') && !(paras.find((p) => p.includes('Title page')) ?? '').includes('Heading1'), xml.slice(-900))
  check('and it is on the second page', (await page.evaluate(() => window.__docxEditor.overlay.caret?.[0])) === 1)

  // Going to a heading from the Outline scrolls there at once.
  await newDocument()
  for (let i = 0; i < 3; i++) {
    await run({ cmd: 'style', id: 'Heading1' })
    await page.keyboard.type(`Part ${i + 1}`)
    await page.keyboard.press('Enter')
    await run({ cmd: 'pageBreak' })
  }
  await page.waitForTimeout(500)
  const top = () => page.evaluate(() => document.querySelector('.docx-viewport').scrollTop)
  const end = await top()
  await page.locator('.outline-item').first().click()
  await page.waitForTimeout(300)
  check('clicking a heading in the Outline scrolls to it', (await top()) < end - 300, `${end} -> ${await top()}`)

  // Headers are pale on screen and black on paper.
  await newDocument()
  await act('Header').click()
  await page.keyboard.type('Running head')
  await run({ cmd: 'exitHeaderFooter' })
  await page.waitForTimeout(200)
  const opacity = () => page.evaluate(() => getComputedStyle(document.querySelector('.docx-page-content .gr.dim')).opacity)
  check('the header is pale while the body is edited', (await opacity()) === '0.5', await opacity())
  await page.emulateMedia({ media: 'print' })
  check('the header prints in full color', (await opacity()) === '1', await opacity())
  await page.emulateMedia({ media: 'screen' })

  // A new table and header start in the font of the text around them.
  await newDocument()
  await run({ cmd: 'font', family: 'Times New Roman' })
  await run({ cmd: 'size', halfPoints: 24 })
  await page.keyboard.type('Body text')
  await run({ cmd: 'insertTable', rows: 2, cols: 2 })
  let s = await state()
  check('a new table starts in the document’s font', s.font === 'Times New Roman' && s.size === 24, JSON.stringify([s.font, s.size]))
  await act('Header').click()
  s = await state()
  check('a new header starts in the document’s font', s.font === 'Times New Roman' && s.size === 24, JSON.stringify([s.font, s.size]))

  // Indents and spacing, as an MLA paper wants them.
  await newDocument()
  const paragraph = section('Paragraph')
  const field = (name) => paragraph.getByRole('textbox', { name, exact: true })
  await page.keyboard.type('A works cited entry long enough to run on to a second line of the page, so that its hanging indent shows there and nowhere else.')
  await paragraph.locator('select').nth(1).selectOption({ label: 'Hanging' })
  await field('After').fill('0')
  await field('After').press('Enter')
  await page.keyboard.type(' End.')
  const lines = await page.evaluate(() => {
    const r = (n) => n.getBoundingClientRect()
    const all = [...document.querySelectorAll('.docx-page-content span')].filter((n) => n.textContent.trim()).map(r)
    const top = Math.min(...all.map((b) => b.top))
    const left = (first) => Math.min(...all.filter((b) => b.top < top + 5 === first).map((b) => b.left))
    return left(false) - left(true)
  })
  check('a hanging indent moves the second line in', Number.isFinite(lines) && lines > 20, String(lines))
  check('Left still reads 0 and the special indent half an inch', (await field('Left').inputValue()) === '0' && (await field('Special indent by').inputValue()) === '0.5')
  xml = await savedXml()
  check('the file has the hanging indent and no space after', /<w:ind w:left="720" w:hanging="720"\/>/.test(xml) && /w:after="0"/.test(xml), xml.slice(-900))
  check('Enter in a field puts the keyboard back in the document', xml.includes('nowhere else. End.'), xml.slice(-900))
  await page.keyboard.press('Enter')
  await paragraph.locator('select').nth(1).selectOption({ label: 'First line' })
  await page.keyboard.type('Body')
  s = await state()
  check('First line indents the first line instead', s.indents.firstLine === 720 && s.indents.left === 0, JSON.stringify(s.indents))
  await run({ cmd: 'selectAll' })
  check('fields are empty where the paragraphs differ', (await field('Special indent by').inputValue()) === '' && (await field('After').inputValue()) === '0')

  // A footnote from the inspector: its text is typed at the foot of the page, and Esc goes back.
  await newDocument()
  await page.keyboard.type('Printing spread quickly')
  await act('Footnote').click()
  await page.keyboard.type('Eisenstein 1979, 12.')
  const note = await page.evaluate(() => ({ note: window.__docxEditor.state.note, y: window.__docxEditor.overlay.caret?.[2], h: window.__docxEditor.sizes[0][1] }))
  check('typing goes into the footnote at the foot of the page', note.note !== null && note.y > note.h * 0.7, JSON.stringify(note))
  await page.keyboard.press('Escape')
  await page.keyboard.type(' after 1450.')
  await page.keyboard.press('Home')
  await act('Footnote').click()
  await page.keyboard.type('An earlier one.')
  await page.keyboard.press('Escape')
  xml = await savedXml()
  const bodyText = xml.replace(/<w:footnoteReference w:id="(\d+)"\/>/g, '[$1]').replace(/<[^>]*>/g, '')
  check('Esc goes back to just after the mark, and the ids follow the text', bodyText === '[1]Printing spread quickly[2] after 1450.', bodyText)
  const notes = await savedXml('word/footnotes.xml')
  check('the file has both footnotes', notes.includes('Eisenstein 1979, 12.') && notes.includes('An earlier one.'), notes)
  const drawn = await page.locator('.docx-page-content').first().textContent()
  check('the page numbers them in the order of the text', /1\s*An earlier one\.\s*2\s*Eisenstein/.test(drawn), drawn)
  await act('Endnote').click()
  await page.keyboard.type('At the end.')
  await page.keyboard.press('Escape')
  check('an endnote goes in the same way', (await savedXml('word/endnotes.xml')).includes('At the end.') && (await state()).note === null)
  await act('Header').click()
  check('a header can’t have a footnote', await act('Footnote').isDisabled())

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
  await act('Contents').click()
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
