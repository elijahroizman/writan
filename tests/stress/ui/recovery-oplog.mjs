// Regression test for zero-stutter op-log delta crash recovery across Word, Slides, and Sheets:
// verifies 0 editor.getBytes() calls on disk-backed edits, WAL delta persistence across crash
// reloads (including undo and crash-after-crash), and clean WAL deletion on save/discard.
import assert from 'node:assert/strict'
import { resolve } from 'node:path'
import { launch, start, open, done } from './harness.mjs'

const DOCX = resolve(import.meta.dirname, '../../../scripts/tour/Library Update.docx')
const PPTX = resolve(import.meta.dirname, '../../../scripts/tour/Spring Launch.pptx')
const XLSX = resolve(import.meta.dirname, '../samples/S1-xlsx-html-cells.xlsx')

const { browser, page, logs } = await launch({
  init: () => {
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } }))
  },
})

const readIdb = () =>
  page.evaluate(async () => {
    const readAll = (name, store) =>
      new Promise((resolve) => {
        const req = indexedDB.open(name, 1)
        req.onupgradeneeded = () => {
          const db = req.result
          if (!db.objectStoreNames.contains(store)) {
            if (store === 'ops') {
              const s = db.createObjectStore(store, { keyPath: ['docId', 'seq'] })
              s.createIndex('byDoc', 'docId', { unique: false })
            } else {
              db.createObjectStore(store, { keyPath: 'id' })
            }
          }
        }
        req.onerror = () => resolve([])
        req.onsuccess = () => {
          const db = req.result
          if (!db.objectStoreNames.contains(store)) {
            db.close()
            return resolve([])
          }
          const get = db.transaction(store, 'readonly').objectStore(store).getAll()
          get.onsuccess = () => {
            resolve(get.result)
            db.close()
          }
          get.onerror = () => {
            resolve([])
            db.close()
          }
        }
      })
    const docs = await readAll('writan-recovery', 'docs')
    const ops = await readAll('writan-recovery-wal', 'ops')
    return {
      docs: docs.map((d) => ({ id: d.id, kind: d.kind, path: d.path, byteLength: d.bytes?.byteLength ?? 0 })),
      ops: ops.map((o) => ({ docId: o.docId, seq: o.seq, length: o.op?.length ?? 0 })),
    }
  })

const waitForIdb = async (pred, label) => {
  const deadline = Date.now() + 12_000
  let snap = null
  while (Date.now() < deadline) {
    snap = await readIdb()
    if (pred(snap)) return snap
    await page.waitForTimeout(150)
  }
  assert.fail(`Timed out waiting for ${label}; last state: ${JSON.stringify(snap)}`)
}

const instrumentGetBytes = () =>
  page.evaluate(() => {
    window.__getBytesCount = 0
    const ws = window.__workspace
    const id = ws.useWorkspace.getState().activeId
    const ed = ws.getEditor(id)
    assert: if (ed && !ed.__oplogSpy) {
      const orig = ed.getBytes.bind(ed)
      ed.getBytes = async () => {
        window.__getBytesCount++
        return orig()
      }
      ed.__oplogSpy = true
    }
  })

