// Marking entries for an index in a Word document, and putting the index in, changing it and taking it out, from the
// inspector's dialogs, in the saved file and once it's opened again. SHOTS=dir saves screenshots.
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
const says = (text) => page.waitForFunction((t) => JSON.parse(window.__docxEditor.doc.paragraphs()).some((p) => p.text.replace(/￼/g, '') === t), text, { timeout: 10000 })
const select = async (text, word) => {
  const [path, from] = await page.evaluate(
    ([t, w]) => {
      const p = JSON.parse(window.__docxEditor.doc.paragraphs()).find((p) => p.text.startsWith(t))
      return [p.path, w ? p.text.indexOf(w) : p.text.length]
    },
    [text, word],
  )
  await run({ cmd: 'select', anchor: [path, from], focus: [path, from + (word?.length ?? 0)] })
}
const bytes = async () =>
  Buffer.from(
    await page.evaluate(async () => {
      const s = window.__workspace.useWorkspace.getState()
      return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
    }),
  )
const xml = async () => (await JSZip.loadAsync(await bytes())).file('word/document.xml').async('string')
const act = (name) => page.locator('section.section:visible', { has: page.locator('.section-title', { hasText: /^References$/ }) }).getByRole('button', { name, exact: true }).click()
const dialog = page.locator('.style-dialog')
const field = (name) => dialog.locator('label.field', { has: page.locator('.field-label', { hasText: new RegExp(`^${name}$`) }) }).locator('select, input')
const press = async (name) => {
  await dialog.getByRole('button', { name, exact: true }).click()
  await dialog.waitFor({ state: 'detached' })
}
const entries = () => page.evaluate(() => window.__docxEditor.references().entries.map((e) => [...e.levels, e.see].filter(Boolean).join('/')))

try {
  await page.goto(BASE)
  await page.waitForSelector('.home', { timeout: 30000 })
  await page.getByRole('button', { name: 'New document', exact: true }).first().click()
  await page.waitForFunction(() => window.__docxEditor?.sizes.length)
  await page.locator('.docx-page').first().click({ position: { x: 300, y: 200 } })
  for (const line of ['A harbor shelters boats.', 'Every harbor has a pilot.', 'Tides move the boats.']) {
    await page.keyboard.type(line)
    await page.keyboard.press('Enter')
  }

  // The selected word is the entry, and every paragraph with it can be marked at once.
  await select('A harbor', 'harbor')
  await page.getByRole('button', { name: 'References', exact: true }).click()
  await act('Index entry')
  await dialog.waitFor()
  check('the entry starts as what’s selected', (await field('Entry').inputValue()) === 'harbor', await dialog.innerHTML())
  await dialog.getByRole('checkbox', { name: 'Mark “harbor” in every paragraph' }).click()
  await shot('index-entry')
  await press('Mark')
  check('each paragraph with it is marked', (await entries()).join() === 'harbor,harbor', await entries())
  check('and nothing shows in the text', (await texts())[0] === 'A harbor shelters boats.', await texts())
  await page.keyboard.press('ControlOrMeta+z')
  check('one step takes them back', (await entries()).length === 0, await entries())
  await page.keyboard.press('ControlOrMeta+Shift+z')
  await page.waitForFunction(() => window.__docxEditor.references().entries.length === 2)

  // A subentry with a bold number, and one that points elsewhere.
  await select('Tides', 'boats')
  await act('Index entry')
  await dialog.waitFor()
  await field('Subentry').fill('at high tide')
  await dialog.getByRole('checkbox', { name: 'Bold page number' }).click()
  await press('Mark')
  await select('Every harbor', 'pilot')
  await act('Index entry')
  await dialog.waitFor()
  await field('Points to').selectOption({ label: 'Another entry' })
  const box = dialog.getByRole('textbox', { name: 'Another entry' })
  check('an entry can’t point to nothing', (await box.inputValue()) === 'See ', '')
  await box.fill('See harbor')
  await press('Mark')
  check('all of them are there', (await entries()).join() === 'harbor,harbor,pilot/See harbor,boats/at high tide', await entries())

  // The index, at the end.
  await run({ cmd: 'select', anchor: [[3], 0], focus: [[3], 0] })
  await act('Index')
  await dialog.waitFor()
  await dialog.getByRole('checkbox', { name: 'Letter above its entries' }).click()
  await dialog.getByRole('checkbox', { name: 'Page numbers at the right' }).click()
  await shot('index-dialog')
  await press('Insert')
  await says('harbor\t1')
  const made = (await texts()).slice(3).filter(Boolean)
  check('it lists what’s marked', made.join('|') === 'B|boats|at high tide\t1|H|harbor\t1|P|pilot\tSee harbor', made)
  const saved = await xml()
  check('it’s Word’s own field, in two columns', saved.includes('<w:tab/><w:instrText xml:space="preserve">" \\h "A" \\c "2" </w:instrText>') && saved.includes('w:num="2"') && saved.includes(' XE "boats:at high tide" \\b '), saved.slice(0, 3000))
  await shot('index')

  // One more of each kind of change: an entry from the list, and how the index looks.
  await act('Index entry')
  await dialog.waitFor()
  await dialog.getByRole('button', { name: 'boats › at high tide' }).click()
  check('an entry opens as it is', (await field('Subentry').inputValue()) === 'at high tide' && (await dialog.getByRole('checkbox', { name: 'Bold page number' }).getAttribute('aria-checked')) !== 'false', await dialog.innerHTML())
  await shot('index-entries')
  await field('Entry').fill('ships')
  await press('Save')
  await act('Update fields')
  await page.getByText('Updated 1 index.').waitFor()
  await page.keyboard.press('Enter')
  await says('ships')
  await select('ships')
  await act('Index')
  await dialog.waitFor()
  check('the index opens as it is', (await dialog.getByRole('button', { name: 'Remove', exact: true }).isVisible()) && (await field('Columns').inputValue()) === '2', await dialog.innerHTML())
  await field('Columns').selectOption('1')
  await dialog.getByRole('checkbox', { name: 'Page numbers at the right' }).click()
  await press('Save')
  await says('pilot. See harbor')
  check('its columns are gone from the file', !(await xml()).includes('w:num="2"'), '')

  const file = join(TMP, 'index.docx')
  writeFileSync(file, await bytes())
  await open(page, file)
  await page.waitForFunction(() => window.__docxEditor?.sizes.length && JSON.parse(window.__docxEditor.doc.paragraphs()).some((p) => p.text === 'ships'))
  await page.evaluate(() => window.__docxEditor.loadCommands())
  await select('ships')
  const again = await page.evaluate(() => window.__docxEditor.references())
  check('it’s all there once it’s opened again', again.entries.length === 4 && again.index?.look.headings && again.index.look.columns === 1, again)

  // The right-click menu has it too.
  const spot = await page.evaluate(() => {
    const e = window.__docxEditor
    const [p, x, y, h] = e.overlay.caret
    return e.toClient(p, x - 4, y + h / 2)
  })
  await page.mouse.click(spot.x, spot.y, { button: 'right' })
  await page.getByRole('menuitem', { name: 'Remove index' }).click()
  await page.waitForFunction(() => !JSON.parse(window.__docxEditor.doc.paragraphs()).some((p) => p.text === 'ships'))
  check('it can be taken out, and the entries stay', (await entries()).length === 4, await entries())
} catch (e) {
  await shot('failed')
  check('ran to the end', false, String(e.stack ?? e).slice(0, 800))
}
await done(browser, logs)
