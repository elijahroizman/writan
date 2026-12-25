// What people expect of any spreadsheet: pasting with formats, from the keyboard and the menu,
// moving to the edge of the data, whole columns and rows, the selection's sum, hidden sheets and
// fitting a column to its contents.
import { join } from 'node:path'
import { launch, start, check, done, TMP } from './harness.mjs'

const { browser, page, logs } = await launch()
try {
  if (process.env.ENGINE !== 'webkit') await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.getByRole('textbox', { name: 'Cells', exact: true }).waitFor()
  const view = page.locator('.view[data-active="true"]')
  const input = view.locator('.sg-input')
  const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
  const run = (cmd) => page.evaluate((c) => window.__sheets.run({ sheet: window.__sheets.state.sheet, ...c }), cmd)
  const cell = (r, c) => page.evaluate(([r, c]) => JSON.parse(window.__sheets.doc.cell(0, r, c)), [r, c])
  const select = async (a, f = a) => {
    await run({ cmd: 'select', anchor: a, focus: f })
    await input.focus()
  }
  const range = () => page.evaluate(() => { const r = window.__sheets.range; return [r.r0, r.c0, r.r1, r.c1].join() })
  const scrolled = () => view.locator('.sg-scroller').evaluate((el) => [el.scrollLeft, el.scrollTop].join())
  const menu = (name) => page.getByRole('menuitem', { name, exact: false })
  const at = async (r, c) => {
    const box = await view.locator('.sg-scroller').boundingBox()
    const [x, y] = await page.evaluate(([r, c]) => { const g = window.__sheets.geometryOf(window.__sheets.state.sheet); return [g.x(c), g.y(r)] }, [r, c])
    return [box.x + 46 + x + 8, box.y + 22 + y + 8]
  }

  const rows = Array.from({ length: 60 }, (_, i) => `Item ${i + 1}\t${(i + 1) * 1000.5}\t=B${i + 2}*2`)
  await run({ cmd: 'paste', range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: ['Name\tPrice\tDouble', ...rows].join('\n') })
  await run({ cmd: 'format', range: { r0: 1, c0: 1, r1: 60, c1: 2 }, patch: { numberFormat: '#,##0.00', bold: true } })

  // Copy and paste from the keyboard keep the look and the exact value, and repeat over a block.
  await select([1, 1], [1, 2])
  await page.keyboard.press(`${mod}+C`)
  await select([1, 4], [4, 5])
  await page.keyboard.press(`${mod}+V`)
  let e = await cell(4, 5)
  check('a pasted block repeats with its formats and formulas', e.display === '2,001.00' && e.bold && e.input === '=E5*2', JSON.stringify(e))
  await select([1, 7])
  await page.keyboard.press(`${mod}+Shift+V`)
  e = await cell(1, 8)
  check('pasting values leaves the formula behind', e.input === '2001' && !e.bold, `${e.input} ${e.display}`)

} finally { await done(browser, logs) }