try {
  await start(page)

  // ── 1. Sheets: multiple edits + undo via op-log WAL, 0 getBytes calls, crash + crash-after-crash
  await open(page, XLSX)
  await page.waitForFunction(() => window.__sheets, null, { timeout: 20_000 })
  await page.waitForTimeout(150)
  await instrumentGetBytes()

  await page.evaluate(() => {
    const e = window.__sheets
    e.run({ cmd: 'input', sheet: 0, row: 4, col: 0, text: 'WAL_SHEET_ONE' })
  })
  await waitForIdb((s) => s.docs.length === 1 && s.ops.length === 1, 'sheets WAL op 1')

  await page.evaluate(() => {
    const e = window.__sheets
    e.run({ cmd: 'input', sheet: 0, row: 5, col: 0, text: 'WAL_SHEET_TWO' })
  })
  await waitForIdb((s) => s.docs.length === 1 && s.ops.length === 2, 'sheets WAL op 2')

  await page.evaluate(() => {
    const e = window.__sheets
    e.run({ cmd: 'input', sheet: 0, row: 6, col: 0, text: 'WAL_UNDONE' })
    e.run({ cmd: 'undo' })
  })
  await waitForIdb((s) => s.docs.length === 1 && s.ops.length === 3, 'sheets WAL op 3 (undo)')

  const sheetGetBytes = await page.evaluate(() => window.__getBytesCount)
  assert.equal(sheetGetBytes, 0, 'disk-backed Sheets edits should write 0 full getBytes snapshots')

  // Simulate crash reload #1
  await page.reload()
  await page.waitForFunction(() => window.__sheets, null, { timeout: 20_000 })
  await page.waitForTimeout(400)

  const sheetAfterCrash1 = await page.evaluate(() => {
    const e = window.__sheets
    const ws = window.__workspace.useWorkspace.getState()
    const tab = ws.tabs.find((t) => t.kind === 'xlsx')
    const cell = (r, c) => JSON.parse(e.doc.cell(0, r, c))
    return {
      dirty: !!tab?.dirty,
      c4: cell(4, 0),
      c5: cell(5, 0),
      c6: cell(6, 0),
    }
  })
  assert.equal(sheetAfterCrash1.dirty, true, 'recovered sheet should be dirty')
  assert.ok(JSON.stringify(sheetAfterCrash1.c4).includes('WAL_SHEET_ONE'), `expected WAL_SHEET_ONE, got ${JSON.stringify(sheetAfterCrash1.c4)}`)
  assert.ok(JSON.stringify(sheetAfterCrash1.c5).includes('WAL_SHEET_TWO'), `expected WAL_SHEET_TWO, got ${JSON.stringify(sheetAfterCrash1.c5)}`)
  assert.ok(!JSON.stringify(sheetAfterCrash1.c6).includes('WAL_UNDONE'), `undone cell should stay cleared, got ${JSON.stringify(sheetAfterCrash1.c6)}`)

  // Make a post-recovery edit -> crash reload #2
  await instrumentGetBytes()
  await page.evaluate(() => {
    window.__sheets.run({ cmd: 'input', sheet: 0, row: 7, col: 0, text: 'WAL_AFTER_CRASH' })
  })
  await waitForIdb((s) => s.docs.length === 1 && s.ops.length >= 4, 'sheets post-recovery WAL op')
  assert.equal(await page.evaluate(() => window.__getBytesCount), 0, 'post-recovery edit should still use WAL delta')

  await page.reload()
  await page.waitForFunction(() => window.__sheets, null, { timeout: 20_000 })
  await page.waitForTimeout(400)
  const sheetAfterCrash2 = await page.evaluate(() => {
    const e = window.__sheets
    return { c4: JSON.parse(e.doc.cell(0, 4, 0)), c7: JSON.parse(e.doc.cell(0, 7, 0)) }
  })
  assert.ok(JSON.stringify(sheetAfterCrash2.c4).includes('WAL_SHEET_ONE'), 'first-crash edit should survive second crash')
  assert.ok(JSON.stringify(sheetAfterCrash2.c7).includes('WAL_AFTER_CRASH'), 'post-recovery edit should survive second crash')

  // Save clears both docs and ops
  await page.evaluate(() => window.__workspace.useWorkspace.getState().save())
  await waitForIdb((s) => s.docs.length === 0 && s.ops.length === 0, 'save clears docs and WAL ops')
  await page.evaluate(() => window.__workspace.useWorkspace.getState().closeTab())

  // ── 2. Word: edits via op-log WAL, 0 getBytes calls, survives crash reload
  await open(page, DOCX)
  await page.waitForFunction(() => window.__docxEditor, null, { timeout: 20_000 })
  await page.waitForTimeout(200)
  await instrumentGetBytes()

  await page.evaluate(() => window.__docxEditor.run({ cmd: 'insertText', text: 'WAL_WORD_ALPHA ' }))
  await waitForIdb((s) => s.docs.length === 1 && s.ops.length === 1, 'word WAL op 1')
  await page.evaluate(() => window.__docxEditor.run({ cmd: 'insertText', text: 'WAL_WORD_BETA ' }))
  await waitForIdb((s) => s.docs.length === 1 && s.ops.length === 2, 'word WAL op 2')
  assert.equal(await page.evaluate(() => window.__getBytesCount), 0, 'disk-backed Word edits should write 0 full getBytes snapshots')

  await page.reload()
  await page.waitForFunction(() => window.__docxEditor, null, { timeout: 20_000 })
  await page.waitForTimeout(400)
  const wordText = await page.evaluate(() => document.querySelector('.view[data-active="true"]')?.textContent ?? '')
  assert.ok(wordText.includes('WAL_WORD_ALPHA') && wordText.includes('WAL_WORD_BETA'), 'Word WAL edits should survive crash reload')
  await page.evaluate(() => window.__workspace.useWorkspace.getState().save())
  await waitForIdb((s) => s.docs.length === 0 && s.ops.length === 0, 'word save clears docs and WAL')
  await page.evaluate(() => window.__workspace.useWorkspace.getState().closeTab())

  // ── 3. Slides: shape move via op-log WAL, 0 getBytes calls, survives crash reload
  await open(page, PPTX)
  await page.waitForFunction(() => window.__slides, null, { timeout: 20_000 })
  await page.waitForTimeout(200)
  await instrumentGetBytes()

  const beforeX = await page.evaluate(() => {
    const e = window.__slides
    const el = e.elements[0]
    const x0 = el.x
    e.run({ cmd: 'moveFrames', ids: [Number(el.id)], dx: 40, dy: 0 })
    return x0
  })
  await waitForIdb((s) => s.docs.length === 1 && s.ops.length === 1, 'slides WAL op 1')
  assert.equal(await page.evaluate(() => window.__getBytesCount), 0, 'disk-backed Slides move should write 0 full getBytes snapshots')

  await page.reload()
  await page.waitForFunction(() => window.__slides, null, { timeout: 20_000 })
  await page.waitForTimeout(400)
  const afterX = await page.evaluate(() => window.__slides.elements[0].x)
  assert.ok(Math.abs(afterX - (beforeX + 40)) < 1, `expected Slides shape x=${beforeX + 40} after crash, got ${afterX}`)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().save())
  await waitForIdb((s) => s.docs.length === 0 && s.ops.length === 0, 'slides save clears docs and WAL')

  console.log('PASS: recovery-oplog')
} finally {
  await done(browser, logs)
}
