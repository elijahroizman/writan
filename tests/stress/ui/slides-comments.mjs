// Comments on slides: the ones a file from PowerPoint has, adding, answering, changing, resolving, moving and
// deleting them, that they stay on their words, and what's saved. SHOTS=dir saves screenshots.
import JSZip from 'jszip'
import { launch, start, open, check, done, giveName, shot } from './harness.mjs'

const shots = process.env.SHOTS
const A = 'http://schemas.openxmlformats.org/drawingml/2006/main'
const P = 'http://schemas.openxmlformats.org/presentationml/2006/main'
const P188 = 'http://schemas.microsoft.com/office/powerpoint/2018/8/main'
const OD = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
const MS = 'http://schemas.microsoft.com/office/2018/10/relationships'
const ANA = '{720ED06B-9B19-35B8-20A1-29290B871DB7}'

const zipped = (bytes) => JSZip.loadAsync(new Uint8Array(bytes))
const edit = async (zip, name, f) => zip.file(name, f(await zip.file(name).async('string')))
const said = (text) => `<p188:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US"/><a:t>${text}</a:t></a:r></a:p></p188:txBody>`

/** `bytes` with a comment by Ana on the first slide's title, answered once, as PowerPoint saves them. */
async function newer(bytes) {
  const zip = await zipped(bytes)
  const pc = 'xmlns:pc="http://schemas.microsoft.com/office/powerpoint/2013/main/command"'
  zip.file('ppt/authors.xml', `<p188:authorLst xmlns:p188="${P188}"><p188:author id="${ANA}" name="Ana Lee" initials="AL" userId="S::ana@example.com::1" providerId="AD"/></p188:authorLst>`)
  zip.file('ppt/comments/modernComment_100_0.xml', `<p188:cmLst xmlns:a="${A}" xmlns:p188="${P188}"><p188:cm id="{58E48DB1-C255-42C5-833E-26BE17624FE5}" authorId="${ANA}" created="2026-08-21T16:22:22.914"><ac:deMkLst xmlns:ac="http://schemas.microsoft.com/office/drawing/2013/main/command"><pc:docMk ${pc}/><pc:sldMk ${pc} cId="0" sldId="256"/><ac:spMk id="2" creationId="{00000000-0000-0000-0000-000000000000}"/></ac:deMkLst><p188:replyLst><p188:reply id="{A7499343-5459-44E1-B54D-4071EFDBBD66}" authorId="${ANA}" created="2026-08-21T16:22:39.274">${said('Or shorter')}</p188:reply></p188:replyLst>${said('Is this the title?')}</p188:cm></p188:cmLst>`)
  await edit(zip, 'ppt/_rels/presentation.xml.rels', (s) => s.replace('</Relationships>', `<Relationship Id="rIdA" Type="${MS}/authors" Target="authors.xml"/></Relationships>`))
  await edit(zip, 'ppt/slides/_rels/slide1.xml.rels', (s) => s.replace('</Relationships>', `<Relationship Id="rIdC" Type="${MS}/comments" Target="../comments/modernComment_100_0.xml"/></Relationships>`))
  await edit(zip, '[Content_Types].xml', (s) => s.replace('</Types>', '<Override PartName="/ppt/authors.xml" ContentType="application/vnd.ms-powerpoint.authors+xml"/><Override PartName="/ppt/comments/modernComment_100_0.xml" ContentType="application/vnd.ms-powerpoint.comments+xml"/></Types>'))
  return [...(await zip.generateAsync({ type: 'uint8array' }))]
}

