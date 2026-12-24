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
const dirty = () => page.evaluate(() => { const s = window.__workspace.useWorkspace.getState(); return s.tabs.find((t) => t.id === s.activeId).dirty })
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
  await input(1, 1, '6')
  await input(1, 0, '東京')
  await save()
  check('it saves in Shift-JIS', (await written(jaPath)).toString('hex') === '8e8196bc2c8be08a7a0d0a938c8b9e2c360d0a', (await written(jaPath)).toString('hex'))

  const western = Buffer.from('Libell\xe9;Montant\r\nl\x92\xe9t\xe9;5\r\n', 'latin1')
  await ready('csv-encoding-fr.csv', western)
  check('a Western file opens as before', (await cell(0, 0)) === 'Libellé' && (await cell(1, 0)) === 'l’été', await cell(1, 0))

  // ﾀﾅｶ in half-width katakana, which could be ÀÅ¶.
  const unsure = Buffer.from('c0c5b62c310d0a', 'hex')
  const unsurePath = await ready('csv-encoding-unsure.csv', unsure)
  check('a file that could be either opens as Western', (await cell(0, 0)) === 'ÀÅ¶', await cell(0, 0))
  await picker.selectOption('shift_jis')
  await page.locator('.view[data-active="true"] .sg-cells').getByText('ﾀﾅｶ').waitFor()
  check('picking Japanese reads it again', (await cell(0, 0)) === 'ﾀﾅｶ', await cell(0, 0))
  check('picking an encoding isn’t a change to save', !(await dirty()))
  const copied = await page.evaluate(async () => {
    const { convert } = await window.__loadPdfOcrTestApi()
    const s = window.__workspace.useWorkspace.getState()
    return convert.tabToMarkdown(s.tabs.find((t) => t.id === s.activeId))
  })
  check('converting it uses the encoding picked', copied.includes('ﾀﾅｶ'), copied)
  await input(1, 0, '東京')
  await save()
  check('it saves in the encoding picked', (await written(unsurePath)).toString('hex') === 'c0c5b62c310d0a938c8b9e0d0a', (await written(unsurePath)).toString('hex'))

  await input(2, 0, '😀')
  await picker.selectOption('windows-1252')
  const dialog = page.locator('[role="dialog"], [role="alertdialog"]')
  await dialog.getByText('can’t hold some of what you typed').waitFor()
  await dialog.getByRole('button', { name: 'OK' }).click()
  check('what the encoding can’t hold keeps it from being read again', (await cell(2, 0)) === '😀' && (await picker.inputValue()) === 'shift_jis')

  await ready('csv-encoding-bom.csv', '\ufeffé,1\r\n')
  check('a file that says it’s Unicode has nothing to pick', (await picker.count()) === 0)
} finally { await done(browser, logs) }
