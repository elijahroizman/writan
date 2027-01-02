// The layout check's sidebar block: it lists each problem in the samples built by
// tests/stress/gen/layout-check-samples.py, selects one when it's clicked, and its button fixes
// it. SHOTS=dir saves screenshots of the block.
import { resolve } from 'node:path'
import { check, done, launch, open, start } from './harness.mjs'

const samples = resolve(import.meta.dirname, '../samples')
const { browser, page, logs } = await launch({ viewport: { width: 1400, height: 1000 } })

const block = () => page.locator('.view[data-active=true] section').filter({ has: page.locator('.section-title', { hasText: /^Check$/ }) })
const items = () => block().locator('.check-item')

async function checkLayout() {
  const b = block()
  await b.scrollIntoViewIfNeeded()
  await b.getByRole('button', { name: 'Check layout' }).click()
  await b.locator('.check-list, .ed-empty').first().waitFor()
}

try {
  await start(page)

  // A workbook.
  await open(page, `${samples}/L1-layout-check.xlsx`)
  await page.waitForFunction(() => !!window.__sheets)
  await checkLayout()
  await items().filter({ hasText: /1,350/ }).getByRole('button', { name: 'Make it a number' }).click()
  await page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 2, 1)).input === '1350')
  const sum = await page.evaluate(() => JSON.parse(window.__sheets.doc.cell(0, 3, 1)).display)
  check('Excel: making it a number puts it in the sum', sum === '2550', sum)

  // The list follows edits: a total typed over its formula shows up, and goes once it has one again.
  const type = (cells) => page.evaluate((cells) => { for (const [row, col, text] of cells) window.__sheets.run({ cmd: 'input', sheet: 0, row, col, text }) }, cells)
  await type([1, 2, 3, 4, 5].flatMap((row) => [[row, 3, `${row * 10}`], [row, 4, row === 3 ? '45' : `=D${row + 1}*1.5`]]))
  const typed = items().filter({ hasText: 'E4' })
  await typed.waitFor()
  check('Excel: a number typed among matching formulas is listed, without a fix', /45 is typed in among matching formulas, so it won’t update\. Theirs would be =D4\*1\.5 here\./.test(await typed.innerText()) && !(await typed.getByRole('button', { name: /Make|Move/ }).count()), await typed.innerText())
  if (process.env.SHOTS) await block().screenshot({ path: `${process.env.SHOTS}/layout-check-typed.png` })
  await type([[3, 4, '=D4*1.5']])
  await typed.waitFor({ state: 'detached' })
} finally {
  await done(browser, logs)
}
