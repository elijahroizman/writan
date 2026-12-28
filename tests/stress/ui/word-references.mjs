// Captions, cross-references, bookmarks and tables of figures in a Word document, from the inspector's dialogs, in the
// saved file and once it's opened again. SHOTS=dir saves screenshots.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { BASE, TMP, check as report, done, launch, open } from './harness.mjs'

const check = (name, ok, detail) => report(name, ok, ok ? '' : JSON.stringify(detail))
const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ timezoneId: 'America/New_York', locale: 'en-US' })
page.setDefaultTimeout(8000)
const run = (cmd) => page.evaluate((c) => window.__docxEditor.run(c), cmd)
const shot = (name) => shots && page.screenshot({ path: join(shots, `${name}.png`) })
const texts = () => page.evaluate(() => JSON.parse(window.__docxEditor.doc.paragraphs()).map((p) => p.text.replace(/￼/g, '')))
/** Waits for a paragraph that says this. */
const says = (text) => page.waitForFunction((t) => JSON.parse(window.__docxEditor.doc.paragraphs()).some((p) => p.text.replace(/￼/g, '') === t), text, { timeout: 10000 })
const caret = async (text, offset = 0) => {
  const at = await page.evaluate((t) => JSON.parse(window.__docxEditor.doc.paragraphs()).find((p) => p.text.replace(/￼/g, '').startsWith(t))?.path, text)
  await run({ cmd: 'select', anchor: [at, offset], focus: [at, offset] })
}
const bytes = async () =>
  Buffer.from(
    await page.evaluate(async () => {
      const s = window.__workspace.useWorkspace.getState()
      return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
    }),
  )
const xml = async (name = 'word/document.xml') => (await JSZip.loadAsync(await bytes())).file(name).async('string')
const act = (name) => page.locator('section.section:visible', { has: page.locator('.section-title', { hasText: /^References$/ }) }).getByRole('button', { name, exact: true }).click()
const dialog = page.locator('.style-dialog')
const field = (name) => dialog.locator('label.field', { has: page.locator('.field-label', { hasText: new RegExp(`^${name}$`) }) }).locator('select, input')
const side = (name) => dialog.getByRole('radio', { name })
const press = async (name) => {
  await dialog.getByRole('button', { name, exact: true }).click()
  await dialog.waitFor({ state: 'detached' })
}
const paragraph = async (text) => {
  await page.keyboard.press('Enter')
  await page.keyboard.type(text)
}

