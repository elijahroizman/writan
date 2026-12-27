// Comments and notes on cells: the ones a file from Excel has, adding, answering, changing, resolving and
// deleting them, that they stay with their cells, and what's saved. SHOTS=dir saves screenshots.
import JSZip from 'jszip'
import { launch, start, open, check, done, giveName, shot } from './harness.mjs'

const shots = process.env.SHOTS
const X = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main'
const TC = 'http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments'
const OD = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
const MS = 'http://schemas.microsoft.com/office/2017/10/relationships'
const PERSON = '{97249AF3-29DC-004D-97DD-C4B015019060}'
const THREAD = '{463EC29B-9CE5-524A-8B08-C4942360C466}'

/** `bytes` with a comment by Ana on B2, answered once, and a note by Ben on A3, as Excel saves them. */
async function withComments(bytes) {
  const zip = await JSZip.loadAsync(new Uint8Array(bytes))
  const edit = async (name, f) => zip.file(name, f(await zip.file(name).async('string')))
  zip.file('xl/persons/person.xml', `<personList xmlns="${TC}"><person displayName="Ana" id="${PERSON}" userId="853503cf2fdbb925" providerId="Windows Live"/></personList>`)
  zip.file('xl/threadedComments/threadedComment1.xml', `<ThreadedComments xmlns="${TC}"><threadedComment ref="B2" dT="2026-01-05T10:54:58.70" personId="${PERSON}" id="${THREAD}"><text>Is this the final number?</text></threadedComment><threadedComment ref="B2" dT="2026-01-05T11:00:00.00" personId="${PERSON}" id="{11111111-9CE5-524A-8B08-C4942360C466}" parentId="${THREAD}"><text>Finance says yes</text></threadedComment></ThreadedComments>`)
  zip.file('xl/comments1.xml', `<comments xmlns="${X}"><authors><author>tc=${THREAD}</author><author>Ben</author></authors><commentList><comment ref="B2" authorId="0"><text><t>[Threaded comment]</t></text></comment><comment ref="A3" authorId="1"><text><r><rPr><b/></rPr><t>Ben:</t></r><r><t xml:space="preserve">\nFrom the March invoice</t></r></text></comment></commentList></comments>`)
  await edit('xl/worksheets/_rels/sheet1.xml.rels', (s) => s).catch(() => zip.file('xl/worksheets/_rels/sheet1.xml.rels', '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>'))
  await edit('xl/worksheets/_rels/sheet1.xml.rels', (s) => s.replace('</Relationships>', `<Relationship Id="rIdC" Type="${OD}/comments" Target="../comments1.xml"/><Relationship Id="rIdT" Type="${MS}/threadedComment" Target="../threadedComments/threadedComment1.xml"/></Relationships>`))
  await edit('xl/_rels/workbook.xml.rels', (s) => s.replace('</Relationships>', `<Relationship Id="rIdP" Type="${MS}/person" Target="persons/person.xml"/></Relationships>`))
  await edit('[Content_Types].xml', (s) => s.replace('</Types>', `<Override PartName="/xl/comments1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.comments+xml"/><Override PartName="/xl/threadedComments/threadedComment1.xml" ContentType="application/vnd.ms-excel.threadedcomments+xml"/><Override PartName="/xl/persons/person.xml" ContentType="application/vnd.ms-excel.person+xml"/></Types>`))
  return [...(await zip.generateAsync({ type: 'uint8array' }))]
}

