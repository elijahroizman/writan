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

  await click(0, 0)
  await page.keyboard.press('Control+Shift+K')
  await page.waitForFunction(() => document.activeElement?.placeholder?.startsWith('https:// or'))
  await page.keyboard.press('Escape')
  check('Escape puts the field for a link away', (await settled(() => field.count(), (n) => n === 0)) === 0 && (await page.evaluate(() => document.activeElement?.classList.contains('sg-input'))))
  await add(0, 0, 'example.com/a')
  const firstLink = await settled(() => link(0, 0), (v) => v === 'https://example.com/a')
  check('an address typed without https:// gets it', firstLink === 'https://example.com/a', firstLink)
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

  // What it says when the pointer rests on it.
  await click(0, 0)
  await view.getByLabel('Tip').fill('The site')
  await page.keyboard.press('Enter')
  const tip = await settled(() => page.evaluate(() => window.__sheets.linkAt(0, 0, 0)?.tip), (t) => !!t)
  check('a link gets a tip', tip === 'The site' && (await link(0, 0)) === 'https://example.com/a', tip)
  // Leaving the field for another cell saves it on its own.
  await view.getByLabel('Tip').fill('Ours')
  await click(1, 0)
  const tips = await settled(() => page.evaluate(() => [0, 1].map((r) => window.__sheets.linkAt(0, r, 0)?.tip ?? '').join('|')), (t) => t === 'Ours|')
  check('and keeps it when another cell is picked', tips === 'Ours|', tips)

  // Typed and pasted addresses.
  await click(4, 0)
  await page.keyboard.type('www.example.org')
  await page.keyboard.press('Enter')
  check('a typed web address becomes a link', (await link(4, 0)) === 'https://www.example.org', await link(4, 0))
  await page.keyboard.press('Control+Z')
  const typed = () => page.evaluate(() => JSON.parse(window.__sheets.doc.cell(0, 4, 0)))
  check('undo takes only the link off', (await link(4, 0)) === null && (await typed()).input === 'www.example.org' && !(await typed()).underline)
  await page.keyboard.press('Control+Z')
  check('and then the text', (await typed()).input === '')
  await page.keyboard.press('Control+Shift+Z')
  await page.keyboard.press('Control+Shift+Z')
  await click(4, 0)
  await page.keyboard.press('F2')
  await page.keyboard.press('Control+A')
  await page.keyboard.press('Backspace')
  await page.keyboard.press('Enter')
  check('emptying the cell takes it off', (await link(4, 0)) === null && (await typed()).input === '')
  const paste = (text) =>
    page.evaluate((text) => {
      const data = new DataTransfer()
      data.setData('text/plain', text)
      document.activeElement.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
    }, text)
  await click(4, 0)
  await paste('see a@b.example\ncleo@example.org')
  check('so does a pasted email address', (await link(5, 0)) === 'mailto:cleo@example.org' && (await link(4, 0)) === null)

  // Copied cells take their links and notes along.
  await page.evaluate(() => window.__sheets.run({ cmd: 'comment', sheet: 0, op: { do: 'add', row: 0, col: 0, note: true, id: '{9}', author: 'Ana', date: '', text: 'Ours' } }))
  await click(0, 0)
  await page.keyboard.press('Control+C')
  await click(7, 2)
  await page.keyboard.press('Control+V')
  await settled(() => link(7, 2), (l) => !!l)
  const notes = () => page.evaluate(() => window.__sheets.commentsOf(0).map((c) => `${c.row},${c.col} ${c.text}`).join('; '))
  check('a copied cell keeps its link and note', (await link(7, 2)) === 'https://example.com/a' && (await notes()) === '0,0 Ours; 7,2 Ours', `${await link(7, 2)} ${await notes()}`)
  await page.keyboard.press('Delete')
  check('emptying a cell takes its link off, not its note', (await link(7, 2)) === null && (await notes()).includes('7,2 Ours'))

  // A place in another workbook, opened and already open.
  await page.evaluate((bytes) => window.__fake.files.set('/work/plans/Other.xlsx', Object.assign(new Uint8Array(bytes), { mtime: 1 })), bytes)
  const where = (path) =>
    page.evaluate((path) => {
      const { tabs, activeId } = window.__workspace.useWorkspace.getState()
      const s = window.__sheets?.state
      return `${tabs.find((t) => t.id === activeId)?.path === path} ${s?.sheet}:${s?.focus}`
    }, path)
  await add(6, 0, 'plans/Other.xlsx#Sheet2!C4')
  await openAt(6, 0)
  const there = await settled(() => where('/work/plans/Other.xlsx'), (w) => w === 'true 1:3,2')
  check('a link opens another workbook at its place', there === 'true 1:3,2', there)

  // Copied from one folder to another, a link goes on naming the same file.
  await page.evaluate(() => (window.__other = window.__sheets))
  await page.evaluate(() => {
    const { tabs, activate } = window.__workspace.useWorkspace.getState()
    activate(tabs.find((t) => t.path === '/work/Budget.xlsx').id)
  })
  await view.locator('.sg-input').waitFor({ state: 'attached' })
  await click(6, 0)
  await page.keyboard.press('Control+C')
  await page.evaluate(() => {
    const { tabs, activate } = window.__workspace.useWorkspace.getState()
    activate(tabs.find((t) => t.path === '/work/plans/Other.xlsx').id)
  })
  await page.evaluate(() => window.__other.run({ cmd: 'select', sheet: 0, anchor: [8, 1], focus: [8, 1] }))
  await page.waitForTimeout(100)
  await page.keyboard.press('Control+V')
  const brought = await settled(() => page.evaluate(() => window.__other.linkAt(0, 8, 1)?.address), (a) => !!a)
  check('a copied link names the same file from its new folder', brought === 'Other.xlsx#Sheet2!C4', brought)

  // From a workbook that was never saved, only a file's whole path says where it is.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length === 1)
  await add(0, 0, 'plans/My plan.md')
  await openAt(0, 0)
  check('a file beside a new workbook can’t be found', /Save the workbook first/.test((await settled(() => dialogText(page), (t) => !!t)) ?? ''))
  await page.keyboard.press('Enter')
  await settled(() => dialogText(page), (t) => !t)
  await add(1, 0, '/work/plans/Other.xlsx#A7')
  await openAt(1, 0)
  const again = await settled(() => page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.id === window.__workspace.useWorkspace.getState().activeId)?.path), (p) => p === '/work/plans/Other.xlsx')
  check('one with its whole path opens', again === '/work/plans/Other.xlsx', again)
  await page.evaluate(() => {
    const { tabs, activate } = window.__workspace.useWorkspace.getState()
    activate(tabs.find((t) => t.path === '/work/Budget.xlsx').id)
  })
  await page.waitForFunction(() => document.querySelector('.view[data-active="true"] .sheet-grid'))

  // A file beside the workbook, last, since it opens a tab.
  await add(0, 1, 'plans/My plan.md')
  await openAt(0, 1)
  const list = await settled(() => tabs(page), (all) => all.some((t) => t.path === '/work/plans/My plan.md'))
  check('a file opens in a tab', list.some((t) => t.path === '/work/plans/My plan.md'), JSON.stringify(list.map((t) => t.path)))
} finally {
  await done(browser, logs)
}
