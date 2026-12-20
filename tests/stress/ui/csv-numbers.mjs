// Bank exports open with their amounts and dates as numbers, the way pasting them gives them,
// and saving writes back every field that wasn't changed. Run against a VITE_TEST_HOOKS build.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, check, done, TMP } from './harness.mjs'

const { browser, page, logs } = await launch({ init: () => {
  localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 2, kinds: {} } }))
} })
const cell = (row, col) => page.evaluate(([r, c]) => JSON.parse(window.__sheets.doc.cell(0, r, c)), [row, col])
const input = (row, col, text) => page.evaluate(([r, c, t]) => window.__sheets.run({ cmd: 'input', sheet: 0, row: r, col: c, text: t }), [row, col, text])
const save = () => page.evaluate(() => window.__workspace.useWorkspace.getState().save())
const written = async (path) => Buffer.from(await page.evaluate((p) => [...(window.__fake.files.get(p) ?? [])], path))
const ready = async (path, header) => {
  await open(page, path)
  await page.waitForFunction((h) => {
    try { return JSON.parse(window.__sheets.doc.cell(0, 0, 1)).display === h } catch { return false }
  }, header)
}

try {
  await start(page)

  const us = 'Posting Date,Description,Amount,Balance\r\n03/15/2026,PAYROLL,4250.00,"5,312.30"\r\n03/16/2026,RENT,-1850.00,"3,462.30"\r\n03/17/2026,GROCERY,-62.30,"3,400.00"\r\n03/18/2026,ZIP,02134,+3\r\n'
  const usPath = join(TMP, 'csv-numbers-chase.csv')
  writeFileSync(usPath, us)
  await ready(usPath, 'Description')
  // Typing a cell's own text again marks the tab changed without changing a value.
  await input(1, 1, 'PAYROLL')
  await save()
  check('an unedited bank export saves back byte for byte', (await written(usPath)).equals(Buffer.from(us)), (await written(usPath)).toString())
  check('a date opens as a date', (await cell(1, 0)).display === '3/15/2026', (await cell(1, 0)).display)
  check('a ZIP code with a leading zero stays text', (await cell(4, 2)).display === '02134', (await cell(4, 2)).display)
  await input(6, 2, '=SUM(C2:C4)')
  check('amounts that end in 0 add up', (await cell(6, 2)).display === '2337.7', (await cell(6, 2)).display)
  await input(6, 3, '=AND(ISNUMBER(C3),ISNUMBER(C4),ISNUMBER(D2),ISNUMBER(A2))')
  check('amounts, balances and dates are numbers', (await cell(6, 3)).display === 'TRUE', (await cell(6, 3)).display)
  await input(1, 5, '-62.30')
  await input(1, 6, '03/15/2026')
  await input(1, 7, '=AND(F2=C4,G2=A2)')
  check('typing the same text gives the same values as opening it', (await cell(1, 7)).display === 'TRUE', (await cell(1, 7)).display)
  await input(1, 8, '=A2+30')
  check('a formula that gives a date shows a date', (await cell(1, 8)).display === '4/14/2026', (await cell(1, 8)).display)
  await save()
  check('typed amounts and dates save as typed', (await written(usPath)).toString().includes('PAYROLL,4250.00,"5,312.30",,-62.30,03/15/2026,TRUE,4/14/2026'), (await written(usPath)).toString())

  const de = '\ufeffBuchungstag;Empfänger;Betrag\r\n01.07.2026;Bäckerei Schäfer;-1.240,00\r\n02.07.2026;Gehalt;3.100,50\r\n'
  const dePath = join(TMP, 'csv-numbers-umsaetze.csv')
  writeFileSync(dePath, de)
  await ready(dePath, 'Empfänger')
  await input(1, 1, 'Bäckerei Schäfer')
  await save()
  check('a German export saves back byte for byte', (await written(dePath)).equals(Buffer.from(de)), (await written(dePath)).toString())
  check('a dotted date opens as a date', (await cell(1, 0)).display === '01.07.2026', (await cell(1, 0)).display)
  await input(3, 2, '=SUM(C2:C3)')
  check('decimal commas add up', (await cell(3, 2)).display === '1860.5', (await cell(3, 2)).display)
  await save()
  check('a new amount saves with a decimal comma', (await written(dePath)).toString().endsWith(';;1860,5\r\n'), (await written(dePath)).toString())

  const fr = 'Date;Libellé;Montant;Solde\r\n31/07/2026;Boulangerie;-62,30 €;1\u202f240,00 €\r\n01/08/2026;Salaire;2 500,00 €;3\u202f740,00 €\r\n'
  const frPath = join(TMP, 'csv-numbers-releve.csv')
  writeFileSync(frPath, fr)
  await ready(frPath, 'Libellé')
  await input(1, 1, 'Boulangerie')
  await save()
  check('amounts with the euro sign after them save back byte for byte', (await written(frPath)).equals(Buffer.from(fr)), (await written(frPath)).toString())
  await input(3, 2, '=SUM(C2:C3)')
  check('amounts with the sign after them and spaces between thousands add up', (await cell(3, 2)).display === '2437.7', (await cell(3, 2)).display)
  await input(3, 0, '=A2+1')
  check('a day-first date plus a day', (await cell(3, 0)).display === '01/08/2026', (await cell(3, 0)).display)
  await save()
  check('a formula date saves in the file\'s order', (await written(frPath)).toString().endsWith('01/08/2026;;2437,7\r\n'), (await written(frPath)).toString())
} finally { await done(browser, logs) }
