// Older formats and other apps': each opens converted, with a note, and nothing is written until it's
// edited. Then it's saved beside the file it came from without a question, never over another file.
import { resolve } from 'node:path'
import { active, launch, start, open, check, done, tabs, settled } from './harness.mjs'

const sample = (name) => resolve(import.meta.dirname, `../samples/${name}`)
const { browser, page, logs } = await launch()
await start(page)
const note = page.locator('.view[data-active="true"] .converted-note')
const save = () => page.evaluate(() => window.__workspace.useWorkspace.getState().save())
const written = () => page.evaluate(() => [...window.__fake.files.keys()])
const word = () => page.evaluate(() => window.__docxEditor?.doc.paragraphs() ?? '')
let front
const last = async () => (await tabs(page)).find((t) => t.id === front)

for (const name of ['legacy.doc', 'legacy.rtf']) {
  await open(page, sample(name))
  await note.waitFor()
  const text = await settled(word, (t) => t.includes('Quarterly report'))
  check(`${name} opens with its text`, ['Quarterly report', 'every region', 'North'].every((w) => text.includes(w)), text)
  check(`${name} says it was converted`, (await note.innerText()).startsWith(`Opened from ${name}.`), await note.innerText())
}
await open(page, sample('legacy.odt'))
const odt = await settled(async () => ((await note.innerText()).includes('legacy.odt') ? word() : ''), (t) => t.includes('Quarterly report'))
check('legacy.odt opens with its text', odt.includes('Quarterly report'), odt)
await open(page, sample('legacy.odp'))
const odp = await settled(() => page.evaluate(() => (window.__slides ? { slides: window.__slides.slides.length, title: window.__slides.html(0) } : null)), (d) => d?.title.includes('Quarterly report'))
check('legacy.odp opens with its slides', odp?.slides === 3 && odp.title.includes('Quarterly report'), String(odp?.slides))
for (const name of ['legacy.xls', 'legacy.ods']) {
  await open(page, sample(name))
  const text = () => page.evaluate(() => (window.__sheets ? new TextDecoder().decode(window.__sheets.doc.exportCsv()) : ''))
  const csv = await settled(async () => ((await note.innerText()).includes(name) ? text() : ''), (t) => t.includes('Region'))
  check(`${name} opens with its cells`, csv.startsWith('Region'), csv.slice(0, 200))
}

check('opening writes nothing', (await written()).length === 0, JSON.stringify(await written()))

// The .doc's new file doesn't exist yet.
await open(page, sample('legacy.rtf'))
front = await active(page)
await page.evaluate(() => (window.__fake.savePath = '/asked.docx'))
await page.keyboard.type('Draft. ')
// Autosave does it.
const first = await settled(last, (t) => t.path.endsWith('.docx'))
check('an edit saves it beside its file, without asking', first.path === sample('legacy.docx'), JSON.stringify(first))
check('the note says where it went', (await note.innerText()) === 'Saved as legacy.docx. legacy.rtf hasn’t changed', await note.innerText())

await open(page, sample('legacy.doc'))
await settled(word, (t) => t.includes('Prepared for the board'))
await save()
const second = await settled(async () => (await tabs(page))[0], (t) => t.path.endsWith('.docx'))
check('another file’s name is never taken', second.path === sample('legacy 2.docx'), JSON.stringify(second))
check('the originals aren’t written', (await written()).every((p) => p.endsWith('.docx')), JSON.stringify(await written()))

// An old file under a new name isn't written over either, whatever has happened to its tab since.
await page.evaluate(async (path) => {
  window.__fake.files.set('/docs/Renamed.docx', new Uint8Array(await (await fetch(window.__fake.fsUrl(path))).arrayBuffer()))
}, sample('legacy.doc'))
await open(page, '/docs/Renamed.docx')
await settled(word, (t) => t.includes('Prepared for the board'))
const renamed = await active(page)
const before = await page.evaluate(() => window.__fake.files.get('/docs/Renamed.docx').mtime)
await page.evaluate((id) => {
  const ws = window.__workspace.useWorkspace.getState()
  ws.markDirty(id, true)
  return ws.duplicateTab(id)
}, renamed)
await settled(() => active(page), (id) => id !== renamed)
await settled(word, (t) => t.includes('Prepared for the board'))
await save()
await page.evaluate((id) => window.__workspace.useWorkspace.getState().save(id), renamed)
const names = (await written()).filter((p) => p.startsWith('/docs/')).sort()
const kept = await page.evaluate(() => window.__fake.files.get('/docs/Renamed.docx').mtime)
check('an old file named .docx is kept too', kept === before && names.join() === '/docs/Renamed 2.docx,/docs/Renamed 3.docx,/docs/Renamed.docx', names.join())

// Save As goes just where it's told, and the tab stays there.
await page.evaluate(() => (window.__fake.savePath = '/docs/Template.dotx'))
await open(page, sample('legacy.odt'))
await settled(word, (t) => t.includes('Quarterly report'))
const picked = await active(page)
await page.evaluate(() => window.__workspace.useWorkspace.getState().save(undefined, { saveAs: true }))
const template = await settled(async () => (await tabs(page)).find((t) => t.id === picked), (t) => t.path.endsWith('.dotx'))
check('Save As keeps the type that was picked', template.path === '/docs/Template.dotx', JSON.stringify(template))

// Where nothing can be written, Save asks for a place.
await open(page, sample('legacy-design.ppt'))
await note.waitFor()
await page.evaluate(() => {
  const { files } = window.__fake
  const set = files.set.bind(files)
  files.set = (path, bytes) => {
    if (!path.startsWith('/out/')) throw 'Read-only file system'
    return set(path, bytes)
  }
  window.__fake.savePath = '/out/deck.pptx'
})
await save()
const third = await settled(async () => (await tabs(page)).find((t) => t.path.includes('deck') || t.path.includes('design')), (t) => t.path.endsWith('.pptx'))
check('a folder that can’t be written to is asked about', third.path === '/out/deck.pptx', JSON.stringify(third))

await done(browser, logs)