try {
  await page.goto(BASE)
  await page.waitForSelector('.home', { timeout: 30000 })
  await page.getByRole('button', { name: 'New document', exact: true }).first().click()
  await page.waitForFunction(() => window.__docxEditor?.sizes.length)
  await page.locator('.docx-page').first().click({ position: { x: 300, y: 200 } })
  await page.keyboard.type('Harbors')
  await run({ cmd: 'style', id: 'Heading1' })
  await paragraph('The harbor is quiet in the morning.')
  await page.keyboard.press('Enter')
  await run({ cmd: 'insertTable', rows: 2, cols: 2 })
  await page.keyboard.type('Boats')
  await caret('The harbor', 35)
  await page.keyboard.press('Enter')
  await page.evaluate(async () => {
    const c = Object.assign(document.createElement('canvas'), { width: 320, height: 120 })
    const g = c.getContext('2d')
    g.fillStyle = '#7aa7c7'
    g.fillRect(0, 0, 320, 120)
    g.fillStyle = '#31566e'
    g.fillRect(0, 80, 320, 40)
    const blob = await new Promise((r) => c.toBlob(r))
    window.__docxEditor.doc.insertImage(new Uint8Array(await blob.arrayBuffer()), 'image/png', 320, 120)
    window.__docxEditor.refresh()
  })
  // The picture, by its place in the text.
  const picture = await page.evaluate(() => JSON.parse(window.__docxEditor.doc.paragraphs()).find((p) => p.text === '￼').path)
  await run({ cmd: 'select', anchor: [picture, 0], focus: [picture, 1] })

  // Captions: for the picture, below it, and for the table, above it.
  const references = page.getByRole('button', { name: 'References', exact: true, expanded: false })
  await references.click()
  const clipped = await page.locator('.view[data-active="true"] .pane.right').evaluate((pane) => {
    pane.style.setProperty('--right-w', '200px')
    const labels = [...pane.querySelectorAll('.act-label')].filter((el) => el.scrollWidth > el.clientWidth).map((el) => el.textContent)
    pane.style.removeProperty('--right-w')
    return labels
  })
  check('Word actions fit the narrowest inspector', !clipped.length, clipped)
  await act('Caption')
  await dialog.waitFor()
  check('a picture’s caption is a figure’s, below it', (await field('Label').inputValue()) === 'Figure' && (await side('Below').getAttribute('aria-checked')) === 'true', await dialog.innerHTML())
  await field('Text').fill('The harbor at dawn')
  await shot('caption')
  await press('Add')
  await says('Figure 1 The harbor at dawn')
  await caret('Boats')
  await act('Caption')
  await dialog.waitFor()
  check('a table’s is a table’s, above it', (await field('Label').inputValue()) === 'Table' && (await side('Above').getAttribute('aria-checked')) === 'true', '')
  await field('Text').fill(': Boats by size')
  await press('Add')
  await says('Table 1: Boats by size')

  // One with a label of its own, numbered with letters.
  await caret('Harbors', 7)
  await act('Caption')
  await dialog.waitFor()
  await field('Label').selectOption({ label: 'New label…' })
  await dialog.getByRole('textbox', { name: 'New label' }).fill('Photo plate')
  await field('Numbers').selectOption('upperLetter')
  await press('Add')
  await says('Photo plate A')
  await page.keyboard.press('ControlOrMeta+z')
  check('one step takes it back', !(await texts()).includes('Photo plate A'), await texts())

  // The caret in a caption changes that one.
  await caret('Figure 1', 3)
  await act('Caption')
  await dialog.waitFor()
  check('a caption opens as it is', (await field('Text').inputValue()) === 'The harbor at dawn', await dialog.innerHTML())
  await field('Text').fill('The harbor at dusk')
  await press('Save')
  await says('Figure 1 The harbor at dusk')

  // A cross-reference to it, and what else there is.
  await caret('The harbor is', 34)
  await page.keyboard.type(', as in ')
  await act('Cross-reference')
  await dialog.waitFor()
  const kinds = await field('Refer to').locator('option').allInnerTexts()
  check('only what there is can be referred to', kinds.join() === 'Heading,Figure,Table', kinds)
  await field('Refer to').selectOption({ label: 'Figure' })
  await dialog.getByRole('button', { name: 'Figure 1 The harbor at dusk' }).click()
  await field('Show').selectOption({ label: 'Label and number' })
  await shot('cross-reference')
  await press('Insert')
  await says('The harbor is quiet in the morning, as in Figure 1.')
  const saved = await xml()
  check('it’s Word’s own field and bookmark', / REF _Ref\d+ \\h </.test(saved) && /<w:bookmarkStart w:id="\d+" w:name="_Ref\d+"\/>/.test(saved), saved.slice(0, 3000))

  // It follows the numbers, and changes in place.
  await caret('Harbors', 0)
  await act('Caption')
  await dialog.waitFor()
  await side('Above').click()
  await press('Add')
  await says('Figure 2 The harbor at dusk')
  await act('Update fields')
  await page.getByText('Updated 1 cross-reference').waitFor()
  await page.keyboard.press('Enter')
  await says('The harbor is quiet in the morning, as in Figure 2.')
  await caret('The harbor is', 45)
  await act('Cross-reference')
  await dialog.waitFor()
  check('a reference opens as it is', (await field('Show').inputValue()) === 'label' && (await dialog.locator('.list-item.active').innerText()).startsWith('Figure 2'), await dialog.innerHTML())
  await field('Show').selectOption({ label: 'Above or below' })
  await press('Save')
  await says('The harbor is quiet in the morning, as in below.')

  // ⌘-click goes to it.
  const spot = await page.evaluate(() => {
    const e = window.__docxEditor
    const [p, x, y, h] = e.overlay.caret
    return e.toClient(p, x - 6, y + h / 2)
  })
  await page.keyboard.down('ControlOrMeta')
  await page.mouse.click(spot.x, spot.y)
  await page.keyboard.up('ControlOrMeta')
  const at = await page.evaluate(() => {
    const at = JSON.parse(window.__docxEditor.doc.selection()).focus[0]
    return JSON.parse(window.__docxEditor.doc.paragraphs()).find((p) => p.path.join() === at.join())?.text.replace(/￼/g, '')
  })
  check('⌘-click on a reference goes to what it’s to', at === 'Figure 2 The harbor at dusk', at)

  // A bookmark, a table of figures, and both again from the saved file.
  await page.evaluate(() => {
    const p = JSON.parse(window.__docxEditor.doc.paragraphs()).find((p) => p.text.includes('quiet')).path
    window.__docxEditor.run({ cmd: 'select', anchor: [p, 14], focus: [p, 19] })
  })
  await act('Bookmark')
  await dialog.waitFor()
  await field('Name').fill('two words')
  check('a name Word doesn’t take can’t be added', await dialog.getByRole('button', { name: 'Add', exact: true }).isDisabled(), '')
  await shot('bookmark')
  await field('Name').fill('Quiet')
  await press('Add')
  await page.waitForFunction(() => window.__docxEditor.references()?.bookmarks[0]?.text === 'quiet')
  await caret('Figure 1', 0)
  await act('Table of figures')
  await dialog.waitFor()
  await shot('figures')
  await press('Insert')
  const listed = await xml()
  check('it lists the captions', / TOC \\h \\z \\c "Figure" /.test(listed) && (listed.match(/PAGEREF _Toc/g) ?? []).length === 2, listed.slice(0, 2000))
  await shot('document')
  const file = join(TMP, 'references.docx')
  writeFileSync(file, await bytes())
  await open(page, file)
  await page.waitForFunction(() => window.__docxEditor?.sizes.length)
  await page.evaluate(() => window.__docxEditor.loadCommands())
  const again = await page.evaluate(() => window.__docxEditor.references())
  check(
    'it’s all there once it’s opened again',
    again.labels.find((l) => l.label === 'Figure').captions.length === 2 && again.labels.find((l) => l.label === 'Table').captions[0].text === 'Table 1: Boats by size' && again.bookmarks[0].to.mark === 'Quiet',
    again,
  )
} catch (e) {
  await shot('failed')
  check('ran to the end', false, String(e.stack ?? e).slice(0, 800))
}
await done(browser, logs)
