// Version history: each version shown as the document itself (text, a workbook's sheets, Word
// pages, slides, a PDF), scrubbing the timeline, naming, restoring, deleting and saving a
// version, and finding the Word versions that have some text. The fake bridge keeps versions in memory the way src-tauri/src/history.rs does:
// write_file with x-history adds one, newest first.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, done, TMP } from './harness.mjs'

const dir = join(TMP, 'history')
mkdirSync(dir, { recursive: true })
const NOTES = join(dir, 'Notes.txt')
// Oldest first. The file on disk is the newest.
const drafts = ['Plan\n\nWe open in May.\n', 'Plan\n\nWe open in June.\n', 'Plan\n\nWe open in June.\n\nBring snacks.\n']
writeFileSync(NOTES, drafts.at(-1))

/** A Word document of `paras`. */
async function docx(paras) {
  const zip = new JSZip()
  zip.file('[Content_Types].xml', '<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>')
  zip.file('_rels/.rels', '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>')
  zip.file('word/document.xml', `<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>${paras.map((t) => `<w:p><w:r><w:t xml:space="preserve">${t}</w:t></w:r></w:p>`).join('')}<w:sectPr/></w:body></w:document>`)
  return zip.generateAsync({ type: 'nodebuffer' })
}

// Seven versions of a Word document. The budget is in versions 2 to 4, and 5 is damaged.
const REPORT = join(dir, 'Report.docx')
const reports = await Promise.all([1, 2, 3, 4, 5, 6, 7].map((n) => (n === 5 ? Buffer.from('damaged') : docx(['Report', ...(n >= 2 && n <= 4 ? ['The Budget is 4,000 euros.'] : []), `Draft ${n}`]))))
writeFileSync(REPORT, reports.at(-1))

const seed = {
  [NOTES]: drafts.map((text, i) => ({ text, label: i === 1 ? 'Moved to June' : undefined })),
  [REPORT]: reports.map((bytes) => ({ b64: bytes.toString('base64') })),
}

/** Runs in the page after the fake bridge: version history on top of it, seeded with `seed`. */
function fakeHistory(seed) {
  const enc = new TextEncoder()
  const store = new Map()
  const now = Date.now()
  for (const [path, list] of Object.entries(seed)) {
    store.set(
      path,
      list.map((v, i) => ({ version: { id: `${path}#${i}`, hash: String(i), time: now - (list.length - i) * 3_600_000, size: 1, source: i ? 'save' : 'original', label: v.label }, bytes: v.text ? enc.encode(v.text) : v.b64 ? Uint8Array.from(atob(v.b64), (ch) => ch.charCodeAt(0)) : null })).reverse(),
    )
  }
  window.__history = { store, labels: [], reads: 0, wait: 0 }
  const inner = window.__TAURI_INTERNALS__.invoke
  window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
    if (cmd === 'write_file' && opts?.headers?.['x-history']) {
      const path = decodeURIComponent(opts.headers['x-path'])
      const list = store.get(path) ?? []
      const label = opts.headers['x-history-label'] && decodeURIComponent(opts.headers['x-history-label'])
      list.unshift({ version: { id: `${path}#${Date.now()}-${list.length}`, hash: '', time: Date.now(), size: args.length, source: 'save', label }, bytes: new Uint8Array(args) })
      store.set(path, list)
    }
    const list = store.get(args?.path) ?? []
    const hit = () => list.find((v) => v.version.id === args.id)
    switch (cmd) {
      case 'history_list':
        return list.map((v) => ({ ...v.version }))
      case 'history_read':
        window.__history.reads++
        if (window.__history.wait) await new Promise((done) => setTimeout(done, window.__history.wait))
        if (hit().bytes) return hit().bytes.slice().buffer
        return (await fetch(window.__fake.fsUrl(args.path))).arrayBuffer()
      case 'history_label':
        window.__history.labels.push(args.label)
        hit().version.label = args.label || undefined
        return null
      case 'history_delete':
        store.set(args.path, list.filter((v) => v.version.id !== args.id))
        return null
    }
    return inner(cmd, args, opts)
  }
}

/** Whether `ok` comes true within 5 seconds. */
async function within(ok) {
  for (let i = 0; i < 50 && !ok(); i++) await new Promise((done) => setTimeout(done, 100))
  return ok()
}

const { browser, page, logs } = await launch({ init: `(${fakeHistory})(${JSON.stringify(seed)})` })

