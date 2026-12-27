// Notes that always show: turning that on and off, moving and resizing their boxes, formatting their text,
// and what's saved. SHOTS=dir saves screenshots.
import JSZip from 'jszip'
import { launch, start, check, done, open, settled, shot } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch()
try {
  await start(page)
  const view = page.locator('.view[data-active="true"]')
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.getByRole('textbox', { name: 'Cells', exact: true }).waitFor()
  await page.evaluate(() => {
    const e = window.__sheets
    e.run({ cmd: 'paste', sheet: 0, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: 'Item\tCost\nTravel\t1240\nPrinting\t310\nVenue\t2600' })
    e.comment(0, { do: 'add', row: 1, col: 1, note: true, author: 'Ana', text: 'Check the March invoice first' })
    e.comment(0, { do: 'add', row: 8, col: 0, note: true, author: 'Ben', text: 'Total goes here' })
  })
  const cell = async (r, c) => {
    const box = await view.locator('.sg-body').boundingBox()
    return page.evaluate(([r, c, x, y]) => { const g = window.__sheets.geometryOf(0); return [x + (g.x(c) + g.x(c + 1)) / 2, y + (g.y(r) + g.y(r + 1)) / 2] }, [r, c, box.x, box.y])
  }
  const looks = () => page.evaluate(() => window.__sheets.commentsOf(0).map((c) => c.look))
  const notes = view.locator('.sg-note')
  const menu = async (r, c, name) => {
    await page.mouse.click(...(await cell(r, c)), { button: 'right' })
    await page.getByRole('menuitem', { name }).click()
  }

  await menu(1, 1, 'Always show note')
  const note = notes.first()
  check('a note is shown on the sheet', (await settled(() => notes.count(), (n) => n === 1)) === 1 && (await note.textContent()) === 'Ana:\nCheck the March invoice first', await note.textContent())
  await page.mouse.move(...(await cell(1, 1)))
  await page.waitForTimeout(500)
  check('and not again under the pointer', (await page.locator('.comment-peek').count()) === 0)

  const before = await note.boundingBox()
  const drag = async (from, by) => {
    await page.mouse.move(...from)
    await page.mouse.down()
    await page.mouse.move(from[0] + by[0] / 2, from[1] + by[1] / 2)
    await page.mouse.move(from[0] + by[0], from[1] + by[1])
    await page.mouse.up()
  }
  await drag([before.x + 40, before.y + 40], [120, 60])
  const moved = await settled(() => note.boundingBox(), (b) => Math.abs(b.x - before.x - 120) <= 2)
  check('dragging moves it', Math.abs(moved.x - before.x - 120) <= 2 && Math.abs(moved.y - before.y - 60) <= 2 && Math.abs(moved.width - before.width) <= 2, JSON.stringify([before, moved]))
  await drag([moved.x + moved.width, moved.y + moved.height], [50, 30])
  const grown = await settled(() => note.boundingBox(), (b) => Math.abs(b.width - moved.width - 50) <= 2)
  check('a corner resizes it', Math.abs(grown.width - moved.width - 50) <= 2 && Math.abs(grown.height - moved.height - 30) <= 2 && Math.abs(grown.x - moved.x) <= 2, JSON.stringify([moved, grown]))
  await page.keyboard.press('Control+Z')
  const back = await settled(() => note.boundingBox(), (b) => Math.abs(b.width - moved.width) <= 1)
  check('and undo puts it back', Math.abs(back.width - moved.width) <= 1)

  // Only the words selected in its card.
  const text = view.locator('.comment.active .comment-text')
  const words = await text.evaluate((el) => {
    const range = document.createRange()
    const node = document.createTreeWalker(el, NodeFilter.SHOW_TEXT).nextNode()
    range.setStart(node, 10)
    range.setEnd(node, 15)
    const box = range.getBoundingClientRect()
    return [box.left + 1, box.right - 1, box.top + box.height / 2]
  })
  await page.mouse.move(words[0], words[2])
  await page.mouse.down()
  await page.mouse.move(words[1], words[2], { steps: 4 })
  await page.mouse.up()
  await view.getByRole('button', { name: 'Bold note text' }).click()
  const bold = () => note.locator('span').evaluateAll((all) => all.filter((s) => s.style.fontWeight === '700').map((s) => s.textContent))
  check('the selected words turn bold', JSON.stringify(await settled(bold, (b) => b.length === 2)) === '["Ana:","March"]', JSON.stringify(await bold()))
  await view.getByRole('button', { name: 'Italic note text' }).click()
  const italic = await settled(() => note.locator('span').evaluateAll((all) => all.filter((s) => s.style.fontStyle === 'italic').map((s) => s.textContent)), (b) => b.length === 1)
  check('and stay selected for the next button', JSON.stringify(italic) === '["March"]', JSON.stringify(italic))
  await view.getByLabel('Note color').evaluate((el) => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(el, '#ddebf7')
    el.dispatchEvent(new Event('input', { bubbles: true }))
  })
  check('the box takes a color', (await settled(looks, (l) => l[0].fill === '#ddebf7'))[0].fill === '#ddebf7')
  if (shots) await shot(page, `${shots}/note.png`)

  await view.getByRole('button', { name: 'Show all notes' }).click()
  check('every note shows', (await settled(() => notes.count(), (n) => n === 2)) === 2)
  await page.evaluate(() => window.__sheets.run({ cmd: 'freeze', sheet: 0, rows: 2, cols: 1 }))
  await settled(() => view.locator('.sg-pane .sg-note').count(), (n) => n > 0)
  check('also over frozen cells', (await view.locator('.sg-pane .sg-note').count()) > 0)
  await page.evaluate(() => window.__sheets.run({ cmd: 'freeze', sheet: 0, rows: 0, cols: 0 }))

  // One far below its cell still shows where it is.
  const scroll = (top) => view.locator('.sg-scroller').evaluate((el, top) => el.scrollTo(0, top), top)
  const place = (anchor) => page.evaluate((anchor) => { const e = window.__sheets; e.comment(0, { do: 'place', on: e.commentsOf(0)[1].id, anchor }) }, anchor)
  const [, { anchor: near }] = await looks()
  await place([1, 0, 100, 0, 4, 0, 104, 0])
  await scroll(2000)
  check('a note shows far from its cell', (await settled(() => view.locator('.sg-note', { hasText: 'Total goes here' }).count(), (n) => n === 1)) === 1)
  await scroll(0)
  await place(near)

  // What's saved, and read again.
  const bytes = await page.evaluate(() => [...window.__sheets.save()])
  const zip = await JSZip.loadAsync(new Uint8Array(bytes))
  const vml = await zip.file('xl/drawings/vmlDrawing1.vml').async('string')
  check('the file says they show', (vml.match(/<x:Visible\/>/g) ?? []).length === 2 && vml.includes('fillcolor="#ddebf7"'), vml.slice(-600))
  const was = JSON.stringify(await looks())
  await page.evaluate((bytes) => window.__fake.files.set('/out/Notes.xlsx', Object.assign(new Uint8Array(bytes), { mtime: 1 })), bytes)
  await open(page, ['/out/Notes.xlsx'])
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === '/out/Notes.xlsx') && window.__sheets?.commentsOf(0).length === 2)
  check('and they come back as they were', JSON.stringify(await looks()) === was, JSON.stringify(await looks()))

  await menu(8, 0, 'Hide note')
  check('one is hidden again', (await settled(() => notes.count(), (n) => n === 1)) === 1)
  await menu(8, 0, 'Convert to comment')
  check('a note becomes a comment', (await settled(() => page.evaluate(() => window.__sheets.commentsOf(0).map((c) => c.note).join()), (n) => n === 'true,false')) === 'true,false')
  await menu(1, 1, 'Edit note')
  const box = view.locator('.comment.active textarea')
  check('a note is edited from the menu', (await box.inputValue()) === 'Check the March invoice first')
  await box.fill('Check the March invoice twice')
  await page.keyboard.press('Control+Enter')
  check('and keeps its formatting', JSON.stringify(await settled(async () => (await note.locator('span').evaluateAll((all) => all.filter((s) => s.style.fontStyle === 'italic').map((s) => s.textContent))), (b) => b.length === 1)) === '["March"]' && (await note.textContent()).endsWith('twice'), await note.textContent())

  // A picture behind a note, which a copy of its cell keeps.
  const { png } = await page.evaluate(async () => {
    const c = Object.assign(document.createElement('canvas'), { width: 4, height: 4 })
    c.getContext('2d').fillRect(0, 0, 4, 4)
    return { png: [...new Uint8Array(await (await new Promise((r) => c.toBlob(r))).arrayBuffer())] }
  })
  const pictured = await JSZip.loadAsync(new Uint8Array(bytes))
  pictured.file('xl/media/image9.png', new Uint8Array(png))
  pictured.file('xl/drawings/_rels/vmlDrawing1.vml.rels', '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/image9.png"/></Relationships>')
  pictured.file('xl/drawings/vmlDrawing1.vml', vml.replace('<v:fill color2="#ffffe1"/>', '<v:fill color2="#ffffe1" o:relid="rId1" type="frame"/>'))
  const types = await pictured.file('[Content_Types].xml').async('string')
  pictured.file('[Content_Types].xml', types.includes('Extension="png"') ? types : types.replace('<Default ', '<Default Extension="png" ContentType="image/png"/><Default '))
  await page.evaluate((bytes) => window.__fake.files.set('/out/Pictured.xlsx', Object.assign(new Uint8Array(bytes), { mtime: 1 })), [...(await pictured.generateAsync({ type: 'uint8array' }))])
  await open(page, ['/out/Pictured.xlsx'])
  await page.waitForFunction(() => window.__sheets?.commentsOf(0).some((c) => c.look?.picture))
  await page.evaluate(() => { const e = window.__sheets; e.paste(e.copy(0, { r0: 8, c0: 0, r1: 8, c1: 0 }), false, { r0: 12, c0: 4, r1: 12, c1: 4 }, 0) })
  const drawn = () => view.locator('.sg-note-text').evaluateAll((all) => all.filter((n) => n.style.backgroundImage.startsWith('url("blob:')).length)
  check('a note’s picture shows, also on a copy', (await settled(drawn, (n) => n === 2)) === 2, String(await drawn()))
  if (shots) await shot(page, `${shots}/picture.png`)
} finally {
  await done(browser, logs)
}
