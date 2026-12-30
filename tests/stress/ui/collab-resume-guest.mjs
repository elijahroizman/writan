// A guest whose Writan quits or crashes while the host is away: their copy opens again as the shared
// document, and what they did still arrives. Nobody ends up with two versions of it.
//
// Both pages do what the app's do, and are killed with the relay that has their files (`appPair` in
// harness.mjs). Build that first:
//   cd src-tauri && cargo build -p collab-relay
// SHOTS=dir saves screenshots.
import { appPair, check, open, settled, tabs } from './harness.mjs'

const p = await appPair('collab-resume-guest')
const { a, b } = p
const quits = () => b.page.evaluate(() => window.__fake.calls.filter((c) => c === 'quit_app').length)
/** What was typed is on disk by now, and crash recovery says so. */
const written = async () => {
  await b.page.waitForTimeout(1000)
  await b.page.evaluate(() => window.__writeRecovery())
}

try {
  const file = await p.begin('docx')
  await p.type(b.page, 'Together.')
  await p.has(a.page, 'Together.')

  // ── Quitting
  await p.hostCloses()
  await p.type(b.page, 'Overnight.')
  await b.page.evaluate(() => window.__fake.emit('menu', 'quit'))
  const quit = p.dialog('Quit before Ada has your last changes?')
  await quit.waitFor()
  check('quitting says when they go', (await quit.innerText()).includes('Writan keeps them, and opens “Plan” again next time. They go once Ada has it open too.'), await quit.innerText())
  await p.pic('quit')
  await quit.getByRole('button', { name: 'Quit', exact: true }).click()
  await settled(quits, (n) => n === 1)
  await p.again()
  await p.ready(b.page)
  check('it opens again, with what they typed', (await p.has(b.page, 'Overnight.')) && (await p.text(b.page)).includes('Together.'))
  check('as the shared document, though the host is away', (await p.share(b.page))?.role === 'guest' && (await p.says(b.page, 'Ada closed the document. Keep editing')), await p.banner(b.page))
  check('in one tab, with its own name', (await tabs(b.page)).map((t) => t.title).join() === 'Plan', JSON.stringify(await tabs(b.page)))
  const outline = await settled(() => b.page.locator('.outline, [aria-label="Outline"]').first().innerText({ timeout: 1000 }).catch(() => ''), (t) => t.includes('Overnight.'))
  check('and its outline has it too', outline.includes('Overnight.'), outline)
  await p.pic('again')
  await p.type(b.page, 'At breakfast.')
  check('the host opens it, and both are live', (await p.hostOpens(file)) && (await p.live(b.page)))
  check('everything arrives, once', (await p.once('Overnight.')) && (await p.once('At breakfast.')))
  await p.type(a.page, 'Good morning.')
  check('and they go on together', (await p.once('Good morning.')) && (await p.same()))

  // ── A crash
  await p.hostCloses()
  await p.type(b.page, 'Unsent.')
  await written()
  await p.again()
  await p.ready(b.page)
  check('after a crash it opens again too, in one tab', (await p.has(b.page, 'Unsent.')) && (await p.text(b.page)).includes('Good morning.') && (await tabs(b.page)).length === 1, JSON.stringify(await tabs(b.page)))
  // Again before anything arrived, and with more.
  await p.type(b.page, 'More.')
  await written()
  await p.again()
  await p.ready(b.page)
  check('and after another', await p.has(b.page, 'More.'))
  check('and goes on', (await p.hostOpens(file)) && (await p.once('Unsent.')) && (await p.once('More.')) && (await p.same()))

  // ── A crash with a change on its way, which the host has already or never gets
  p.freeze()
  await p.type(b.page, 'On its way.')
  await p.type(b.page, 'Behind it.')
  await written()
  await p.again()
  p.thaw()
  await p.ready(b.page)
  check('a change the host took before the crash arrives once', (await p.live(b.page)) && (await p.once('On its way.')) && (await p.once('Behind it.')) && (await p.same()), await p.text(a.page))
  // What's on the disk is from before they went: the log is ahead of it.
  p.freeze()
  for (const words of ['Out.', 'Waiting.', 'Still waiting.']) await p.type(b.page, words)
  await written()
  p.thaw()
  await p.has(a.page, 'Still waiting.')
  await p.again()
  await p.ready(b.page)
  check('changes that arrived right before a crash aren’t made again', (await p.live(b.page)) && (await p.once('Out.')) && (await p.once('Waiting.')) && (await p.once('Still waiting.')) && (await p.same()), (await p.text(a.page)).slice(0, 200))
  p.freeze()
  await p.type(b.page, 'Cut off.')
  await p.type(b.page, 'And this.')
  await written()
  await p.again()
  await p.hostCrashes()
  await p.ready(b.page)
  check('and so does one that got lost', (await p.live(b.page)) && (await p.once('Cut off.')) && (await p.once('And this.')) && (await p.same()), await p.text(a.page))
  await p.hostCloses()
  await p.type(b.page, 'With the book.')

  // ── Two documents, one a workbook, beside one of their own
  const book = await p.begin('xlsx', 'Budget')
  await p.type(b.page, 'one')
  await p.has(a.page, 'one')
  await p.hostCloses()
  await p.type(b.page, 'three')
  const front = await b.page.evaluate(async () => {
    const ws = window.__workspace.useWorkspace
    const id = ws.getState().activeId
    ws.getState().newDocument('docx')
    return id
  })
  await b.page.waitForFunction(() => window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId))
  await b.page.evaluate(() => window.__docxEditor.run({ cmd: 'insertText', text: 'Mine' }))
  const own = (await tabs(b.page)).at(-1).title
  await b.page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), front)
  await written()
  await p.again()
  await settled(() => tabs(b.page), (t) => t.length === 3)
  check('all open again, under their own names', (await tabs(b.page)).map((t) => t.title).sort().join() === ['Budget', 'Plan', own].sort().join(), JSON.stringify(await tabs(b.page)))
  await p.ready(b.page)
  check('with the one in front that was', (await b.page.locator('.tab.active').innerText()).includes('Budget'))
  check('xlsx: with what they typed', await p.has(b.page, 'three'))
  check('xlsx: which arrives', (await p.hostOpens(book)) && (await p.once('three')) && (await p.same()))
  const arrived = async () => {
    await open(a.page, file)
    return (await settled(() => a.page.evaluate(() => document.querySelector('.view[data-active="true"] .docx-pages')?.innerText ?? ''), (t) => t.includes('With the book.'))).includes('With the book.')
  }
  check('and so does what they did in the other, which they haven’t looked at since', await arrived())
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}
await p.end()
