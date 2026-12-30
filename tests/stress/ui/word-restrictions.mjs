// What a Word document lets people do with it: putting a restriction on from the inspector, with a password and with some
// text left open, what then can and can't be changed, comments, and taking it off again. SHOTS=dir saves screenshots.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { BASE, check as report, done, giveName, inspectorTab, launch, open, TMP } from './harness.mjs'

const check = (name, ok, detail) => report(name, ok, ok ? '' : JSON.stringify(detail))
const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ timezoneId: 'America/New_York', locale: 'en-US' })
page.setDefaultTimeout(8000)
const run = (cmd) => page.evaluate((c) => window.__docxEditor.run(c), cmd)
const shot = (name) => shots && page.screenshot({ path: join(shots, `${name}.png`) })
const paragraphs = () => page.evaluate(() => JSON.parse(window.__docxEditor.doc.paragraphs()))
const text = async () => (await paragraphs()).map((p) => p.text.replaceAll('￼', '')).join('|')
const type = async (n, at, t) => {
  const p = (await paragraphs())[n]
  const i = p.text.indexOf(at) + at.length
  await run({ cmd: 'select', anchor: [p.path, i], focus: [p.path, i] })
  await page.evaluate(() => window.__docxEditor.focus())
  await page.keyboard.type(t)
}
// In a block of its own, or in Comments once there are restrictions.
const section = page.locator('.pane.right:visible')
const editing = section.locator('label.field', { has: page.locator('.field-label', { hasText: /^Editing$/ }) }).locator('select')
const dialog = page.locator('.style-dialog')
const field = (name) => dialog.locator('label.field', { has: page.locator('.field-label', { hasText: name }) }).locator('input')
const bytes = async () =>
  Buffer.from(
    await page.evaluate(async () => {
      const s = window.__workspace.useWorkspace.getState()
      return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
    }),
  )
const restriction = () => page.evaluate(() => window.__docxEditor.state.restriction?.kind ?? null)

try {
  await page.goto(BASE)
  await page.waitForSelector('.home', { timeout: 30000 })
  await page.getByRole('button', { name: 'New document', exact: true }).first().click()
  await page.waitForFunction(() => window.__docxEditor?.sizes.length)
  await page.locator('.docx-page').first().click({ position: { x: 300, y: 200 } })
  await page.keyboard.type('Name here')
  await page.keyboard.press('Enter')
  await page.keyboard.type('Closed text')

  const [first] = await paragraphs()
  await run({ cmd: 'select', anchor: [first.path, 5], focus: [first.path, 9] })
  await inspectorTab(page, 'Document')
  await editing.selectOption('readOnly')
  await field(/^Password/).fill('open sesame')
  await field(/^Type it again/).fill('open sesam')
  await dialog.getByRole('button', { name: 'Restrict', exact: true }).click()
  await dialog.getByText('aren’t the same').waitFor()
  await field(/^Type it again/).fill('open sesame')
  await dialog.getByLabel('The selected text can still be edited').check()
  await shot('restrict')
  await dialog.getByRole('button', { name: 'Restrict', exact: true }).click()
  await dialog.waitFor({ state: 'detached' })
  await type(1, 'Closed', 'X')
  check('the rest can’t be changed', (await text()) === 'Name here|Closed text', await text())
  await page.locator('.arrival', { hasText: 'only for reading' }).waitFor()
  await type(0, 'he', 'X')
  check('what’s left open can', (await text()) === 'Name heXre|Closed text', await text())
  await inspectorTab(page, 'Document')
  check('nothing can be tracked or commented on', await section.getByRole('switch', { name: 'Track changes' }).isDisabled())
  await shot('read-only')

  const file = join(TMP, 'restricted.docx')
  const saved = await bytes()
  writeFileSync(file, saved)
  const settings = await (await JSZip.loadAsync(saved)).file('word/settings.xml').async('string')
  check('it’s in the file with its password’s hash', /<w:documentProtection w:edit="readOnly" w:enforcement="1" [^>]*w:cryptAlgorithmSid="14"[^>]* w:hash="[^"]{88}"/.test(settings), settings.slice(0, 600))
  await open(page, file)
  await page.waitForFunction(() => window.__docxEditor?.state.restriction && !window.__docxEditor.state.dirty)
  await type(1, 'Closed', 'X')
  check('it holds once it’s opened again', (await text()) === 'Name heXre|Closed text', await text())
  await inspectorTab(page, 'Document')
  await editing.selectOption('')
  await field(/^Current password/).fill('wrong')
  await dialog.getByRole('button', { name: 'Remove', exact: true }).click()
  await dialog.getByText('That isn’t the password.').waitFor()
  check('the wrong password doesn’t take it off', (await restriction()) === 'readOnly')
  await field(/^Current password/).fill('open sesame')
  await dialog.getByRole('button', { name: 'Remove', exact: true }).click()
  await dialog.waitFor({ state: 'detached' })
  await type(1, 'Closed', '!')
  check('the right one does', (await text()) === 'Name heXre|Closed! text' && (await restriction()) === null, await text())

  // Without a password, only comments, and only tracked changes.
  await inspectorTab(page, 'Document')
  await editing.selectOption('comments')
  await dialog.getByRole('button', { name: 'Restrict', exact: true }).click()
  await dialog.waitFor({ state: 'detached' })
  const second = (await paragraphs())[1]
  await run({ cmd: 'select', anchor: [second.path, 0], focus: [second.path, 6] })
  await inspectorTab(page, 'Edit')
  await section.getByRole('button', { name: 'Insert comment' }).click()
  await section.getByPlaceholder('Add a comment').fill('Why?')
  await section.getByRole('button', { name: 'Comment', exact: true }).click()
  await giveName(page, 'Ada').catch(() => {})
  await section.getByText('Why?').waitFor()
  await type(1, 'Closed', 'X')
  check('only comments go in', (await text()) === 'Name heXre|Closed! text', await text())
  await inspectorTab(page, 'Document')
  await editing.selectOption('trackedChanges')
  await dialog.getByRole('button', { name: 'Restrict', exact: true }).click()
  await dialog.waitFor({ state: 'detached' })
  await type(1, 'Closed', 'X')
  await inspectorTab(page, 'Edit')
  check('then only tracked changes', (await page.evaluate(() => window.__docxEditor.revisions().length)) === 1 && (await section.getByRole('button', { name: 'Accept all' }).isDisabled()))
  await shot('tracked')
  await inspectorTab(page, 'Document')
  await editing.selectOption('')
  await page.waitForFunction(() => !window.__docxEditor.state.restriction)
  check('with no password, nothing’s asked to take it off', (await dialog.count()) === 0)
} catch (e) {
  await shot('failed')
  check('ran to the end', false, String(e.stack ?? e).slice(0, 800))
}
await done(browser, logs)
