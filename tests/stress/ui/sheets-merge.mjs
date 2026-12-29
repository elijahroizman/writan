// Merging cells asks before it deletes what's in them.
import { launch, start, check, done, shot } from './harness.mjs'

const { browser, page, logs } = await launch()
const shots = process.env.SHOTS
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  const run = (cmd) => page.evaluate((cmd) => window.__sheets.run({ sheet: 0, ...cmd }), cmd)
  const select = (anchor, focus) => run({ cmd: 'select', anchor, focus })
  const inputs = () => page.evaluate(() => [0, 1, 2].map((col) => JSON.parse(window.__sheets.doc.cell(0, 0, col)).input).join())
  const merged = () => page.evaluate(() => !!JSON.parse(window.__sheets.doc.cell(0, 0, 0)).merged)
  await run({ cmd: 'paste', range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: 'a\tb\tc' })
  const view = page.locator('.view[data-active="true"]')
  const button = (name) => view.getByRole('button', { name, exact: true })
  const dialog = page.locator('.dialog')
  const answer = (name) => dialog.getByRole('button', { name, exact: true }).click()

  await select([0, 0], [0, 2])
  await button('Merge').click()
  check('merging asks when other cells have something', /the 2 other cells/.test(await dialog.textContent()), await dialog.textContent())
  if (shots) await shot(page, `${shots}/merge-ask.png`)
  await answer('Cancel')
  check('Cancel leaves the cells alone', !(await merged()) && (await inputs()) === 'a,b,c', await inputs())

  await select([0, 0], [0, 1])
  await page.locator('.sg-input').first().click({ button: 'right', force: true })
  await page.getByRole('menuitem', { name: 'Merge cells', exact: true }).click()
  check('the menu asks too, naming a cell alone', /what’s in B1\./.test(await dialog.textContent()), await dialog.textContent())
  // Someone else's change while it's asking.
  await run({ cmd: 'input', row: 1, col: 1, text: 'below' })
  await page.evaluate(() => window.__sheets.run({ cmd: 'select', sheet: 0, anchor: [0, 0], focus: [1, 1] }))
  await answer('Merge')
  check('what changed meanwhile is asked about', /the 2 other cells/.test(await dialog.textContent()), await dialog.textContent())
  await answer('Merge')
  await page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 0, 0)).merged)
  check('Merge keeps only the first', (await inputs()) === 'a,,c', await inputs())
  await button('Unmerge').click()
  check('unmerging doesn’t ask', !(await dialog.count()) && !(await merged()))
  await button('Merge').click()
  check('nor does merging with nothing to lose', !(await dialog.count()) && (await merged()))
  for (let i = 0; i < 3; i++) await run({ cmd: 'undo' })
  check('undo brings it back', (await inputs()) === 'a,b,c', await inputs())

  await run({ cmd: 'protect', draft: { on: true, allows: [], password: null } })
  await select([0, 0], [0, 2])
  await button('Merge').click()
  check('a protected sheet refuses without asking', /protected/.test(await dialog.textContent()), await dialog.textContent())
} finally {
  await done(browser, logs)
}
