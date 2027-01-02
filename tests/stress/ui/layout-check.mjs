// The layout check's sidebar block: it lists each problem in the samples built by
// tests/stress/gen/layout-check-samples.py, selects one when it's clicked, and its button fixes
// it. SHOTS=dir saves screenshots of the block.
import { resolve } from 'node:path'
import { check, done, launch, open, settled, shot, start } from './harness.mjs'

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

  // Two rules of its second sheet, each in three pieces.
  const rules = () => page.evaluate(() => window.__sheets.rulesOf(1).map((r) => `${r.kind} ${r.range} ${r.value1}`))
  const first = items().filter({ hasText: 'Stock!A2' }).filter({ hasText: '=$B2<$C2' })
  const was = await rules()
  check('Excel: a rule in pieces is listed', (await first.innerText()).includes('is split into 3 rules. One on A2:C7 does the same.'), await first.innerText())
  await first.locator('.check-text').click()
  check('a click goes to its first cell', await page.evaluate(() => window.__sheets.state.sheet === 1 && window.__sheets.state.focus.join() === '1,0'))
  if (process.env.SHOTS) await shot(page, `${process.env.SHOTS}/split-rules.png`)
  await first.getByRole('button', { name: 'Join' }).click()
  const joined = await settled(rules, (r) => r.length === 4)
  check('Join makes them one', joined?.includes('expression A2:C7 =$B2<$C2'), joined?.join())
  await items().filter({ hasText: 'Greater than 25' }).getByRole('button', { name: 'Join' }).click()
  const both = await settled(rules, (r) => r.length === 2)
  check('and the other, after it', both?.join() === 'expression A2:C7 =$B2<$C2,cellIs A2:C7 25', both?.join())
  check('none of them is listed now', (await items().filter({ hasText: 'Conditional formatting' }).count()) === 0)
  if (process.env.SHOTS) await shot(page, `${process.env.SHOTS}/joined-rules.png`)
  await page.evaluate(() => [1, 2].forEach(() => window.__sheets.run({ cmd: 'undo' })))
  check('each is one undo', (await rules()).join() === was.join(), (await rules()).join())
} finally {
  await done(browser, logs)
}
