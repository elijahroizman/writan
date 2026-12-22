// Regression test for zero-stutter op-log delta crash recovery across Word, Slides, and Sheets:
// verifies 0 editor.getBytes() calls on disk-backed edits, WAL delta persistence across crash
// reloads (including undo and crash-after-crash), and clean WAL deletion on save/discard.
import assert from 'node:assert/strict'
import { copyFileSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, done, giveName, TMP } from './harness.mjs'

const DOCX = resolve(import.meta.dirname, '../../../scripts/tour/Library Update.docx')
const PPTX = resolve(import.meta.dirname, '../../../scripts/tour/Spring Launch.pptx')
const XLSX = resolve(import.meta.dirname, '../samples/S1-xlsx-html-cells.xlsx')
const STYLED_XLSX = resolve(import.meta.dirname, '../samples/S2-xlsx-css-font-names.xlsx')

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

  // ── 1b. Styled spreadsheet cell edit + dirty duplicate recovery
  await open(page, STYLED_XLSX)
  await page.waitForFunction(() => window.__sheets, null, { timeout: 20_000 })
  await page.waitForTimeout(150)
  await instrumentGetBytes()
  await page.evaluate(() => {
    window.__sheets.run({ cmd: 'input', sheet: 0, row: 0, col: 0, text: 'STYLED_CELL_UPDATED' })
  })
  await waitForIdb((s) => s.docs.length === 1 && s.ops.length === 1, 'styled sheet WAL op 1')
  assert.equal(await page.evaluate(() => window.__getBytesCount), 0, 'styled sheet edit should use WAL delta')

  // Duplicate the dirty tab, make a second edit in the duplicate, and verify both edits survive reload.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().duplicateTab())
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.length === 2, null, { timeout: 10_000 })
  await page.waitForTimeout(200)
  await page.evaluate(() => {
    window.__sheets.run({ cmd: 'input', sheet: 0, row: 1, col: 0, text: 'DUP_SECOND_EDIT' })
  })
  await waitForIdb((s) => s.docs.length === 2, 'dirty duplicate snapshot stored')

  await page.reload()
  await page.waitForFunction(() => window.__sheets, null, { timeout: 20_000 })
  await page.waitForTimeout(400)
  const dupAfterReload = await page.evaluate(() => {
    const e = window.__sheets
    return { a1: JSON.parse(e.doc.cell(0, 0, 0)), a2: JSON.parse(e.doc.cell(0, 1, 0)) }
  })
  assert.ok(JSON.stringify(dupAfterReload.a1).includes('STYLED_CELL_UPDATED'), `dirty duplicate must keep inherited styled edit, got ${JSON.stringify(dupAfterReload.a1)}`)
  assert.ok(JSON.stringify(dupAfterReload.a2).includes('DUP_SECOND_EDIT'), `dirty duplicate must keep post-dup edit, got ${JSON.stringify(dupAfterReload.a2)}`)

  // Switch to the original styled sheet tab and verify its WAL-replayed styled cell edit survived too.
  await page.evaluate(() => {
    const ws = window.__workspace.useWorkspace.getState()
    const other = ws.tabs.find((t) => t.id !== ws.activeId)
    if (other) ws.activate(other.id)
  })
  await page.waitForTimeout(400)
  const origStyledAfterReload = await page.evaluate(() => JSON.parse(window.__sheets.doc.cell(0, 0, 0)))
  assert.ok(JSON.stringify(origStyledAfterReload).includes('STYLED_CELL_UPDATED'), `styled sheet WAL replay must keep A1 edit, got ${JSON.stringify(origStyledAfterReload)}`)

  // Clean up both tabs cleanly (clear recovered flag so closeTab skips the save prompt)
  await page.evaluate(async () => {
    window.__workspace.useWorkspace.setState((s) => ({
      tabs: s.tabs.map((x) => ({ ...x, dirty: false, recovered: false })),
    }))
    const ws = window.__workspace.useWorkspace.getState()
    for (const t of [...ws.tabs]) await ws.closeTab(t.id)
  })
  await waitForIdb((s) => s.docs.length === 0 && s.ops.length === 0, 'cleanup clears styled sheet tabs')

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

  // ── 2b. Word: typing in a paragraph after commenting on it. The saved copy has the comment's
  // markers and the open document doesn't, so that typing takes a new copy; typing elsewhere is kept as before.
  // On a file of its own: a reload forgets what was saved over the other.
  const COMMENTED = join(TMP, 'recovery-commented.docx')
  copyFileSync(DOCX, COMMENTED)
  await open(page, COMMENTED)
  await page.waitForFunction(() => window.__docxEditor, null, { timeout: 20_000 })
  // The file has a comment of its own.
  await page.locator('.comment-text').waitFor()
  const [commented, other] = await page.evaluate(() => {
    const e = window.__docxEditor
    const [a, b] = JSON.parse(e.doc.paragraphs()).filter((p) => p.path.length === 1 && p.text.trim().length > 20)
    e.run({ cmd: 'select', anchor: [a.path, 0], focus: [a.path, 5] })
    return [a.path, b.path]
  })
  await page.getByRole('button', { name: /Add comment/ }).click()
  await page.getByPlaceholder('Add a comment').fill('Kept?')
  await page.getByRole('button', { name: 'Comment', exact: true }).click()
  await giveName(page, 'Ada')
  await waitForIdb((s) => s.docs.length === 1, 'the copy with the comment')
  const typeIn = (path, text) =>
    page.evaluate(
      ([path, text]) => {
        window.__docxEditor.run({ cmd: 'select', anchor: [path, 8], focus: [path, 8] })
        window.__docxEditor.run({ cmd: 'insertText', text })
      },
      [path, text],
    )
  const before = await readIdb()
  await typeIn(commented, 'IN_COMMENTED')
  await waitForIdb((s) => s.docs[0]?.byteLength !== before.docs[0].byteLength || s.ops.length > 0, 'typing in the commented paragraph')
  await instrumentGetBytes()
  await typeIn(other, 'IN_OTHER')
  await waitForIdb((s) => s.ops.length >= 1, 'typing in another')
  assert.equal(await page.evaluate(() => window.__getBytesCount), 0, 'typing in an uncommented paragraph should write no full copy')
  // A copy that fails has already let go of the edits it was for: nothing goes on the older one after it.
  await page.evaluate(() => {
    const ed = window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId)
    const { getBytes } = ed
    ed.getBytes = async () => {
      ed.getBytes = getBytes
      window.__copyFailed = true
      throw new Error('out of memory')
    }
  })
  await typeIn(commented, 'IN_FAILED')
  await page.waitForFunction(() => window.__copyFailed)
  await typeIn(other, 'AFTER_FAILED')
  await page.waitForTimeout(3000)
  await page.reload()
  await page.waitForFunction(() => window.__docxEditor && document.querySelector('.comment-text'), null, { timeout: 20_000 })
  await page.waitForTimeout(400)
  const recovered = await page.evaluate(() => JSON.parse(window.__docxEditor.doc.paragraphs()).map((p) => p.text).join('\n'))
  assert.ok(recovered.includes('IN_COMMENTED'), 'typing in a commented paragraph should survive a crash')
  assert.ok(recovered.includes('IN_OTHER'), 'and what was typed after it')
  assert.ok(recovered.includes('IN_FAILED'), 'an edit whose copy failed should survive a crash')
  assert.ok(recovered.includes('AFTER_FAILED'), 'and what was typed after it')
  assert.equal(await page.locator('.comment-text').first().textContent(), 'Kept?')
  await page.evaluate(() => window.__workspace.useWorkspace.getState().save())
  await waitForIdb((s) => s.docs.length === 0 && s.ops.length === 0, 'commented word save clears docs and WAL')

  // A new comment, whose markers only the copies have. Its text is cut, and pasted elsewhere while the copy is written. Its marker has to be where recovery
  // was told: the paste is kept as an edit to a paragraph without one.
  await page.evaluate(() => {
    const e = window.__docxEditor
    const at = JSON.parse(e.doc.paragraphs())[1].text.indexOf('board')
    e.run({ cmd: 'select', anchor: [[1], at], focus: [[1], at + 5] })
  })
  await page.getByRole('button', { name: /Add comment/ }).click()
  await page.getByPlaceholder('Add a comment').fill('Moved?')
  await page.getByRole('button', { name: 'Comment', exact: true }).click()
  await page.locator('.comment-text', { hasText: 'Moved?' }).waitFor()
  const markedIn = async (bytes) => {
    const xml = await (await JSZip.loadAsync(Uint8Array.from(bytes))).file('word/document.xml').async('string')
    const comments = await (await JSZip.loadAsync(Uint8Array.from(bytes))).file('word/comments.xml').async('string')
    const id = /w:id="(\d+)"/.exec(comments.slice(comments.lastIndexOf('<w:comment ', comments.indexOf('Moved?'))))[1]
    const p = xml.split('</w:p>').find((p) => p.includes(`<w:commentReference w:id="${id}"`))
    return p.replace(/<[^>]*>/g, '').trim()
  }
  const moved = await page.evaluate(async () => {
    const e = window.__docxEditor
    const ed = window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId)
    const at = JSON.parse(e.doc.paragraphs())[1].text.indexOf('board')
    e.run({ cmd: 'select', anchor: [[1], at], focus: [[1], at + 5] })
    const { text, json } = e.run({ cmd: 'cut' })
    ed.resetRecoveryJournal()
    const bytes = ed.getBytes()
    e.run({ cmd: 'select', anchor: [[4], 0], focus: [[4], 0] })
    e.run({ cmd: 'paste', text, json })
    const texts = JSON.parse(e.doc.paragraphs()).map((p) => p.text)
    return { bytes: [...(await bytes)], delta: ed.takeRecoveryDelta(), was: texts[1], pasted: texts[4] }
  })
  assert.ok(moved.delta, 'a paste into an unmarked paragraph is a delta')
  assert.equal(moved.pasted, 'boardWhat changed')
  assert.equal(await markedIn(moved.bytes), moved.was, 'the marker is where recovery was told, not where the text went since')

  // Its paragraph is deleted: its marker goes in the nearest one, and only edits there need a copy.
  const gone = await page.evaluate(async () => {
    const e = window.__docxEditor
    const ed = window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId)
    // The comment has followed its text there: a copy starts with that.
    ed.resetRecoveryJournal()
    e.run({ cmd: 'deleteBlocks', container: [], from: 4, to: 4 })
    const delta = (block) => {
      ed.resetRecoveryJournal()
      e.run({ cmd: 'select', anchor: [[block], 0], focus: [[block], 0] })
      e.run({ cmd: 'insertText', text: 'z' })
      return ed.takeRecoveryDelta() !== null
    }
    const texts = JSON.parse(e.doc.paragraphs()).map((p) => p.text)
    const bytes = [...(await ed.getBytes())]
    return { bytes, texts, deltas: texts.slice(0, 6).map((_, i) => delta(i)) }
  })
  const near = await markedIn(gone.bytes)
  assert.equal(near, gone.texts[4])
  // The first and fourth have the file's own comments.
  assert.deepEqual(gone.deltas, [false, true, true, false, false, true], 'only paragraphs with markers need a copy')
  await page.evaluate(() => window.__workspace.useWorkspace.setState((s) => ({ tabs: s.tabs.map((x) => ({ ...x, dirty: false })) })))
  await page.evaluate(() => window.__workspace.useWorkspace.getState().closeTab())

  // ── 2c. Word: typing in a footnote whose comment was answered while shared, or had its answer deleted in a document
  // that never was. Either way the copy's footnote has other markers than the open one, so the typing takes a new copy.
  const W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main'
  const RELS = 'http://schemas.openxmlformats.org/package/2006/relationships'
  const OFFICE = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
  const TYPE = 'application/vnd.openxmlformats-officedocument.wordprocessingml'
  const marks = (m) => ['0', '1'].map((id) => `<w:${m} w:id="${id}"/>`)
  const noted = new JSZip()
  noted.file(
    '[Content_Types].xml',
    `<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="${TYPE}.document.main+xml"/>${['footnotes', 'comments', 'commentsExtended'].map((p) => `<Override PartName="/word/${p}.xml" ContentType="${TYPE}.${p}+xml"/>`).join('')}</Types>`,
  )
  noted.file('_rels/.rels', `<Relationships xmlns="${RELS}"><Relationship Id="r1" Type="${OFFICE}/officeDocument" Target="word/document.xml"/></Relationships>`)
  noted.file(
    'word/_rels/document.xml.rels',
    `<Relationships xmlns="${RELS}"><Relationship Id="r1" Type="${OFFICE}/footnotes" Target="footnotes.xml"/><Relationship Id="r2" Type="${OFFICE}/comments" Target="comments.xml"/><Relationship Id="r3" Type="http://schemas.microsoft.com/office/2011/relationships/commentsExtended" Target="commentsExtended.xml"/></Relationships>`,
  )
  noted.file('word/document.xml', `<w:document xmlns:w="${W}"><w:body><w:p><w:r><w:t>Body</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r></w:p><w:sectPr/></w:body></w:document>`)
  noted.file(
    'word/footnotes.xml',
    `<w:footnotes xmlns:w="${W}"><w:footnote w:id="2"><w:p><w:r><w:t>Before </w:t></w:r>${marks('commentRangeStart').join('')}<w:r><w:t>noted</w:t></w:r>${marks('commentRangeEnd').join('')}${marks('commentReference').map((m) => `<w:r>${m}</w:r>`).join('')}</w:p></w:footnote></w:footnotes>`,
  )
  const PARA = 'xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"'
  noted.file('word/comments.xml', `<w:comments xmlns:w="${W}" ${PARA}>${['Asked', 'Answered'].map((t, i) => `<w:comment w:id="${i}" w:author="Wes"><w:p w14:paraId="0000001${i}"><w:r><w:t>${t}</w:t></w:r></w:p></w:comment>`).join('')}</w:comments>`)
  noted.file(
    'word/commentsExtended.xml',
    '<w15:commentsEx xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml"><w15:commentEx w15:paraId="00000010" w15:done="0"/><w15:commentEx w15:paraId="00000011" w15:paraIdParent="00000010" w15:done="0"/></w15:commentsEx>',
  )
  const notedBytes = await noted.generateAsync({ type: 'nodebuffer' })
  for (const how of ['shared', 'alone']) {
    const path = join(TMP, `recovery-footnote-${how}.docx`)
    writeFileSync(path, notedBytes)
    await open(page, path)
    const card = page.locator('.view[data-active="true"] .comment')
    await card.locator('.comment-text', { hasText: 'Asked' }).click()
    if (how === 'shared') {
      await page.evaluate(() => window.__docxEditor.doc.collabStart('test'))
      await card.getByPlaceholder('Reply').fill('Once more')
      await card.getByRole('button', { name: 'Reply', exact: true }).click()
      await card.locator('.comment-text', { hasText: 'Once more' }).waitFor()
      await page.evaluate(() => window.__docxEditor.doc.collabStop())
    } else {
      await card.getByRole('button', { name: 'Delete reply' }).click()
    }
    const copy = await waitForIdb((s) => s.docs.length === 1, `${how}: the copy with the comment changed`)
    const typed = await page.evaluate(() => {
      const e = window.__docxEditor
      let y = 0
      while (y < 2000 && e.doc.noteAt(0, 300, y) === undefined) y += 4
      const there = e.run({ cmd: 'editNote', page: 0, x: 300, y: y + 4 })
      e.run({ cmd: 'insertText', text: 'IN_NOTE' })
      return there
    })
    assert.ok(typed, `${how}: the caret is in the footnote`)
    await waitForIdb((s) => s.docs[0]?.byteLength !== copy.docs[0].byteLength || s.ops.length > 0, `${how}: typing in the footnote`)
    await page.reload()
    await page.waitForFunction(() => window.__docxEditor && document.querySelector('.comment-text'), null, { timeout: 20_000 })
    await page.waitForTimeout(400)
    const back = await JSZip.loadAsync(
      Uint8Array.from(await page.evaluate(async () => [...(await window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId).getBytes())])),
    )
    assert.ok((await back.file('word/footnotes.xml').async('string')).includes('IN_NOTE'), `${how}: typing in a footnote with a comment should survive a crash`)
    const said = (await page.locator('.comment-text').allTextContents()).join()
    assert.equal(said, how === 'shared' ? 'Asked,Answered,Once more' : 'Asked')
    await page.evaluate(async () => {
      const ws = window.__workspace.useWorkspace
      ws.setState((s) => ({ tabs: s.tabs.map((x) => ({ ...x, dirty: false, recovered: false })) }))
      await ws.getState().closeTab()
    })
    await waitForIdb((s) => s.docs.length === 0 && s.ops.length === 0, `${how}: closing clears docs and WAL`)
  }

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
