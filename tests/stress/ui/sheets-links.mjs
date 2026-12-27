// Links on cells: opening each kind, adding, changing and removing them, and what a file may not open.
// SHOTS=dir saves screenshots.
import { launch, start, open, tabs, check, done, dialogText, settled, shot } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch()
try {
  await start(page)
  const view = page.locator('.view[data-active="true"]')
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.getByRole('textbox', { name: 'Cells', exact: true }).waitFor()
  // A workbook in a folder, with another file beside it.
  const bytes = await page.evaluate(() => {
    const e = window.__sheets
    e.run({ cmd: 'paste', sheet: 0, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: 'Site\tPlan\nMail\tTotals\nBad\tShare' })
    e.run({ cmd: 'addSheet' })
    e.run({ cmd: 'select', sheet: 0, anchor: [0, 0], focus: [0, 0] })
    return [...e.save()]
  })
  await page.evaluate((bytes) => {
    const put = (path, data) => window.__fake.files.set(path, Object.assign(new Uint8Array(data), { mtime: 1 }))
    put('/work/Budget.xlsx', bytes)
    put('/work/plans/My plan.md', new TextEncoder().encode('# Plan'))
  }, bytes)
  await open(page, ['/work/Budget.xlsx'])
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === '/work/Budget.xlsx') && window.__sheets?.sheets.length === 2)
  const cell = async (r, c) => {
    const box = await view.locator('.sg-body').boundingBox()
    return page.evaluate(([r, c, x, y]) => { const g = window.__sheets.geometryOf(0); return [x + (g.x(c) + g.x(c + 1)) / 2, y + (g.y(r) + g.y(r + 1)) / 2] }, [r, c, box.x, box.y])
  }
  const click = async (r, c, options) => page.mouse.click(...(await cell(r, c)), options)
  const link = (r, c) => page.evaluate(([r, c]) => window.__sheets.linkAt(0, r, c)?.address ?? null, [r, c])
  const field = view.getByPlaceholder('https:// or Sheet2!A1')
  const add = async (r, c, text) => {
    await click(r, c)
    await page.keyboard.press('Control+Shift+K')
    await page.waitForFunction(() => document.activeElement?.placeholder?.startsWith('https:// or'))
    await field.fill(text)
    await page.keyboard.press('Enter')
  }
  const openAt = async (r, c) => {
    await page.keyboard.down('Control')
    await click(r, c)
    await page.keyboard.up('Control')
  }
  const opened = () => page.evaluate(() => window.__fake.opened)

  await add(0, 0, 'example.com/a')
  check('an address typed without https:// gets it', (await link(0, 0)) === 'https://example.com/a', await link(0, 0))
  check('the keyboard is back in the cells', await page.evaluate(() => document.activeElement?.classList.contains('sg-input')))
  const look = await page.evaluate(() => JSON.parse(window.__sheets.doc.cell(0, 0, 0)))
  check('the text is blue and underlined', look.underline && !!look.color, JSON.stringify([look.underline, look.color]))
  await click(2, 3)
  await page.mouse.move(...(await cell(0, 0)))
  const title = await settled(() => view.locator('.sheet-grid').getAttribute('title'), (t) => !!t)
  check('resting the pointer says where it goes', title?.startsWith('https://example.com/a') && title.includes('Ctrl+click'), title)
  await openAt(0, 0)
  check('a Ctrl-click opens it', (await settled(opened, (o) => o.length === 1)).join() === 'https://example.com/a', (await opened()).join())

  await add(1, 0, 'ana@example.com')
  await view.getByRole('button', { name: 'Open link' }).click()
  check('an email address opens the mail app', (await settled(opened, (o) => o.length === 2))[1] === 'mailto:ana@example.com')
  if (shots) await shot(page, `${shots}/link.png`)

  await add(1, 1, 'Sheet2!B3')
  await openAt(1, 1)
  const at = await settled(() => page.evaluate(() => { const s = window.__sheets.state; return `${s.sheet}:${s.focus}` }), (s) => s === '1:2,1')
  check('a place in the workbook is gone to', at === '1:2,1', at)
  await page.evaluate(() => window.__sheets.run({ cmd: 'select', sheet: 0, anchor: [0, 0], focus: [0, 0] }))

  // What a file may not open.
  await page.evaluate(() => {
    const e = window.__sheets
    const set = (r, address) => e.setLink(address, 0, { r0: r, c0: 0, r1: r, c1: 0 })
    set(2, 'ms-msdt:/id')
    e.setLink('\\\\server\\share\\a.docx', 0, { r0: 2, c0: 1, r1: 2, c1: 1 })
  })
  for (const [c, what] of [[0, 'another app'], [1, 'another computer']]) {
    await openAt(2, c)
    const said = await settled(() => dialogText(page), (t) => !!t)
    check(`a link to ${what} is refused`, /only web and email/.test(said ?? '') && (await opened()).length === 2, said)
    await page.keyboard.press('Enter')
    await settled(() => dialogText(page), (t) => !t)
  }
  await add(2, 0, 'javascript:alert(1)')
  check('and can’t be typed', /Writan opens web pages/.test((await settled(() => dialogText(page), (t) => !!t)) ?? ''))
  await page.keyboard.press('Enter')

  // From the cell's menu.
  await click(1, 0, { button: 'right' })
  await page.getByRole('menuitem', { name: 'Remove link' }).click()
  check('a link is removed', (await link(1, 0)) === null)
  await page.evaluate(() => window.__sheets.run({ cmd: 'undo' }))
  check('and undo brings it back', (await link(1, 0)) === 'mailto:ana@example.com')
  await click(1, 0, { button: 'right' })
  if (shots) await shot(page, `${shots}/menu.png`)
  await page.getByRole('menuitem', { name: 'Edit link' }).click()
  await field.fill('ben@example.com')
  await view.getByRole('button', { name: 'Update' }).click()
  check('a link is changed', (await link(1, 0)) === 'mailto:ben@example.com', await link(1, 0))

  // A file beside the workbook, last, since it opens a tab.
  await add(0, 1, 'plans/My plan.md')
  await openAt(0, 1)
  const list = await settled(() => tabs(page), (all) => all.some((t) => t.path === '/work/plans/My plan.md'))
  check('a file opens in a tab', list.some((t) => t.path === '/work/plans/My plan.md'), JSON.stringify(list.map((t) => t.path)))
} finally {
  await done(browser, logs)
}
