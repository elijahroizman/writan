// The format painter with the mouse and the keyboard, in Word, Excel and PowerPoint: once, until it's
// turned off, onto another document, and with one undo each.
import { launch, start, check, done } from './harness.mjs'

const { browser, page, logs } = await launch()
const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
const view = page.locator('.view[data-active="true"]')
const brush = view.getByRole('button', { name: 'Format painter' })
const open = (kind) => page.evaluate((k) => window.__workspace.useWorkspace.getState().newDocument(k), kind)
const on = async () => (await brush.getAttribute('aria-pressed')) === 'true'
const drag = async (a, b) => {
  await page.mouse.move(a.x, a.y)
  await page.mouse.down()
  await page.mouse.move((a.x + b.x) / 2, (a.y + b.y) / 2, { steps: 3 })
  await page.mouse.move(b.x, b.y, { steps: 3 })
  await page.mouse.up()
}

try {
  await start(page)

  // ── Word
  await open('docx')
  await view.locator('.wp-input').waitFor({ state: 'attached' })
  const word = (cmd) => page.evaluate((c) => window.__docxEditor.run(c), cmd)
  const pick = (block, from, to) => word({ cmd: 'select', anchor: [[block], from], focus: [[block], to] })
  /** The screen point in the middle of the letters from..to of a paragraph. */
  const at = (block, from, to) =>
    page.evaluate(
      ([block, from, to]) => {
        const e = window.__docxEditor
        const { anchor, focus } = { anchor: [[block], from], focus: [[block], to] }
        e.run({ cmd: 'select', anchor, focus })
        const [p, x, y, w, h] = e.overlay.rects[0]
        return e.toClient(p, x + w / 2, y + h / 2)
      },
      [block, from, to],
    )
  const looks = async (block, offset) => {
    await pick(block, offset, offset + 1)
    return page.evaluate(() => (({ bold, italic, color, style, align, size }) => ({ bold, italic, color, style, align, size }))(window.__docxEditor.state))
  }
  await word({ cmd: 'insertText', text: 'Loud heading\nplain words in a paragraph\nand some more words' })
  await pick(0, 0, 12)
  await word({ cmd: 'style', id: 'Heading1' })
  await word({ cmd: 'align', to: 'center' })
  await pick(0, 0, 4)
  await word({ cmd: 'toggle', what: 'italic' })
  await word({ cmd: 'color', hex: 'C00000' })

  const target = await at(1, 6, 11)
  await pick(0, 0, 4)
  check('Word: the painter’s code isn’t loaded until it’s wanted', await page.evaluate(() => !window.__docxEditor.commandsHere))
  await brush.click()
  await page.waitForFunction(() => window.__docxEditor.commandsHere)
  check('Word: the brush is on after a click', await on())
  await page.mouse.dblclick(target.x, target.y)
  const [painted, beside] = [await looks(1, 7), await looks(1, 1)]
  check('Word: the word clicked looks like the copied text, and its paragraph is no heading', painted.italic && painted.color === 'C00000' && painted.style !== 'Heading1' && !beside.italic, JSON.stringify({ painted, beside }))
  check('Word: it turns off after one', !(await on()))

  // A double-click keeps it on, and a caret takes the paragraph along.
  const [one, two] = [await at(1, 0, 5), await at(2, 4, 8)]
  await pick(0, 6, 6)
  await brush.dblclick()
  await page.mouse.click(one.x, one.y)
  check('Word: it stays on after a double-click', await on())
  await page.mouse.click(two.x, two.y)
  await page.keyboard.press('Escape')
  const paras = [await looks(1, 1), await looks(2, 1)]
  check('Word: both paragraphs are centered headings, and Escape turned it off', !(await on()) && paras.every((p) => p.style === 'Heading1' && p.align === 'center'), JSON.stringify(paras))
  await word({ cmd: 'undo' })
  check('Word: one undo takes back one', (await looks(2, 1)).style !== 'Heading1' && (await looks(1, 1)).style === 'Heading1')

  // A table's cell takes the shading and lines of one clicked from.
  await pick(2, 24, 24)
  await word({ cmd: 'enter' })
  await word({ cmd: 'insertTable', rows: 2, cols: 2 })
  const path = await page.evaluate(() => JSON.parse(window.__docxEditor.doc.paragraphs()).find((p) => p.path.length === 4).path)
  const caret = async (r, c) => word({ cmd: 'select', anchor: [[path[0], r, c, 0], 0], focus: [[path[0], r, c, 0], 0] })
  await caret(1, 1)
  const [cp, cx, cy] = await page.evaluate(() => window.__docxEditor.overlay.caret)
  await caret(0, 0)
  await page.evaluate(() => window.__docxEditor.loadCommands())
  await word({ cmd: 'table', op: 'fill', color: 'DDEBF7' })
  await brush.click()
  const onCell = await page.evaluate(([p, x, y]) => window.__docxEditor.toClient(p, x + 10, y + 5), [cp, cx, cy])
  await page.mouse.click(onCell.x, onCell.y)
  await caret(1, 1)
  const shaded = await page.evaluate(() => JSON.parse(window.__docxEditor.copyFormat()).cell[0])
  check('Word: a cell clicked takes the shading', shaded.includes('DDEBF7') && !(await on()), shaded)

  // The keys, on another document too.
  await pick(0, 0, 4)
  await view.locator('.wp-input').focus()
  await page.keyboard.press(`${mod}+Alt+C`)
  await open('docx')
  await page.waitForFunction(() => window.__docxEditor?.state && !window.__docxEditor.state.canUndo)
  await word({ cmd: 'insertText', text: 'another document' })
  await pick(0, 0, 7)
  await view.locator('.wp-input').focus()
  await page.keyboard.press(`${mod}+Alt+V`)
  const there = await looks(0, 1)
  check('Word: the keys paste formatting in another document', there.italic && there.color === 'C00000' && there.size > 30, JSON.stringify(there))

  // ── Excel
  await open('xlsx')
  await view.locator('.sg-input').waitFor({ state: 'attached' })
  const sheet = (cmd) => page.evaluate((c) => window.__sheets.run({ sheet: 0, ...c }), cmd)
  const cell = (r, c) => page.evaluate(([r, c]) => JSON.parse(window.__sheets.doc.cell(0, r, c)), [r, c])
  const cells = view.locator('.sg-cells')
  const cellAt = (r, c) => cells.evaluate((el, [r, c]) => {
    const g = window.__sheets.geometryOf(0)
    const box = el.getBoundingClientRect()
    return { x: box.left + (g.x(c) + g.x(c + 1)) / 2, y: box.top + (g.y(r) + g.y(r + 1)) / 2 }
  }, [r, c])
  await sheet({ cmd: 'paste', range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: '1200\t5\n7\t8\n9\t10' })
  await sheet({ cmd: 'format', range: { r0: 0, c0: 0, r1: 0, c1: 0 }, patch: { bold: true, fill: 'DDEBF7', numberFormat: '$#,##0.00', borders: 'all' } })
  await sheet({ cmd: 'select', anchor: [0, 0], focus: [0, 0] })
  await brush.click()
  // Its code loads the first time it's used here.
  await page.waitForFunction(() => document.querySelector('.view[data-active="true"] [aria-label="Format painter"][aria-pressed="true"]'))
  await drag(await cellAt(1, 0), await cellAt(2, 1))
  let e = await cell(2, 1)
  check('Excel: a drag paints the cells it goes over', e.bold && e.display === '$10.00' && e.fill === '#DDEBF7' && !(await on()), JSON.stringify(e))
  await page.keyboard.press(`${mod}+Z`)
  e = await cell(2, 1)
  check('Excel: one undo takes it back', !e.bold && e.display === '10', JSON.stringify(e))
  await sheet({ cmd: 'select', anchor: [0, 0], focus: [0, 0] })
  await view.locator('.sg-input').focus()
  await page.keyboard.press(`${mod}+Alt+C`)
  await page.keyboard.press('ArrowDown')
  await page.keyboard.press(`${mod}+Alt+V`)
  check('Excel: the keys work, and leave what the cell holds', (await cell(1, 0)).display === '$7.00')
  await brush.dblclick()
  const c2 = await cellAt(1, 1)
  await page.mouse.dblclick(c2.x, c2.y)
  check('Excel: while painting, a double-click paints and doesn’t edit', (await on()) && (await cell(1, 1)).display === '$8.00' && (await view.locator('.sg-editor').count()) === 0)
  await brush.click()
  check('Excel: a click on the brush turns it off', !(await on()))
  // Merged cells and conditional formatting go along.
  await sheet({ cmd: 'merge', range: { r0: 4, c0: 0, r1: 4, c1: 1 } })
  await sheet({ cmd: 'setConditional', rule: { range: 'A5:B5', kind: 'cellIs', operator: 'greaterThan', value1: '3', fill: 'FFC7CE' } })
  const merged = await cellAt(4, 0)
  await page.mouse.click(merged.x, merged.y)
  await brush.click()
  const d7 = await cellAt(6, 3)
  await page.mouse.click(d7.x, d7.y)
  const rules = await page.evaluate(() => JSON.parse(window.__sheets.doc.conditionalRules(0)).map((r) => r.range))
  check('Excel: merged cells and conditional formatting go along', (await cell(6, 3)).merged === true && rules.length === 1 && rules[0] === 'A5:B5 D7:E7', JSON.stringify([await cell(6, 3), rules]))

  // ── PowerPoint
  await open('pptx')
  await view.getByRole('textbox', { name: 'Slide', exact: true }).waitFor({ state: 'attached' })
  await page.waitForFunction(() => window.__slides?.slides?.length)
  await page.evaluate(() => window.__slides.loadCommands())
  const deck = (cmd) => page.evaluate((c) => window.__slides.run(c), cmd)
  const el = (id) => page.evaluate((id) => window.__slides.elements.find((x) => x.id === String(id)), id)
  await deck({ cmd: 'addSlide', after: 1, layout: null })
  await deck({ cmd: 'selectFrames', ids: (await page.evaluate(() => window.__slides.elements.map((x) => Number(x.id)))) })
  await deck({ cmd: 'delete' })
  const make = async (preset, x, text) => {
    const id = await deck({ cmd: 'insertShape', preset })
    await deck({ cmd: 'setBox', id: Number(id), x, y: 200, w: 240, h: 160, rot: 0 })
    await deck({ cmd: 'beginEdit', id: Number(id), x: null, y: null })
    await deck({ cmd: 'insertText', text })
    await deck({ cmd: 'endEdit' })
    return id
  }
  const [a, b, c] = [await make('ellipse', 60, 'From'), await make('rect', 420, 'alpha beta'), await make('rect', 780, 'gamma')]
  await deck({ cmd: 'selectFrames', ids: [Number(a)] })
  await deck({ cmd: 'fill', hex: 'C00000' })
  await deck({ cmd: 'line', hex: '00B050', width: 4 })
  await deck({ cmd: 'textStyle', patch: { bold: true, fontSize: 30 } })
  const slideAt = (x, y) => view.locator('.sc-slide').evaluate((el, [x, y]) => {
    const r = el.getBoundingClientRect()
    return { x: r.left + (x / window.__slides.width) * r.width, y: r.top + (y / window.__slides.height) * r.height }
  }, [x, y])
  await brush.click()
  const onB = await slideAt(440, 215)
  await page.mouse.click(onB.x, onB.y)
  let s = await el(b)
  check('PowerPoint: a shape takes the look and keeps its outline, place and text', s.shapeStyle.fillColor?.toUpperCase().endsWith('C00000') && s.shapeStyle.strokeWidth === 4 && s.textStyle.bold && s.textStyle.fontSize === 30 && s.x === 420 && s.text === 'alpha beta' && !(await on()), JSON.stringify(s))
  await deck({ cmd: 'undo' })
  s = await el(b)
  check('PowerPoint: one undo takes it back', !s.textStyle.bold && !s.shapeStyle.fillColor?.toUpperCase().endsWith('C00000'), JSON.stringify(s))
  // A table takes another's style, and a cell another's fill.
  const tables = []
  for (const y of [420, 560]) {
    tables.push(Number(await deck({ cmd: 'insertTable', rows: 2, cols: 2 })))
    await deck({ cmd: 'setBox', id: tables.at(-1), x: 60, y, w: 400, h: 80, rot: 0 })
  }
  const table = (id) => page.evaluate((id) => window.__slides.elements.find((x) => x.id === String(id)).table, id)
  await deck({ cmd: 'selectFrames', ids: [tables[0]] })
  await deck({ cmd: 'table', op: 'style', value: '{073A0DAA-6AF3-43AB-8588-CEC1D06C72B9}' })
  await deck({ cmd: 'table', op: 'banded', value: null })
  await brush.click()
  const onTable = await slideAt(62, 562)
  await page.mouse.click(onTable.x, onTable.y)
  const [t1, t2] = [await table(tables[0]), await table(tables[1])]
  check('PowerPoint: a table takes another’s style', JSON.stringify(t1) === JSON.stringify(t2) && !(await on()), JSON.stringify([t1, t2]))
  await deck({ cmd: 'selectFrames', ids: tables })
  await deck({ cmd: 'delete' })
  // Everything a drag on the slide goes around.
  await deck({ cmd: 'selectFrames', ids: [Number(a)] })
  await brush.click()
  await drag(await slideAt(400, 180), await slideAt(1100, 400))
  const all = [await el(b), await el(c)]
  check('PowerPoint: a drag paints everything it goes around', all.every((x) => x.textStyle.bold && x.shapeStyle.strokeWidth === 4), JSON.stringify(all))
  // Text's formatting goes on a word.
  await deck({ cmd: 'undo' })
  await deck({ cmd: 'beginEdit', id: Number(a), x: null, y: null })
  await brush.click()
  const word1 = await slideAt(420 + 120 + 24, 280)
  await page.mouse.click(word1.x, word1.y)
  const xml = await page.evaluate((id) => {
    const s = window.__slides
    s.run({ cmd: 'selectFrames', ids: [Number(id)] })
    return JSON.stringify(JSON.parse(s.doc.copyFrames()).frames[0].content)
  }, b)
  check('PowerPoint: text’s formatting goes on the word clicked', /"text":"beta","props":\{[^}]*"bold":true/.test(xml) && !/"text":"alpha ?","props":\{[^}]*"bold":true/.test(xml), xml.slice(0, 700))
} finally {
  await done(browser, logs)
}