const { browser, page, logs } = await launch()
try {
  await start(page)
  const view = page.locator('.view[data-active="true"]')
  const ready = () => page.getByRole('textbox', { name: 'Cells', exact: true }).waitFor()
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await ready()
  const blank = await page.evaluate(() => {
    const e = window.__sheets
    e.run({ cmd: 'paste', sheet: 0, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: 'Item\tCost\nTravel\t1240\nPrinting\t310\nVenue\t2600' })
    return [...e.save()]
  })
  const bytes = await withComments(blank)
  const openBytes = async (bytes, title) => {
    await page.evaluate(([path, bytes]) => window.__fake.files.set(path, Object.assign(new Uint8Array(bytes), { mtime: 1 })), [`/out/${title}`, bytes])
    await open(page, [`/out/${title}`])
  }
  await openBytes(bytes, 'Budget.xlsx')
  await page.waitForFunction(() => window.__sheets?.commentsOf(0).length === 2)
  const cards = () =>
    view.locator('.comment').evaluateAll((all) =>
      all.map((c) => `${c.querySelector('.comment-quote')?.textContent}${c.classList.contains('resolved') ? ' x' : ''}: ${[...c.querySelectorAll('.comment-text')].map((t) => t.textContent).join(' / ')}`),
    )
  const until = async (what, want) => {
    let got
    for (let i = 0; i < 60; i++) {
      got = await cards()
      if (JSON.stringify(got) === JSON.stringify(want)) break
      await page.waitForTimeout(50)
    }
    check(what, JSON.stringify(got) === JSON.stringify(want), JSON.stringify(got))
  }
  const cell = async (r, c) => {
    const box = await view.locator('.sg-body').boundingBox()
    return page.evaluate(([r, c, x, y]) => { const g = window.__sheets.geometryOf(0); return [x + (g.x(c) + g.x(c + 1)) / 2, y + (g.y(r) + g.y(r + 1)) / 2] }, [r, c, box.x, box.y])
  }
  await until('the inspector lists the comments and notes of a file from Excel', ['B2: Is this the final number? / Finance says yes', 'A3 · Note: From the March invoice'])
  check('their cells have a marked corner', (await view.locator('.sg-cells svg.pa path').evaluateAll((all) => all.map((p) => p.getAttribute('fill')).sort().join())) === '#8764b8,#d13438')

  await page.mouse.move(...(await cell(1, 1)))
  const peek = page.locator('.comment-peek')
  await peek.waitFor()
  check('resting the pointer on a cell shows its comment', (await peek.textContent()).includes('Is this the final number?') && (await peek.textContent()).includes('1 reply'))
  if (shots) await shot(page, `${shots}/peek.png`)
  await page.mouse.move(...(await cell(3, 1)))
  await peek.waitFor({ state: 'detached' })

  // Answering, resolving and changing.
  await page.mouse.click(...(await cell(1, 1)))
  const active = view.locator('.comment.active')
  await active.getByPlaceholder('Reply').fill('Thanks both')
  await active.getByRole('button', { name: 'Reply', exact: true }).click()
  await giveName(page, 'Cy')
  await until('a reply is added', ['B2: Is this the final number? / Finance says yes / Thanks both', 'A3 · Note: From the March invoice'])
  check('only one’s own comments can be changed', (await active.getByRole('button', { name: 'Edit' }).count()) === 1)
  await active.getByRole('button', { name: 'Edit' }).click()
  await active.getByPlaceholder('Comment').fill('Thanks, all')
  await active.getByRole('button', { name: 'Save' }).click()
  await active.getByRole('button', { name: 'Resolve' }).click()
  await until('a reply is changed, and the comment resolved', ['B2 x: Is this the final number? / Finance says yes / Thanks, all', 'A3 · Note: From the March invoice'])
  if (shots) await shot(page, `${shots}/panel.png`)

  // Adding: with the keyboard, and from the cell's menu.
  await page.mouse.click(...(await cell(3, 1)))
  await page.keyboard.press('Control+Alt+M')
  await page.getByPlaceholder('Add a comment').fill('Book by Friday')
  await page.evaluate(() => window.__sheets.run({ cmd: 'shiftRows', sheet: 0, at: 0, n: 1 }))
  check('what’s being written stays with its cell', (await active.locator('.comment-quote').first().textContent()) === 'B5')
  if (shots) await shot(page, `${shots}/writing.png`)
  await page.keyboard.press('Control+Enter')
  await until('comments follow their cells, and a new one is added', ['B3 x: Is this the final number? / Finance says yes / Thanks, all', 'A4 · Note: From the March invoice', 'B5: Book by Friday'])
  check('the keyboard is back in the cells', await page.evaluate(() => document.activeElement?.classList.contains('sg-input')))
  await page.mouse.click(...(await cell(6, 0)))
  await page.keyboard.press('Control+Alt+M')
  await page.getByPlaceholder('Add a comment').fill('Half a thought')
  await page.mouse.click(...(await cell(1, 0)), { button: 'right' })
  await page.getByRole('menuitem', { name: 'Add note' }).click()
  check('adding on another cell goes on there', (await active.locator('.comment-quote').first().textContent()) === 'A2')
  await page.keyboard.type('.')
  check('with what was written, and the keyboard', (await page.getByPlaceholder('Add a note').inputValue()) === 'Half a thought.', await page.getByPlaceholder('Add a note').inputValue())
  await page.getByPlaceholder('Add a note').fill('Everything on the trip')
  await page.getByRole('button', { name: 'Add note', exact: true }).click()
  const all = ['A2 · Note: Everything on the trip', 'B3 x: Is this the final number? / Finance says yes / Thanks, all', 'A4 · Note: From the March invoice', 'B5: Book by Friday']
  await until('a note is added from the menu', all)
  if (shots) await shot(page, `${shots}/added.png`)

  // Deleting, and undo.
  await page.mouse.click(...(await cell(4, 1)))
  await active.getByRole('button', { name: 'Delete thread' }).click()
  await until('a comment is deleted', all.slice(0, 3))
  await page.evaluate(() => window.__sheets.run({ cmd: 'undo' }))
  await until('undo brings it back', all)
  await page.evaluate(() => window.__sheets.run({ cmd: 'sort', sheet: 0, range: { r0: 1, c0: 0, r1: 4, c1: 1 }, keys: [{ col: 1, desc: true }], header: true }))
  await until('sorting takes them along', ['A2 · Note: Everything on the trip', 'B3: Book by Friday', 'B4 x: Is this the final number? / Finance says yes / Thanks, all', 'A5 · Note: From the March invoice'])

  // What's saved opens the same.
  const saved = await page.evaluate(() => [...window.__sheets.save()])
  const zip = await JSZip.loadAsync(new Uint8Array(saved))
  const part = (name) => zip.file(name).async('string')
  check('the thread says who and whether it’s resolved', /<threadedComment ref="B4"[^>]*done="1"/.test(await part('xl/threadedComments/threadedComment1.xml')))
  check('people are listed', /displayName="Ana"[^>]*Windows Live/.test(await part('xl/persons/person.xml')) && (await part('xl/persons/person.xml')).includes('displayName="Cy"'))
  check('older versions get notes and boxes', ((await part('xl/drawings/vmlDrawing1.vml')).match(/ObjectType="Note"/g) ?? []).length === 4)
  const before = await cards()
  await openBytes(saved, 'Again.xlsx')
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.some((t) => t.title.startsWith('Again')) && window.__sheets?.commentsOf(0).length === 4)
  await until('it opens again the same', before)
} finally {
  await done(browser, logs)
}
