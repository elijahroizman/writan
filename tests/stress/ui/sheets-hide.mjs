// Hiding rows and columns from their headings and the inspector, and showing them again.
import { launch, start, check, done, settled } from './harness.mjs'

const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  await page.evaluate(() => {
    const e = window.__sheets
    e.run({ cmd: 'paste', sheet: 0, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: Array.from({ length: 12 }, (_, r) => Array.from({ length: 8 }, (_, c) => `r${r}c${c}`).join('\t')).join('\n') })
    e.run({ cmd: 'select', sheet: 0, anchor: [0, 0], focus: [0, 0] })
  })
  const view = page.locator('.view[data-active="true"]')
  const col = (name) => view.locator('.sg-colhead', { hasText: new RegExp(`^${name}$`) })
  const row = (n) => view.locator('.sg-rowhead', { hasText: new RegExp(`^${n}$`) })
  const item = (name) => page.getByRole('menuitem', { name, exact: true })
  const heads = async (kind) => (await view.locator(`.sg-${kind}head`).allTextContents()).slice(0, 6).join('')

  await col('B').click()
  await col('C').click({ modifiers: ['Shift'] })
  await col('C').click({ button: 'right' })
  check('nothing is hidden yet to show', await item('Show hidden columns').isDisabled())
  await item('Hide columns').click()
  const hiddenCols = await settled(() => heads('col'), (h) => h === 'ADEFGH')
  check('the columns are gone, and the next one says so', hiddenCols === 'ADEFGH' && (await col('D').getAttribute('class')).includes('gap'), hiddenCols)
  check('and so are their cells', !(await view.locator('.sg-body .sg-cells').textContent()).includes('r0c1'))

  await row(3).click()
  await row(5).click({ modifiers: ['Shift'] })
  await view.getByRole('button', { name: 'Rows and columns', exact: true }).click()
  await view.getByRole('button', { name: 'Hide rows', exact: true }).click()
  check('the inspector hides rows', (await heads('row')) === '126789', await heads('row'))
  // From row 2 down goes to the next one that shows.
  await page.evaluate(() => window.__sheets.run({ cmd: 'select', sheet: 0, anchor: [1, 0], focus: [1, 0] }))
  await view.locator('.sg-input').first().focus()
  await page.keyboard.press('ArrowDown')
  check('the arrow keys pass over them', (await page.evaluate(() => window.__sheets.state.focus.join())) === '5,0')

  await view.getByRole('button', { name: 'Show rows', exact: true }).click()
  check('a row beside them brings them back', (await heads('row')) === '123456', await heads('row'))
  await col('A').click()
  await col('D').click({ modifiers: ['Shift'] })
  await col('D').click({ button: 'right' })
  await item('Show hidden columns').click()
  check('selecting across them shows the columns', (await heads('col')) === 'ABCDEF', await heads('col'))
  for (let i = 0; i < 2; i++) await page.evaluate(() => window.__sheets.run({ cmd: 'undo' }))
  check('each is one step to undo', (await heads('col')) === 'ADEFGH' && (await heads('row')) === '126789', `${await heads('col')} ${await heads('row')}`)

  // B and C, and 3 to 5, are hidden.
  await page.evaluate(() => {
    window.__sheets.run({ cmd: 'select', sheet: 0, anchor: [0, 0], focus: [6, 6] })
    window.__sheets.run({ cmd: 'protect', sheet: 0, draft: { on: true, allows: [], password: null } })
  })
  const dialog = page.locator('.dialog')
  for (const what of ['Hide rows', 'Hide columns', 'Show rows', 'Show columns']) {
    await view.getByRole('button', { name: what, exact: true }).click()
    const title = await dialog.locator('h2').textContent()
    check(`“${what}” that’s refused says what was refused`, title === `Can’t ${what.toLowerCase().replace(' ', ' these ')}`, title)
    await dialog.getByRole('button', { name: 'OK', exact: true }).click()
  }
} finally {
  await done(browser, logs)
}
