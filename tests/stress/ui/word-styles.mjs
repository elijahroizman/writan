// Styles in Word documents, through the real controls: making one from the selection's look, changing
// one of Word's own, matching one to the selection, styles for words, deleting, small caps and letter
// spacing. Each is checked in the saved file, and by opening it again.
// SHOTS=dir saves screenshots.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { BASE, TMP, check as report, done, launch, open } from './harness.mjs'

const check = (name, ok, detail) => report(name, ok, ok ? '' : detail)
const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ timezoneId: 'America/New_York', locale: 'en-US' })
const run = (cmd) => page.evaluate((c) => window.__docxEditor.run(c), cmd)
const state = () => page.evaluate(() => window.__docxEditor.state)
const select = (block, from, to) => run({ cmd: 'select', anchor: [[block], from], focus: [[block], to] })
const shot = (name) => shots && page.screenshot({ path: join(shots, `${name}.png`) })
const menu = async (item) => {
  await page.getByRole('button', { name: 'Change styles' }).click()
  await page.getByRole('menuitem', { name: item }).click()
}
const dialog = page.locator('.style-dialog')
const field = (name) => dialog.getByLabel(new RegExp(`^${name}`))
/** Types a number in one of the dialog's fields. */
const fill = async (name, value) => {
  await field(name).fill(String(value))
  await field(name).blur()
}
const save = async () => {
  await dialog.locator('button[type=submit]').click()
  await dialog.waitFor({ state: 'detached' })
}

async function savedBytes() {
  return Buffer.from(
    await page.evaluate(async () => {
      const s = window.__workspace.useWorkspace.getState()
      return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
    }),
  )
}
async function saved() {
  const zip = await JSZip.loadAsync(await savedBytes())
  const [doc, styles] = await Promise.all(['word/document.xml', 'word/styles.xml'].map((p) => zip.file(p).async('string')))
  const style = (id) => new RegExp(`<w:style [^>]*w:styleId="${id}"[^>]*>.*?</w:style>`, 's').exec(styles)?.[0] ?? ''
  return { doc, styles, style }
}

