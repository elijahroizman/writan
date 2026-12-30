// Sparklines: made in a dialog, changed and deleted in the inspector, filled down, undone, and there after a
// crash and after saving. SHOTS=dir saves screenshots.
import { check, crash, done, inspectorTab, launch, open, settled, shot, start } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  const run = (cmd) => page.evaluate((c) => window.__sheets.run(c), cmd)
  const rows = Array.from({ length: 5 }, (_, r) => Array.from({ length: 6 }, (_, c) => ((r + 2) * (c * c + 1)) % 11 - 4).join('\t'))
  await run({ cmd: 'paste', sheet: 0, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: rows.join('\n') })
  const view = page.locator('.view[data-active="true"]')
  const dialog = page.getByRole('dialog', { name: 'Insert sparklines' })
  const select = (r0, c0, r1 = r0, c1 = c0) => run({ cmd: 'select', sheet: 0, anchor: [r0, c0], focus: [r1, c1] })
  const groups = () => page.evaluate(() => window.__sheets.sparksOf(0).map((g) => ({ ...g, colors: Object.fromEntries(g.colors) })))
  const becomes = async (what, read, ok) => { const now = await settled(read, ok); check(what, ok(now), JSON.stringify(now)) }
  const pick = (label, value) => view.locator('label.field', { hasText: label }).locator('select').selectOption(value)

  await select(0, 0, 3, 5)
  await inspectorTab(page, 'Edit')
  await view.getByRole('button', { name: 'Insert chart' }).click()
  await page.getByRole('menuitem', { name: 'Sparklines…' }).click()
  await dialog.getByRole('textbox', { name: 'Put them in' }).fill('H1:H3')
  await dialog.getByRole('button', { name: 'Insert' }).click()
  await dialog.getByRole('alert').waitFor()
  check('as many cells as rows are needed', /as many cells/.test(await dialog.getByRole('alert').textContent()))
  await dialog.getByRole('textbox', { name: 'Put them in' }).fill('H1:H4')
  await dialog.getByRole('radio', { name: 'Column' }).click()
  await dialog.getByRole('button', { name: 'Insert' }).click()
  await becomes('a sparkline is made for each row', groups, (g) => g.length === 1 && g[0].kind === 'column' && g[0].data === 'A1:F4' && g[0].to === 'H1:H4')

  // Changed in the inspector, all of the group together.
  await select(1, 7)
  await view.getByRole('checkbox', { name: 'High point' }).check()
  await view.getByRole('checkbox', { name: 'Negative' }).check()
  await view.getByRole('checkbox', { name: 'Axis' }).check()
  await pick('Highest', 'group')
  await becomes('points are marked, on one scale with an axis', groups, ([g]) => g.marks.join() === 'high,negative' && g.axis && g.max === 'group' && g.count === 4)
  const paths = () => view.locator('.sheet-grid svg path').count()
  check('they’re drawn', (await paths()) >= 8, String(await paths()))
  if (shots) await shot(page, `${shots}/sparklines.png`)
  await view.getByRole('radio', { name: 'Line' }).click()
  await view.getByRole('textbox', { name: 'Data' }).fill('B1:F4')
  await page.keyboard.press('Enter')
  await becomes('their kind and data change', groups, ([g]) => g.kind === 'line' && g.data === 'B1:F4' && g.count === 4)
  await run({ cmd: 'undo' })
  await becomes('and undo takes back one change', groups, ([g]) => g.kind === 'line' && g.data === 'A1:F4')

  // Filled down, one gets a sparkline like it.
  await run({ cmd: 'autofill', sheet: 0, source: { r0: 3, c0: 7, r1: 3, c1: 7 }, target: { r0: 3, c0: 7, r1: 4, c1: 7 } })
  await becomes('filling down makes one for the next row', groups, ([g]) => g.count === 5 && g.data === 'A1:F5')

  // The panel follows a selection that's stretched from the same cell.
  await select(0, 7)
  const together = view.getByRole('button', { name: 'Group', exact: true }).first()
  const off = await settled(() => together.isDisabled(), (is) => is)
  await select(0, 7, 2, 7)
  check('Group can be used once several cells are selected', off && !(await settled(() => together.isDisabled(), (is) => !is)))

  const was = JSON.stringify(await groups())
  await crash(page)
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  await page.evaluate(() => window.__sheets.loadCommands())
  await becomes('they’re there after a crash', async () => JSON.stringify(await groups()) === was, (same) => same)
  await page.evaluate(() => window.__fake.files.set('/tmp/sparks.xlsx', window.__sheets.doc.save()))
  await open(page, '/tmp/sparks.xlsx')
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.length === 2 && window.__sheets?.sheets.length)
  await page.evaluate(() => window.__sheets.loadCommands())
  check('and after saving and opening', JSON.stringify(await groups()) === was, JSON.stringify(await groups()))

  await select(0, 7, 1, 7)
  await view.getByRole('button', { name: 'Ungroup' }).click()
  await becomes('some can be changed on their own', groups, (g) => g.map((x) => x.count).join() === '3,1,1')
  await select(0, 7, 4, 7)
  await view.getByRole('button', { name: 'Delete sparklines' }).click()
  await becomes('and deleted', groups, (g) => !g.length)
} finally {
  await done(browser, logs)
}
