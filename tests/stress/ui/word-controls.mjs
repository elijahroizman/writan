// Content controls in a Word document: making each kind from the inspector, filling them in there and on the page, their
// settings, and what's in the saved file and once it's opened again. SHOTS=dir saves screenshots.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { BASE, check as report, done, inspectorTab, launch, open, TMP } from './harness.mjs'

const check = (name, ok, detail) => report(name, ok, ok ? '' : JSON.stringify(detail))
const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ timezoneId: 'America/New_York', locale: 'en-US' })
page.setDefaultTimeout(8000)
const run = (cmd) => page.evaluate((c) => window.__docxEditor.run(c), cmd)
const shot = (name) => shots && page.screenshot({ path: join(shots, `${name}.png`) })
const text = () => page.evaluate(() => JSON.parse(window.__docxEditor.doc.paragraphs()).map((p) => [...p.text].filter((_, i) => !p.marks?.includes(i)).join('')).join('|'))
const says = async (t) => {
  await page.waitForFunction((t) => JSON.parse(window.__docxEditor.doc.paragraphs()).map((p) => [...p.text].filter((_, i) => !p.marks?.includes(i)).join('')).join('|') === t, t, { timeout: 5000 }).catch(() => {})
  return text()
}
const bytes = async () =>
  Buffer.from(
    await page.evaluate(async () => {
      const s = window.__workspace.useWorkspace.getState()
      return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
    }),
  )
const section = (name) => page.locator('section.section:visible', { has: page.locator('.section-title', { hasText: new RegExp(`^${name}$`) }) })
const field = (of, name) => section(of).locator('label.field', { has: page.locator('.field-label', { hasText: new RegExp(`^${name}$`) }) }).locator('select, input')
const insert = async (kind) => {
  await inspectorTab(page, 'Insert')
  await section('Insert').getByRole('button', { name: 'Form control', exact: true }).click()
  await page.getByRole('menuitem', { name: kind, exact: true }).click()
  // Its settings, in Main.
  await section(kind).waitFor()
}
const type = (t) => page.keyboard.type(t)
/** The end of the document, out of the control there. */
const next = async (label) => {
  await run({ cmd: 'move', to: 'docEnd', extend: false })
  await page.evaluate(() => window.__docxEditor.focus())
  await page.keyboard.press('Enter')
  await type(label)
}

try {
  await page.goto(BASE)
  await page.waitForSelector('.home', { timeout: 30000 })
  await page.getByRole('button', { name: 'New document', exact: true }).first().click()
  await page.waitForFunction(() => window.__docxEditor?.sizes.length)
  await page.locator('.docx-page').first().click({ position: { x: 300, y: 200 } })

  await type('Name: ')
  await insert('Text')
  check('a new control asks for something', (await says('Name: Enter text')) === 'Name: Enter text', await text())
  await type('Ada')
  check('typing goes in its place', (await says('Name: Ada')) === 'Name: Ada', await text())
  await field('Text', 'Title').fill('Full name')
  await field('Text', 'Placeholder').fill('Your name')
  await field('Text', 'Placeholder').press('Tab')
  await shot('text')

  await next('Agree: ')
  await insert('Check box')
  const box = page.locator('.wp-control').first()
  await box.waitFor()
  const at = await box.boundingBox()
  await page.mouse.click(at.x + at.width / 2, at.y + at.height / 2)
  check('a click checks the box', (await says('Name: Ada|Agree: ☒')) === 'Name: Ada|Agree: ☒', await text())
  await section('Check box').getByLabel('Checked').uncheck()
  check('and so does the inspector', (await says('Name: Ada|Agree: ☐')) === 'Name: Ada|Agree: ☐', await text())
  await page.mouse.click(at.x + at.width / 2, at.y + at.height / 2)
  await says('Name: Ada|Agree: ☒')

  await next('Size: ')
  await insert('Drop-down list')
  await section('Drop-down list').getByLabel('Choices, one on each line').fill('Small\nLarge')
  await section('Drop-down list').getByLabel('Choices, one on each line').blur()
  await page.getByRole('button', { name: 'Choices', exact: true }).click()
  await shot('choices')
  await page.getByRole('menuitem', { name: 'Large', exact: true }).click()
  check('a choice is picked on the page', (await says('Name: Ada|Agree: ☒|Size: Large')).endsWith('Size: Large'), await text())
  await type('x')
  check('nothing can be typed in a list', (await text()).endsWith('Size: Large'), await text())
  await page.locator('.arrival', { hasText: 'can’t be changed' }).waitFor()
  await shot('list')

  await next('Day: ')
  await insert('Date')
  await field('Date', 'Date').fill('2026-12-28')
  check('a day is written as its format says', (await says('Name: Ada|Agree: ☒|Size: Large|Day: 12/28/2026')).endsWith('Day: 12/28/2026'), await text())
  await field('Date', 'Format').selectOption('d MMMM yyyy')
  check('and changes with it', (await says('Name: Ada|Agree: ☒|Size: Large|Day: 28 December 2026')).endsWith('Day: 28 December 2026'), await text())
  await section('Date').getByLabel('Can’t be deleted').check()
  await shot('date')

  await next('Photo: ')
  await insert('Picture')
  await shot('picture')

  const saved = await bytes()
  const zip = await JSZip.loadAsync(saved)
  const xml = await zip.file('word/document.xml').async('string')
  const has = (...parts) => parts.filter((p) => !xml.includes(p))
  const missing = has('<w:alias w:val="Full name"/>', '<w14:checked w14:val="1"/>', '<w:listItem w:displayText="Small" w:value="Small"/>', 'w:fullDate="2026-12-28T00:00:00Z"', '<w:lock w:val="sdtLocked"/>', '<w:picture/>', '<w:dateFormat w:val="d MMMM yyyy"/>')
  check('they’re in the file as Word writes them', !missing.length && !xml.includes('writan:'), missing)
  const glossary = await zip.file('word/glossary/document.xml').async('string')
  check('with their placeholders', glossary.includes('Your name') && glossary.includes('Choose an item'), glossary.slice(0, 500))

  const file = join(TMP, 'controls.docx')
  writeFileSync(file, saved)
  await open(page, file)
  await page.waitForFunction(() => window.__docxEditor?.sizes.length && !window.__docxEditor.state.dirty)
  const name = await page.evaluate(() => JSON.parse(window.__docxEditor.doc.paragraphs())[0])
  await run({ cmd: 'select', anchor: [name.path, name.text.indexOf('Ada')], focus: [name.path, name.text.indexOf('Ada') + 3] })
  await page.evaluate(() => window.__docxEditor.focus())
  await page.keyboard.press('Backspace')
  check('emptied, it asks again', (await says('')).startsWith('Name: Your name|'), await text())
  await page.keyboard.press('ControlOrMeta+z')
  check('undo brings back what it said', (await text()).startsWith('Name: Ada|'), await text())
  await section('Text').getByRole('button', { name: 'Remove control' }).click()
  await section('Text').getByRole('button', { name: 'Remove control' }).waitFor({ state: 'detached' })
  check('taken away, its text stays', (await text()).startsWith('Name: Ada|'), await text())
} catch (e) {
  check('ran to the end', false, String(e.stack ?? e))
  await shot('failed')
}
await done(browser, logs)