/** `bytes` with one of the older comments on its first slide. */
async function older(bytes) {
  const zip = await zipped(bytes)
  zip.file('ppt/commentAuthors.xml', `<p:cmAuthorLst xmlns:p="${P}"><p:cmAuthor id="0" name="Ben" initials="B" lastIdx="1" clrIdx="0"/></p:cmAuthorLst>`)
  zip.file('ppt/comments/comment1.xml', `<p:cmLst xmlns:p="${P}"><p:cm authorId="0" dt="2012-03-04T10:00:00.000" idx="1"><p:pos x="576" y="288"/><p:text>From 2012</p:text></p:cm></p:cmLst>`)
  await edit(zip, 'ppt/_rels/presentation.xml.rels', (s) => s.replace('</Relationships>', `<Relationship Id="rIdA" Type="${OD}/commentAuthors" Target="commentAuthors.xml"/></Relationships>`))
  await edit(zip, 'ppt/slides/_rels/slide1.xml.rels', (s) => s.replace('</Relationships>', `<Relationship Id="rIdC" Type="${OD}/comments" Target="../comments/comment1.xml"/></Relationships>`))
  await edit(zip, '[Content_Types].xml', (s) => s.replace('</Types>', '<Override PartName="/ppt/commentAuthors.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.commentAuthors+xml"/><Override PartName="/ppt/comments/comment1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.comments+xml"/></Types>'))
  return [...(await zip.generateAsync({ type: 'uint8array' }))]
}

