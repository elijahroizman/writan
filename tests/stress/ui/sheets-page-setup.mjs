// Changing a sheet's page setup in the inspector: what's set is what prints, is in the saved file, and
// goes away again.
import JSZip from 'jszip'
import { check, done, inspectorTab, launch, settled, start } from './harness.mjs'

const { browser, page, logs } = await launch({ viewport: { width: 1400, height: 1150 }, timezoneId: 'America/New_York' })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  await page.evaluate(() => {
    const e = window.__sheets
    const rows = Array.from({ length: 60 }, (_, r) => Array.from({ length: 18 }, (_, c) => `r${r}c${c}`).join('\t'))
    e.run({ cmd: 'paste', sheet: 0, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: rows.join('\n') })
  })
  const view = page.locator('.view[data-active="true"]')
  const section = view.locator('.section', { has: page.locator('.section-title', { hasText: 'Page setup' }) })
  const setup = () => page.evaluate(() => window.__sheets.pageSetup(0))
  const type = async (label, text) => {
    const field = section.getByLabel(label, { exact: true }).or(section.locator('.field', { has: page.getByText(label, { exact: true }) }).locator('input')).first()
    await field.fill(text)
    await field.press('Enter')
  }
  const selects = section.locator('select')

  // A sheet that says nothing prints on its side, shrunk to a page across. Changing the paper keeps that.
  await inspectorTab(page, 'Document')
  await selects.first().waitFor()
  check('a new sheet shows how it prints', (await section.getByRole('radio', { name: 'Landscape' }).getAttribute('aria-checked')) === 'true' && (await selects.nth(1).inputValue()) === '1,0')
  await selects.first().selectOption({ label: 'A4' })
  const first = await setup()
  check('changing the paper changes only that', first.own && first.paperCode === 9 && first.landscape && first.fit?.join() === '1,0', JSON.stringify(first))

  await section.getByRole('radio', { name: 'Portrait' }).click()
  await selects.nth(1).selectOption('percent')
  await type('Scale', '90')
  await type('Left', '0.5')
  await type('Print area', 'a1:h50')
  await type('Rows to repeat', '1')
  await type('Columns to repeat', 'A')
  await section.getByRole('switch', { name: 'Gridlines' }).click()
  const now = await settled(setup, (s) => s.gridlines)
  check('the fields change the sheet', !now.landscape && now.fit === null && now.scale === 90 && now.margins[0] === 36 && now.area === 'A1:H50' && now.titleRows?.join() === '0,1' && now.titleCols?.join() === '0,1' && now.gridlines, JSON.stringify(now))
  await type('Print area', 'nonsense')
  check('one that can’t be read says so and stays', (await section.getByRole('alert').textContent()) === 'Type cells like A1:F40.' && (await section.getByLabel('Print area', { exact: true }).inputValue()) === 'A1:H50')

  // Page breaks go where the selected cell is, and show on the sheet.
  await page.evaluate(() => window.__sheets.run({ cmd: 'select', sheet: 0, anchor: [20, 4], focus: [20, 4] }))
  const breaks = async (item) => {
    await section.getByRole('button', { name: 'Page breaks' }).click()
    await page.getByRole('menuitem', { name: item }).click()
  }
  await breaks('Break above row 21')
  await breaks('Break left of column E')
  const cut = await setup()
  check('page breaks are put in', cut.rowBreaks.join() === '20' && cut.colBreaks.join() === '4' && (await view.locator('.sg-body .sg-break:not(.own)').count()) === 2, JSON.stringify([cut.rowBreaks, cut.colBreaks]))

  // Headers and footers, with a field put in at the caret.
  await section.getByRole('button', { name: 'Header and footer…' }).click()
  const dialog = page.getByRole('dialog', { name: 'Header and footer' })
  await dialog.getByLabel('Header, left').fill('Q1 & Q2')
  await dialog.getByLabel('Footer, center').fill('Page ')
  await dialog.getByRole('button', { name: 'Page number' }).click()
  await dialog.getByLabel('Different first page').check()
  await dialog.getByLabel('Header, right').fill('Cover')
  await dialog.getByRole('button', { name: 'Done' }).click()
  await dialog.waitFor({ state: 'detached' })
  const { texts } = await setup()
  check('headers and footers are set', texts.usual.join('|') === '&LQ1 && Q2|&CPage &P' && texts.first?.join('|') === '&RCover|', JSON.stringify(texts))

  const saved = async () => JSZip.loadAsync(new Uint8Array(await page.evaluate(() => [...window.__sheets.save()])))
  const zip = await saved()
  const part = (z, name) => z.file(name).async('string')
  const sheet = await part(zip, 'xl/worksheets/sheet1.xml')
  const wanted = ['<pageSetup paperSize="9" scale="90" orientation="portrait"', '<oddFooter>&amp;CPage &amp;P</oddFooter>', '<brk id="20" max="16383" man="1"/>', '<brk id="4" max="1048575" man="1"/>', 'gridLines="1"']
  const missing = wanted.filter((w) => !sheet.includes(w) && !(w.startsWith('<pageSetup') && /<pageSetup(?=[^>]*paperSize="9")(?=[^>]*scale="90")(?=[^>]*orientation="portrait")/.test(sheet)))
  check('it’s all in the saved file', !missing.length && /Print_Area[^>]*>Sheet1!\$A\$1:\$H\$50</.test(await part(zip, 'xl/workbook.xml')), missing.join())

  const printed = await page.evaluate(async () => {
    const editor = window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId)
    window.print = () => {}
    await editor.print()
    return [...document.querySelectorAll('#print-root .print-page')].map((p) => p.textContent)
  })
  check('and in what prints', printed.length === 4 && printed[0].includes('Cover') && printed[1].includes('Q1 & Q2') && printed[1].includes('Page 2') && printed[1].includes('r0c0') && printed[3].includes('r49c7') && !printed.join().includes('r50c'), printed.map((t) => t.slice(0, 30)).join(' | '))

  await breaks('Remove all page breaks')
  await type('Print area', '')
  await type('Rows to repeat', '')
  await type('Columns to repeat', '')
  const cleared = await setup()
  check('each can be taken away', !cleared.rowBreaks.length && !cleared.colBreaks.length && !cleared.area && !cleared.titleRows && !cleared.titleCols && !(await part(await saved(), 'xl/workbook.xml')).includes('Print_'))
  await page.evaluate(() => window.__sheets.run({ cmd: 'undo' }))
  check('and undone', (await setup()).titleCols?.join() === '0,1')
} finally {
  await done(browser, logs)
}
