import { launch, start, check, done } from './harness.mjs'

const { browser, page, logs } = await launch({ tauri: false })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  const grid = page.getByRole('textbox', { name: 'Cells', exact: true })
  await grid.waitFor()
  await grid.focus()

  const run = (command) => page.evaluate((cmd) => window.__sheets.run({ sheet: 0, ...cmd }), command)
  const input = (row, col, text) => run({ cmd: 'input', row, col, text })
  const select = (r0, c0, r1 = r0, c1 = c0) => run({ cmd: 'select', anchor: [r0, c0], focus: [r1, c1] })
  const cell = (row, col) => page.evaluate(([r, c]) => JSON.parse(window.__sheets.doc.cell(0, r, c)), [row, col])
  const range = () => page.evaluate(() => window.__sheets.range)
  const handle = page.locator('[data-fill-handle]')

  const cellCenter = (row, col) =>
    page.evaluate(
      ([r, c]) => {
        const g = window.__sheets.geometryOf(0)
        const rect = document.querySelector('.sg-cells').getBoundingClientRect()
        const scale = rect.width / g.width
        return {
          x: rect.left + ((g.x(c) + g.x(c + 1)) / 2) * scale,
          y: rect.top + ((g.y(r) + g.y(r + 1)) / 2) * scale,
        }
      },
      [row, col],
    )

  const dragFillTo = async (row, col) => {
    await handle.waitFor({ state: 'visible' })
    const box = await handle.boundingBox()
    if (!box) throw new Error('fill handle has no bounding box')
    const to = await cellCenter(row, col)
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
    await page.mouse.down()
    await page.mouse.move(to.x, to.y, { steps: 6 })
    // WebKit can finish the pointer move before React commits the preview.
    const preview = page.locator('[data-fill-preview]')
    await preview.waitFor({ state: 'visible' })
    const previewVisible = await preview.isVisible()
    await page.mouse.up()
    return previewVisible
  }


  // 3. Multi-column fill: dates, numbered text, and formulas with relative + absolute references.
  await input(2, 1, '2026-01-31')
  await input(3, 1, '2026-02-28')
  await input(2, 2, 'Item 1')
  await input(3, 2, 'Item 2')
  await input(1, 4, '100')
  await input(2, 3, '=A3+$E$2')
  await input(3, 3, '=A4+$E$2')
  await input(3, 0, '4')
  await input(4, 0, '5')
  await input(5, 0, '6')
  await select(2, 1, 3, 3)
  await dragFillTo(5, 3)
  const dates = await Promise.all([2, 3, 4, 5].map((r) => cell(r, 1).then((v) => v.display)))
  const items = await Promise.all([2, 3, 4, 5].map((r) => cell(r, 2).then((v) => v.display)))
  const formulaRow6 = await cell(5, 3)
  check('multi-column drag continues end-of-month dates', dates.join(',') === '2026-01-31,2026-02-28,2026-03-31,2026-04-30', dates.join(','))
  check('multi-column drag continues numbered text', items.join(',') === 'Item 1,Item 2,Item 3,Item 4', items.join(','))
  check('formulas shift relative refs, keep absolute refs fixed, and recalculate', formulaRow6.input === '=A6+$E$2' && formulaRow6.display === '106', JSON.stringify(formulaRow6))


  // 7. Save and reopen .xlsx preserves filled values and formulas.
  const reopened = await page.evaluate(async () => {
    const bytes = window.__sheets.doc.save()
    const opened = await window.__sheets.constructor.open(bytes, 'autofill.xlsx')
    try {
      const f = JSON.parse(opened.doc.cell(0, 5, 3))
      const d = JSON.parse(opened.doc.cell(0, 5, 1))
      const m = JSON.parse(opened.doc.cell(0, 0, 5))
      return { fInput: f.input, fDisplay: f.display, date: d.display, month: m.display }
    } finally {
      opened.dispose()
    }
  })
  check('saved xlsx preserves autofilled formulas, dates, and months', reopened.fInput === '=A6+$E$2' && reopened.fDisplay === '106' && reopened.date === '2026-04-30' && reopened.month === 'May', JSON.stringify(reopened))
} finally {
  await done(browser, logs)
}