const dialog = page.getByRole('dialog', { name: /^Version history of/ })
const slider = dialog.getByRole('slider')
const pageText = () => dialog.locator('.vh-page').textContent()
/** The version on screen once it's drawn: the canvas stops saying it's loading. */
const settled = () => page.waitForFunction(() => { const c = document.querySelector('.vh-canvas'); return c && !c.hasAttribute('data-loading') })
const versionCount = (path) => page.evaluate((path) => window.__history.store.get(path)?.length ?? 0, path)

async function openHistory(name) {
  await page.locator('.tab', { hasText: name }).first().click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Version history…' }).click()
  await dialog.waitFor()
}

try {
  await start(page)
  await open(page, NOTES)
  await page.locator('.tab', { hasText: 'Notes' }).waitFor()
  await openHistory('Notes')

  // It opens on the latest version, shown as the file is: no comparison, nothing marked.
  await settled()
  assert.equal(await pageText(), drafts[2])
  // Only Word versions can be searched.
  assert.equal(await dialog.getByRole('textbox').count(), 0)

  // ← steps back one version: the named one, from before the snacks.
  await page.keyboard.press('ArrowLeft')
  await page.waitForFunction(() => !document.querySelector('.vh-page')?.textContent.includes('snacks'))
  assert.equal(await pageText(), drafts[1])

  // Dragging along the track scrubs to the newest.
  const box = await slider.boundingBox()
  await page.mouse.move(box.x + 4, box.y + 10)
  await page.mouse.down()
  await page.mouse.move(box.x + box.width / 2, box.y + 10, { steps: 5 })
  assert.equal(await slider.getAttribute('aria-valuenow'), '2')
  await page.mouse.move(box.x + box.width - 2, box.y + 10, { steps: 5 })
  await page.mouse.up()
  assert.equal(await slider.getAttribute('aria-valuenow'), '3')
  await page.waitForFunction(() => /snacks/.test(document.querySelector('.vh-page')?.textContent ?? ''))

  await page.keyboard.press('Home')
  await settled()

  // Restore asks first. While it asks, the arrow keys don't move the timeline.
  await dialog.getByRole('button', { name: 'Restore' }).click()
  const ask = page.getByRole('dialog', { name: /Restore this version/ })
  await ask.waitFor()
  await page.keyboard.press('ArrowRight')
  assert.equal(await slider.getAttribute('aria-valuenow'), '1')
  await ask.getByRole('button', { name: 'Restore' }).click()
  // The restored copy is the newest version, and the timeline moves to it.
  await page.waitForFunction(() => document.querySelector('[role=slider]')?.getAttribute('aria-valuemax') === '4')
  await page.waitForFunction(() => document.querySelector('[role=slider]')?.getAttribute('aria-valuenow') === '4')
  const saved = await page.evaluate((p) => new TextDecoder().decode(window.__fake.files.get(p)), NOTES)
  assert.equal(saved, drafts[0])

  // Delete from the ⋯ menu.
  await dialog.getByRole('button', { name: 'More' }).click()
  await page.getByRole('menuitem', { name: 'Delete version' }).click()
  await page.getByRole('alertdialog', { name: 'Delete this version?' }).getByRole('button', { name: 'Delete' }).click()
  await page.waitForFunction(() => document.querySelector('[role=slider]')?.getAttribute('aria-valuemax') === '3')
  assert.equal(await versionCount(NOTES), 3)

  // Escape closes it.
  await page.keyboard.press('Escape')
  await dialog.waitFor({ state: 'detached' })

  // Unsaved changes: Save version saves them as a new version, which then shows.
  await page.locator('.cm-content').first().click()
  await page.keyboard.press('Control+End')
  await page.keyboard.type('\nOne more line.')
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.title.startsWith('Notes'))?.dirty)
  await openHistory('Notes')
  await dialog.getByRole('button', { name: 'Save version' }).click()
  await page.waitForFunction(() => document.querySelector('[role=slider]')?.getAttribute('aria-valuemax') === '4')
  await dialog.getByRole('button', { name: 'Save version' }).waitFor({ state: 'detached' })
  await page.waitForFunction(() => document.querySelector('.vh-page')?.textContent.includes('One more line.'))
  await page.keyboard.press('Escape')
  await dialog.waitFor({ state: 'detached' })

  // Searching a Word document's versions marks those with the text and goes to the newest of them.
  await open(page, REPORT)
  await page.locator('.tab', { hasText: 'Report' }).waitFor()
  await openHistory('Report')
  await settled()
  const find = dialog.getByRole('textbox', { name: 'Find text in versions' })
  const note = dialog.getByRole('status')
  const at = () => slider.getAttribute('aria-valuenow')
  const marked = () => dialog.locator('.vh-tick').evaluateAll((ticks) => ticks.flatMap((t, i) => (t.hasAttribute('data-found') ? [i + 1] : [])))
  const says = (text) => note.filter({ hasText: text }).waitFor()
  await find.fill('the BUDGET is')
  await says('In 3 versions. 1 couldn’t be read.')
  assert.deepEqual(await marked(), [2, 3, 4])
  assert.equal(await at(), '4')
  await settled()
  assert.match(await dialog.locator('.vp-stack').textContent(), /Budget/)

  // A version that's named or deleted keeps the marks, and the search doesn't move the timeline again.
  await slider.focus()
  await page.keyboard.press('ArrowLeft')
  await dialog.getByRole('button', { name: 'More' }).click()
  await page.getByRole('menuitem', { name: 'Delete version' }).click()
  await page.getByRole('alertdialog', { name: 'Delete this version?' }).getByRole('button', { name: 'Delete' }).click()
  await says('In 2 versions. 1 couldn’t be read.')
  assert.deepEqual(await marked(), [2, 3])

  // Nothing has it, and then there's nothing to look for.
  await find.fill('no such words')
  await says('Not in any version. 1 couldn’t be read.')
  assert.deepEqual(await marked(), [])
  // In the smallest window too, the note fits.
  await page.setViewportSize({ width: 480, height: 360 })
  const [needs, has] = await dialog.locator('.vh-head').evaluate((el) => [el.scrollWidth, el.clientWidth])
  assert.ok(needs <= has, `the header is ${needs - has} px too wide`)
  await page.setViewportSize({ width: 1400, height: 900 })
  await find.fill('')
  await page.waitForFunction(() => document.querySelector('.vh-found').textContent === '')

  // The same text again is a new search.
  await find.fill('budget')
  await says('In 2 versions')
  assert.equal(await at(), '3')
  await slider.focus()
  await page.keyboard.press('Home')
  assert.equal(await at(), '1')
  await find.fill('')
  await find.fill('budget')
  await page.waitForFunction(() => document.querySelector('[role=slider]').getAttribute('aria-valuenow') === '3')
  await says('In 2 versions')
  await find.fill('')
  await slider.focus()
  await page.keyboard.press('End')

  // Other text stops the search for the last, results show as they come, and picking a version
  // meanwhile keeps the timeline there.
  await page.evaluate(() => (window.__history.wait = 150))
  await find.fill('budget')
  await says('Searching…')
  await slider.focus()
  await page.keyboard.press('End')
  assert.equal(await at(), '6')
  await page.waitForFunction(() => document.querySelectorAll('.vh-tick[data-found]').length === 1)
  assert.equal(await note.textContent(), 'Searching…')
  await says('In 2 versions. 1 couldn’t be read.')
  assert.equal(await at(), '6')

  // So does opening a version's menu, whose commands are for that version.
  await find.fill('')
  await find.fill('budget')
  await dialog.getByRole('button', { name: 'More' }).click()
  await says('In 2 versions. 1 couldn’t be read.')
  assert.equal(await at(), '6')
  await page.keyboard.press('Escape')
  await page.getByRole('menu').waitFor({ state: 'detached' })

  const reads = () => page.evaluate(() => window.__history.reads)
  const before = await reads()
  await find.fill('draft')
  await page.waitForFunction((n) => window.__history.reads > n, before)
  await find.fill('report')
  await says('In 5 versions. 1 couldn’t be read.')
  assert.ok((await reads()) - before <= 8, `${(await reads()) - before} reads: the first search went on`)

  // Closing stops it too, and its worker.
  await find.fill('draft')
  const started = await reads()
  await page.waitForFunction((n) => window.__history.reads > n + 1, started)
  await dialog.getByRole('button', { name: 'Close (Esc)' }).click()
  await dialog.waitFor({ state: 'detached' })
  const stopped = await reads()
  await page.waitForTimeout(500)
  assert.ok((await reads()) <= stopped + 1, 'the search went on after closing')
  // (Between two versions, the worker goes by itself a second later.)
  const ended = await within(() => !page.workers().some((w) => /versionWorker/.test(w.url())))
  assert.ok(ended, 'the worker is still there')

} finally {
  await done(browser, logs)
}
