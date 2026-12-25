import { mkdirSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, check, done, TMP } from './harness.mjs'
const { browser, page, logs } = await launch()

let files = 0
/** Saves the open workbook with some of a part's markup changed, as another app might write it, and gives its path. Each has its own, or its tab would only be shown again. */
async function rewritten(part, ...changes) {
  const zip = await JSZip.loadAsync(Buffer.from(await page.evaluate(async () => Array.from(await window.__sheets.save()))))
  let xml = await zip.file(part).async('string')
  for (const [from, to] of changes) {
    if (!xml.match(from)) throw Error(`${from} isn't in ${part}`)
    xml = xml.replace(from, to)
  }
  zip.file(part, xml)
  const path = join(TMP, 'excel-visuals', `${++files}.xlsx`)
  mkdirSync(join(TMP, 'excel-visuals'), { recursive: true })
  writeFileSync(path, await zip.generateAsync({ type: 'nodebuffer' }))
  return path
}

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
  await dialog.getByRole('button', { name: 'OK' }).click()
  check('a refused value is not put in', await page.evaluate(() => !window.__sheets.doc.cell(0, 6, 0).includes('Lost')))
