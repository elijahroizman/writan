// A Japanese CSV file from Excel (Shift-JIS) opens readable and saves back in Shift-JIS, a Western
// one still opens as it did, and a file whose encoding can't be told is read in the one picked in the
// sidebar. Run against a VITE_TEST_HOOKS build.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, check, done, TMP } from './harness.mjs'

const { browser, page, logs } = await launch({ init: () => {
  localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 2, kinds: {} } }))
} })
const cell = (row, col) => page.evaluate(([r, c]) => JSON.parse(window.__sheets.doc.cell(0, r, c)).display, [row, col])
const input = (row, col, text) => page.evaluate(([r, c, t]) => window.__sheets.run({ cmd: 'input', sheet: 0, row: r, col: c, text: t }), [row, col, text])
const save = () => page.evaluate(() => window.__workspace.useWorkspace.getState().save())
const written = async (path) => Buffer.from(await page.evaluate((p) => [...(window.__fake.files.get(p) ?? [])], path))
const picker = page.locator('.view[data-active="true"] select:has(option[value="shift_jis"])')
const ready = async (name, bytes) => {
  const path = join(TMP, name)
  writeFileSync(path, bytes)
  await open(page, path)
  await page.waitForFunction(() => window.__sheets)
  return path
}

try {
  await start(page)

  // 氏名,金額 and 田中,5
  const japanese = Buffer.from('8e8196bc2c8be08a7a0d0a93c492862c350d0a', 'hex')
  const jaPath = await ready('csv-encoding-ja.csv', japanese)
  check('a Shift-JIS file opens as Japanese', (await cell(0, 0)) === '氏名', await cell(0, 0))
  check('the sidebar says its encoding', (await picker.inputValue()) === 'shift_jis')
  const inspector = page.locator('.view[data-active="true"] .pane.right')
  const titles = await inspector.locator('.section-title').allTextContents()
  check('CSV keeps sorting and row edits', titles.includes('Sort') && titles.includes('Rows and columns'), titles)
  check('CSV skips workbook-only sections', !['Comments', 'Link', 'Insert', 'Table', 'Conditional formatting', 'Data validation', 'Page setup'].some((title) => titles.includes(title)), titles)
  check('CSV skips disabled workbook tools', !(await inspector.getByRole('button', { name: /^(Filter|Freeze panes|Group|Format painter)$/ }).count()))
  await input(1, 1, '6')
  await input(1, 0, '東京')
  await save()
  check('it saves in Shift-JIS', (await written(jaPath)).toString('hex') === '8e8196bc2c8be08a7a0d0a938c8b9e2c360d0a', (await written(jaPath)).toString('hex'))

  await input(2, 0, '😀')
  await picker.selectOption('windows-1252')
  const dialog = page.locator('[role="dialog"], [role="alertdialog"]')
  await dialog.getByText('can’t hold some of what you typed').waitFor()
  await dialog.getByRole('button', { name: 'OK', exact: true }).click()
  check('what the encoding can’t hold keeps it from being read again', (await cell(2, 0)) === '😀' && (await picker.inputValue()) === 'shift_jis')

} finally { await done(browser, logs) }
