import { resolve } from 'node:path'
import { launch, start, open, check, done } from './harness.mjs'
const { browser, page, logs } = await launch()

try {
  await start(page)
  await open(page, resolve(import.meta.dirname, '../samples/S2-xlsx-cf-validation-picture.xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length === 1)
  const view = page.locator('.view[data-active=true]')
  await page.evaluate(() => window.__sheets.run({ cmd: 'select', sheet: 0, anchor: [6, 0], focus: [6, 0] }))
  await view.locator('.sg-input').focus()
  await page.keyboard.type('Lost')
  await page.keyboard.press('Enter')
  const dialog = page.getByRole('alertdialog')
  await dialog.waitFor()
  check('a refused value explains why', (await dialog.textContent())?.includes('Pick Open, Late or Done'))
  await dialog.getByRole('button', { name: 'OK', exact: true }).click()
  check('a refused value is not put in', await page.evaluate(() => !window.__sheets.doc.cell(0, 6, 0).includes('Lost')))
} finally { await done(browser, logs) }