const { browser, page, logs } = await launch()
try {
  await start(page)
  const view = page.locator('.view[data-active="true"]')
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.waitForFunction(() => window.__slides?.slides.length === 2)
  const blank = await page.evaluate(() => {
    const e = window.__slides
    e.run({ cmd: 'beginEdit', id: 2, x: null, y: null })
    e.run({ cmd: 'insertText', text: 'Plans for the spring' })
    e.run({ cmd: 'endEdit' })
    return [...e.save()]
  })
  const openBytes = async (bytes, title) => {
    await page.evaluate(([path, bytes]) => window.__fake.files.set(path, Object.assign(new Uint8Array(bytes), { mtime: 1 })), [`/out/${title}`, bytes])
    await open(page, [`/out/${title}`])
    await page.waitForFunction(() => window.__slides?.slides[0]?.comments?.length === 1)
  }
  await openBytes(await newer(blank), 'Plans.pptx')
  const cards = () =>
    view.locator('.comment').evaluateAll((all) =>
      all.map((c) => `${c.querySelector('.comment-quote:not(.task)')?.textContent ?? ''}${c.classList.contains('resolved') ? ' x' : ''}: ${[...c.querySelectorAll('.comment-text')].map((t) => t.textContent).join(' / ')}`),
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
  const TITLE = 'Plans for the spring'
  await until('the inspector lists the comments of a file from PowerPoint', [`${TITLE}: Is this the title? / Or shorter`])
  const mark = view.locator('.sc-comment')
  check('each has a mark on the slide, and the slide one in the list', (await mark.count()) === 1 && (await mark.textContent()) === 'AL' && (await view.locator('.slide-transition-mark[title="1 comment"]').count()) === 1)
  await mark.hover()
  const peek = page.locator('.comment-peek')
  await peek.waitFor()
  check('resting the pointer on it shows the comment', /Is this the title\?.*1 reply/s.test(await peek.textContent()))
  if (shots) await shot(page, `${shots}/slides-peek.png`)

  // Answering and resolving.
  await mark.click()
  const active = view.locator('.comment.active')
  await active.getByPlaceholder('Reply').fill('Shorter, yes')
  await active.getByRole('button', { name: 'Reply', exact: true }).click()
  await giveName(page, 'Cy')
  await until('a click on the mark opens the thread, to answer', [`${TITLE}: Is this the title? / Or shorter / Shorter, yes`])
  check('and picks the shape it’s on', (await page.evaluate(() => window.__slides.state.frames.join())) === '2')

  // On some words, from the keyboard, and then typing before them.
  await page.evaluate(() => window.__slides.run({ cmd: 'selectText', id: 2, anchor: [[0], 14], focus: [[0], 20] }))
  await page.locator('[data-engine-input]').first().focus()
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+Alt+a' : 'Control+Alt+m')
  await view.getByPlaceholder('Add a comment').fill('Or summer?')
  await page.keyboard.press('Control+Enter')
  await until('the shortcut comments on the selected words', [`${TITLE}: Is this the title? / Or shorter / Shorter, yes`, 'spring: Or summer?'])
  await page.evaluate(() => {
    const e = window.__slides
    e.run({ cmd: 'selectText', id: 2, anchor: [[0], 0], focus: [[0], 0] })
    e.run({ cmd: 'insertText', text: 'Our ' })
    e.run({ cmd: 'endEdit' })
  })
  await until('a comment stays on its words', [`Our ${TITLE}: Is this the title? / Or shorter / Shorter, yes`, 'spring: Or summer?'])
  check('which are highlighted', (await view.locator('.sc-commented').count()) === 1)
  if (shots) await shot(page, `${shots}/slides-comments.png`)

  // Dragging a mark, and changing and resolving a comment.
  const second = view.getByRole('button', { name: 'Comment by Cy: Or summer?' })
  const from = await second.boundingBox()
  await page.mouse.move(from.x + 12, from.y + 12)
  await page.mouse.down()
  await page.mouse.move(from.x - 88, from.y + 72, { steps: 4 })
  await page.mouse.up()
  const to = await second.boundingBox()
  check('a mark can be dragged', Math.abs(to.x - from.x + 100) < 2 && Math.abs(to.y - from.y - 60) < 2, JSON.stringify([from, to]))
  await second.click()
  await active.getByRole('button', { name: 'Edit' }).click()
  await active.getByPlaceholder('Comment', { exact: true }).fill('Or autumn?')
  await active.getByRole('button', { name: 'Save' }).click()
  await active.getByRole('button', { name: 'Resolve' }).click()
  await until('a comment can be changed and resolved', [`Our ${TITLE}: Is this the title? / Or shorter / Shorter, yes`, 'spring x: Or autumn?'])

  // Saved, as PowerPoint has them, and read again.
  const saved = await page.evaluate(() => [...window.__slides.save()])
  const zip = await zipped(saved)
  const part = await zip.file('ppt/comments/modernComment_100_0.xml').async('string')
  const authors = await zip.file('ppt/authors.xml').async('string')
  check('it saves them as PowerPoint does', /status="resolved"/.test(part) && /<ac:txMk cp="18" len="6"\/>/.test(part) && /<p188:pos /.test(part) && /name="Cy"/.test(authors) && /userId="S::ana@example.com::1"/.test(authors), part)

  // Undo takes back one change at a time, and deleting takes the thread.
  await page.evaluate(() => window.__slides.run({ cmd: 'undo' }))
  await until('undo opens it again', [`Our ${TITLE}: Is this the title? / Or shorter / Shorter, yes`, 'spring: Or autumn?'])
  await view.locator('.comment').first().click()
  await active.getByRole('button', { name: 'Delete thread' }).click()
  await until('a thread can be deleted', ['spring: Or autumn?'])

  // One on the slide, from its menu.
  const box = await view.locator('.sc-slide').boundingBox()
  await page.mouse.click(box.x + box.width - 20, box.y + box.height - 20, { button: 'right' })
  await page.getByRole('menuitem', { name: 'Add comment' }).click()
  await view.getByPlaceholder('Add a comment').fill('For everyone')
  await view.getByRole('button', { name: 'Comment', exact: true }).click()
  await until('the menu comments on the slide', ['spring: Or autumn?', ': For everyone'])
  if (shots) await shot(page, `${shots}/slides-more.png`)

  // Reacting to one, and giving it to someone with a day.
  const first = () => page.evaluate(() => { const { reactions, task } = window.__slides.slides[0].comments.find((c) => c.text === 'For everyone'); return JSON.stringify([reactions, task]) })
  const now = async (what, want) => {
    let got
    for (let i = 0; i < 60 && got !== JSON.stringify(want); i++) {
      if (i) await page.waitForTimeout(50)
      got = await first()
    }
    check(what, got === JSON.stringify(want), got)
  }
  await active.getByRole('button', { name: 'React' }).click()
  await page.getByRole('menuitem', { name: 'Thumbs up' }).click()
  await now('a comment can be reacted to', [[{ emoji: '👍', by: ['Cy'] }], null])
  await active.getByLabel('Assigned to').selectOption({ label: 'Someone else…' })
  await active.getByLabel('Assigned to').fill('Dee')
  await page.keyboard.press('Enter')
  await active.getByLabel('Due').fill('2027-01-31')
  await active.getByLabel('Done').check()
  await now('and given to someone, by a day, and done', [[{ emoji: '👍', by: ['Cy'] }], { to: ['Dee'], due: '2027-01-31', done: true }])
  if (shots) await shot(page, `${shots}/slides-task.png`)
  await view.locator('.comment').first().click()
  check('which the list says', /Assigned to Dee, due .*2027, done/.test(await view.locator('.comment-quote.task').textContent()))
  const tasks = await (await zipped(await page.evaluate(() => [...window.__slides.save()]))).file('ppt/comments/modernComment_100_0.xml').async('string')
  check('it’s saved where PowerPoint keeps it', /complete="100%"/.test(tasks) && /dueDate="2027-01-31T00:00:00.000"/.test(tasks) && /<p223:rxn type="👍"><p223:instance time="[\d-]+T[\d:.]+" authorId="\{/.test(tasks), tasks)
  await view.locator('.comment-author').last().click()
  await active.getByRole('button', { name: /^👍/ }).click()
  await active.getByLabel('Assigned to').selectOption({ label: 'Nobody' })
  await now('both can be taken back', [null, null])

  // On a table's cell: its mark goes there.
  await page.evaluate(() => {
    const e = window.__slides
    e.run({ cmd: 'setActive', index: 1 })
    e.run({ cmd: 'insertTable', rows: 3, cols: 3 })
    const t = e.elements.find((el) => el.type === 'table')
    e.run({ cmd: 'beginEdit', id: Number(t.id), x: t.x + t.width / 2, y: t.y + t.height / 2 })
    e.run({ cmd: 'insertText', text: 'Middle' })
  })
  await page.locator('[data-engine-input]').first().focus()
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+Alt+a' : 'Control+Alt+m')
  await view.getByPlaceholder('Add a comment').fill('Which one?')
  await page.keyboard.press('Control+Enter')
  await until('a comment can be on a table’s cell', ['Middle: Which one?'])
  const inCell = await page.evaluate(() => {
    const e = window.__slides
    const t = e.elements.find((el) => el.type === 'table')
    const [x, y] = e.slides[1].comments[0].at
    return x > t.width / 3 && x < (t.width * 2) / 3 && y > t.height / 4 && y < (t.height * 2) / 3
  })
  check('with its mark there', inCell)
  if (shots) await shot(page, `${shots}/slides-cell.png`)

  // The older kind stays the older kind until one is resolved.
  await openBytes(await older(blank), 'Old.pptx')
  await until('older comments show', [': From 2012'])
  await view.locator('.comment').click()
  await active.getByPlaceholder('Reply').fill('Still true')
  await active.getByRole('button', { name: 'Reply', exact: true }).click()
  await until('and can be answered', [': From 2012 / Still true'])
  const names = async () => Object.keys((await zipped(await page.evaluate(() => [...window.__slides.save()]))).files).filter((n) => /omment|uthors/.test(n) && !n.endsWith('/')).sort()
  check('they’re saved as they were', (await names()).join() === 'ppt/commentAuthors.xml,ppt/comments/comment1.xml', String(await names()))
  await active.getByRole('button', { name: 'Resolve' }).click()
  await until('resolved', [' x: From 2012 / Still true'])
  check('and as the newer kind once one is resolved', (await names()).join() === 'ppt/authors.xml,ppt/comments/modernComment_100_0.xml', String(await names()))
} finally {
  await done(browser, logs)
}
