// The layout check's sidebar block: it lists each problem in the samples built by
// tests/stress/gen/layout-check-samples.py, selects one when it's clicked, and its button fixes
// it. SHOTS=dir saves screenshots of the block.
import { writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { check, done, launch, open, start } from './harness.mjs'

const samples = resolve(import.meta.dirname, '../samples')
const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ viewport: { width: 1400, height: 1000 } })

const block = () => page.locator('.view[data-active=true] section').filter({ has: page.locator('.section-title', { hasText: /^Check$/ }) })
const items = () => block().locator('.check-item')
const texts = () => items().allInnerTexts()

/** Whether `found` has a problem matching `re` (or hasn't, with `expected` false). */
function lists(name, found, re, expected = true) {
  const ok = found.some((t) => re.test(t)) === expected
  check(name, ok, ok ? '' : found.join('\n'))
}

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
} finally {
  await done(browser, logs)
}