try {
  await page.goto(BASE)
  await page.waitForSelector('.home', { timeout: 30000 })
  await page.getByRole('button', { name: 'New document', exact: true }).first().click()
  await page.waitForFunction(() => window.__docxEditor?.sizes.length)
  await page.locator('.docx-page').first().click({ position: { x: 300, y: 200 } })
  await page.keyboard.type('Quarterly review\nSales went up in every region.\nNote: figures are not final.\nCosts stayed level.')

  // A new style takes over the selection's look.
  await select(2, 0, 5)
  await page.getByRole('button', { name: 'Small caps', exact: true }).click()
  await page.getByLabel('Letter spacing').fill('1.5')
  await page.getByLabel('Letter spacing').press('Enter')
  let s = await state()
  check('small caps and letter spacing are on', s.smallCaps && s.spacing === 30, JSON.stringify(s))
  await shot('text')
  await menu('New style…')
  await dialog.waitFor()
  check('the dialog starts with the selection’s look', (await field('Letter spacing').inputValue()) === '1.5' && (await field('Small caps').getAttribute('aria-pressed')) === 'true')
  check('its name is ready to be typed over', await field('Name').evaluate((el) => el === document.activeElement && el.selectionEnd === el.value.length))
  await page.keyboard.type('normal')
  await dialog.getByRole('button', { name: 'Create' }).click()
  check('a name that’s taken is refused', (await dialog.getByRole('alert').textContent())?.includes('Another style has that name'))
  await field('Name').fill('Side note')
  await dialog.getByRole('button', { name: 'Text color: Red' }).click()
  await dialog.getByLabel('Next paragraph').selectOption({ label: 'Normal' })
  await fill('Before', 12)
  await fill('Left', 0.5)
  await shot('new-style')
  await save()
  s = await state()
  check('the selection is in it', s.style === 'Sidenote', JSON.stringify(s))
  check('the keyboard goes back to the document', await page.evaluate(() => document.activeElement === window.__docxEditor.input))
  let f = await saved()
  const made = f.style('Sidenote')
  check(
    'the file has the style as Word writes one',
    made ===
      '<w:style w:type="paragraph" w:customStyle="1" w:styleId="Sidenote"><w:name w:val="Side note"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:before="240"/><w:ind w:left="720"/></w:pPr><w:rPr><w:smallCaps/><w:color w:val="C00000"/><w:spacing w:val="30"/></w:rPr></w:style>',
    made,
  )
  check('the text has only the style', /<w:pStyle w:val="Sidenote"\/>/.test(f.doc) && !f.doc.includes('smallCaps') && !f.doc.includes('<w:spacing'), f.doc)

  // One of Word's own.
  await select(0, 0, 0)
  await page.locator('.ed-style-row:visible select').selectOption({ label: 'Heading 1' })
  await menu('Edit style…')
  check('one of Word’s own keeps its name', (await field('Name').count()) === 0)
  await dialog.getByRole('button', { name: 'Bold' }).click()
  await dialog.getByLabel('Font size').fill('24')
  await dialog.getByLabel('Font size').blur()
  await shot('edit-style')
  await save()
  s = await state()
  check('its text follows at once', s.bold && s.size === 48, JSON.stringify(s))
  await page.keyboard.press('ControlOrMeta+z')
  s = await state()
  check('undo takes the style’s change back', !s.bold && s.size === 32, JSON.stringify(s))
  await page.keyboard.press('ControlOrMeta+Shift+z')
  check('and redo makes it again', (await state()).bold)

  // Matching a style to the selection.
  await select(1, 0, 5)
  await run({ cmd: 'font', family: 'Georgia' })
  await menu('Update to match selection')
  await select(3, 0, 3)
  check('everything in the style matches', (await state()).font === 'Georgia')

  // A style for words, over a paragraph's.
  await select(3, 0, 5)
  await menu('New style…')
  await dialog.getByRole('radio', { name: 'Text' }).click()
  await field('Name').fill('Term')
  await dialog.getByRole('button', { name: 'Italic' }).click()
  await shot('text-style')
  await save()
  f = await saved()
  check('it’s on the words only', f.doc.includes('<w:rPr><w:rStyle w:val="Term"/></w:rPr><w:t>Costs</w:t>'), f.doc)
  check('the list shows it', (await page.locator('.ed-style-row select option:checked').textContent()) === 'Term')
  await select(3, 6, 8)
  check('and the paragraph’s beside it', (await page.locator('.ed-style-row select option:checked').textContent()) === 'Normal')
  await shot('styled')

  // Opened again, all of it is there.
  const path = join(TMP, 'styles.docx')
  const bytes = await savedBytes()
  writeFileSync(path, bytes)
  await open(page, [path])
  await page.waitForFunction(() => window.__docxEditor?.doc.styleOptions().includes('Side note') && !window.__docxEditor.state.canUndo)
  await page.locator('.docx-page:visible').first().waitFor()
  await select(2, 0, 4)
  s = await state()
  check('a reopened file looks the same', s.style === 'Sidenote' && s.smallCaps && s.spacing === 30 && s.color === 'C00000', JSON.stringify(s))

  // Deleting one someone made.
  await menu('Delete style')
  s = await state()
  check('its paragraphs go back to Normal', s.style === 'Normal' && !s.smallCaps, JSON.stringify(s))
  f = await saved()
  check('nothing of it is left', !f.styles.includes('Side') && !f.doc.includes('Sidenote'), f.styles)
  await page.getByRole('button', { name: 'Change styles' }).click()
  check('Word’s own can’t be deleted', (await page.getByRole('menuitem', { name: 'Delete style' }).count()) === 0)
  await page.keyboard.press('Escape')
} finally {
  await done(browser, logs)
}
