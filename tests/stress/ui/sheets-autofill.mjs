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

  // 1. Drag fill handle down to extend a 3-cell number series, then undo in one step.
  await input(0, 0, '1')
  await input(1, 0, '2')
  await input(2, 0, '3')
  await select(0, 0, 2, 0)
  const preview = await dragFillTo(7, 0)
  check('fill preview appears while dragging the handle', preview)
  const colA = await Promise.all([0, 1, 2, 3, 4, 5, 6, 7].map((r) => cell(r, 0).then((c) => c.display)))
  check('dragging 1, 2, 3 down fills 4..8', colA.join(',') === '1,2,3,4,5,6,7,8', colA.join(','))
  const selAfter = await range()
  check('selection expands to the filled range', selAfter.r0 === 0 && selAfter.r1 === 7 && selAfter.c0 === 0 && selAfter.c1 === 0, JSON.stringify(selAfter))

  await page.keyboard.press('ControlOrMeta+z')
  const undoneA4 = await cell(3, 0)
  const undoneA8 = await cell(7, 0)
  const selUndone = await range()
  check('one undo clears all filled cells and restores original selection', undoneA4.display === '' && undoneA8.display === '' && selUndone.r1 === 2, JSON.stringify({ undoneA4: undoneA4.display, selUndone }))

  // 2. Drag fill handle right for months and numbered labels.
  await input(0, 1, 'Jan')
  await input(0, 2, 'Feb')
  await select(0, 1, 0, 2)
  await dragFillTo(0, 5)
  const months = await Promise.all([1, 2, 3, 4, 5].map((c) => cell(0, c).then((v) => v.display)))
  check('dragging Jan, Feb right fills Mar..May', months.join(',') === 'Jan,Feb,Mar,Apr,May', months.join(','))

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

  // 4. Double-click fill handle fills down to end of contiguous data in adjacent column.
  await input(2, 4, '=A3*10')
  await select(2, 4)
  await handle.waitFor({ state: 'visible' })
  const hbox = await handle.boundingBox()
  await page.mouse.dblclick(hbox.x + hbox.width / 2, hbox.y + hbox.height / 2)
  const dblFilled = await Promise.all([2, 3, 4, 5].map((r) => cell(r, 4).then((v) => v.display)))
  check('double-clicking fill handle fills down alongside adjacent column', dblFilled.join(',') === '30,40,50,60', dblFilled.join(','))

  // 5. Escape cancels an in-progress fill drag without modifying cells.
  await select(0, 0, 1, 0)
  await handle.waitFor({ state: 'visible' })
  const escBox = await handle.boundingBox()
  const escTarget = await cellCenter(8, 0)
  await page.mouse.move(escBox.x + escBox.width / 2, escBox.y + escBox.height / 2)
  await page.mouse.down()
  await page.mouse.move(escTarget.x, escTarget.y, { steps: 4 })
  await page.keyboard.press('Escape')
  await page.mouse.up()
  check('Escape cancels an active fill drag', (await cell(8, 0)).display === '')

  // 6. Dragging near the bottom edge auto-scrolls and extends far beyond the initial viewport.
  await input(0, 6, '10')
  await input(1, 6, '20')
  await select(0, 6, 1, 6)
  await handle.waitFor({ state: 'visible' })
  const scrollBox = await handle.boundingBox()
  const scrollerBox = await page.locator('.sg-scroller').boundingBox()
  await page.mouse.move(scrollBox.x + scrollBox.width / 2, scrollBox.y + scrollBox.height / 2)
  await page.mouse.down()
  await page.mouse.move(scrollBox.x + scrollBox.width / 2, scrollerBox.y + scrollerBox.height - 4, { steps: 6 })
  await page.waitForTimeout(350)
  await page.mouse.up()
  const scrolledRange = await range()
  const lastFilled = await cell(scrolledRange.r1, 6)
  const expectedLast = String((scrolledRange.r1 + 1) * 10)
  check('dragging at the bottom edge auto-scrolls and extends the series past the viewport', scrolledRange.r1 >= 30 && lastFilled.display === expectedLast, JSON.stringify({ r1: scrolledRange.r1, last: lastFilled.display, expectedLast }))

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
