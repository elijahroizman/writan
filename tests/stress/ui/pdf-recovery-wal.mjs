// End-to-end crash recovery WAL test for PdfEditor:
// verifies getRevision, compact JSON WAL ops (0 PDFium `save` calls on highlight, ink, text,
// delete, form edits, page rotate/delete, undo/redo), crash reload #1 + #2 replay fidelity,
// full-snapshot fallback on insertPdfs, markSaved cleanup, undo-to-clean byte preservation
// (digital signatures), corrupted WAL resilience, and password-protected PDF replay.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { launch, start, open, done, TMP } from './harness.mjs'

const PASSWORD_PDF = resolve(import.meta.dirname, '../samples/S2-password.pdf')

/** Build a valid 3-page PDF with selectable text on page 1 and AcroForm text + checkbox fields on page 1. */
function buildTestFormPdf() {
  const objects = []
  const add = (body) => {
    objects.push(body)
    return objects.length
  }
  // 1: Catalog, 2: Pages, 3: Font
  add('') // 1 placeholder
  add('') // 2 placeholder
  const fontId = add('<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>')

  const makeStream = (content) => `<< /Length ${content.length} >>\nstream\n${content}\nendstream`
  const p1Content = add(makeStream('BT /F1 20 Tf 72 700 Td (Highlightable sample line for WAL recovery) Tj ET'))
  const p2Content = add(makeStream('BT /F1 20 Tf 72 700 Td (Second page content) Tj ET'))
  const p3Content = add(makeStream('BT /F1 20 Tf 72 700 Td (Third page to delete) Tj ET'))

  // Page 1 placeholder = 7, Page 2 = 8, Page 3 = 9
  const p1Id = add('')
  const p2Id = add(`<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 ${fontId} 0 R >> >> /Contents ${p2Content} 0 R >>`)
  const p3Id = add(`<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 ${fontId} 0 R >> >> /Contents ${p3Content} 0 R >>`)

  // Checkbox appearance streams
  const offAp = add(makeStream('0 0 18 18 re S'))
  const yesAp = add(makeStream('0 0 18 18 re S 3 3 m 15 15 l 15 3 m 3 15 l S'))

  // Form widgets on page 1 (without /NM so reload assigns fresh UUIDs — tests cross-session locator matching!)
  const textFieldId = add(
    `<< /Type /Annot /Subtype /Widget /FT /Tx /T (ApplicantName) /V () /DA (/F1 12 Tf 0 g) /Rect [72 600 320 626] /P ${p1Id} 0 R /F 4 >>`,
  )
  const checkFieldId = add(
    `<< /Type /Annot /Subtype /Widget /FT /Btn /T (AgreeTerms) /V /Off /AS /Off /AP << /N << /Yes ${yesAp} 0 R /Off ${offAp} 0 R >> >> /Rect [72 550 90 568] /P ${p1Id} 0 R /F 4 >>`,
  )

  objects[p1Id - 1] = `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 ${fontId} 0 R >> >> /Contents ${p1Content} 0 R /Annots [${textFieldId} 0 R ${checkFieldId} 0 R] >>`
  objects[1] = `<< /Type /Pages /Kids [${p1Id} 0 R ${p2Id} 0 R ${p3Id} 0 R] /Count 3 >>`
  objects[0] = `<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [${textFieldId} 0 R ${checkFieldId} 0 R] /NeedAppearances true /DR << /Font << /F1 ${fontId} 0 R >> >> >> >>`

  let out = '%PDF-1.7\n'
  const offsets = objects.map((body, idx) => {
    const pos = out.length
    out += `${idx + 1} 0 obj\n${body}\nendobj\n`
    return pos
  })
  const xref = out.length
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('')}`
  out += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return Buffer.from(out, 'latin1')
}

function buildOnePagePdf(label, squares = 0) {
  const s = `BT /F1 18 Tf 72 700 Td (${label}) Tj ET`
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R /Annots [${Array.from({ length: squares }, (_, i) => `${6 + i} 0 R`).join(' ')}] >>`,
    `<< /Length ${s.length} >>\nstream\n${s}\nendstream`,
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
    ...Array(squares).fill('<< /Type /Annot /Subtype /Square /Rect [100 500 200 600] /C [1 0 0] /Contents (square) /F 4 >>'),
  ]
  let out = '%PDF-1.7\n'
  const offsets = objects.map((body, idx) => {
    const pos = out.length
    out += `${idx + 1} 0 obj\n${body}\nendobj\n`
    return pos
  })
  const xref = out.length
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('')}`
  out += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return Buffer.from(out, 'latin1')
}

mkdirSync(TMP, { recursive: true })
const FORM_PDF = join(TMP, 'pdf-wal-form.pdf')
const CLEAN_PDF = join(TMP, 'pdf-wal-clean.pdf')
const EXTRA_PDF = join(TMP, 'pdf-wal-extra.pdf')
const formBytes = buildTestFormPdf()
const cleanBytes = buildOnePagePdf('Untouched digital signature bytes')
writeFileSync(FORM_PDF, formBytes)
writeFileSync(CLEAN_PDF, cleanBytes)
writeFileSync(EXTRA_PDF, buildOnePagePdf('Inserted external page'))

const { browser, page, logs } = await launch({
  init: () => {
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } }))
    const origInvoke = window.__TAURI_INTERNALS__?.invoke
    if (origInvoke) {
      window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
        if (cmd === 'plugin:dialog|open' && window.__fake?.picked) return window.__fake.picked
        return origInvoke(cmd, args, opts)
      }
    }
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
      docs: docs.map((d) => ({ id: d.id, kind: d.kind, path: d.path, walGen: d.walGen, byteLength: d.bytes?.byteLength ?? 0 })),
      ops: ops.map((o) => ({ docId: o.docId, seq: o.seq, gen: o.gen, op: o.op, length: o.op?.length ?? 0 })),
    }
  })

const waitForIdb = async (pred, label) => {
  const deadline = Date.now() + 15_000
  let snap = null
  while (Date.now() < deadline) {
    snap = await readIdb()
    if (pred(snap)) return snap
    await page.waitForTimeout(150)
  }
  assert.fail(`Timed out waiting for ${label}; last state: ${JSON.stringify(snap)}`)
}

const waitPdfReady = async () => {
  await page.waitForSelector('.view[data-active="true"] .page[data-page-number="1"][data-loaded="true"] canvas.page-base', { timeout: 25_000 })
  await page.evaluate(() => {
    const s = window.__workspace.useWorkspace.getState()
    if (!s.rightOpen.pdf) s.toggleRight('pdf')
  })
}

const instrumentPdfSaves = () =>
  page.evaluate(() => {
    window.__pdfSaveCalls = 0
    window.__pdfGetBytesCalls = 0
    for (const eng of window.__pdfEngines ?? []) {
      if (eng.__walSaveSpy) continue
      const origCall = eng.call.bind(eng)
      eng.call = (method, args, opts) => {
        if (method === 'save') window.__pdfSaveCalls++
        return origCall(method, args, opts)
      }
      eng.__walSaveSpy = true
    }
    const ws = window.__workspace
    const ed = ws.getEditor(ws.useWorkspace.getState().activeId)
    if (ed && !ed.__walGetBytesSpy) {
      const orig = ed.getBytes.bind(ed)
      ed.getBytes = async () => {
        window.__pdfGetBytesCalls++
        return orig()
      }
      ed.__walGetBytesSpy = true
    }
  })

const getRevision = () =>
  page.evaluate(() => {
    const ws = window.__workspace
    return ws.getEditor(ws.useWorkspace.getState().activeId)?.getRevision?.()
  })

const inspectActivePdf = () =>
  page.evaluate(async () => {
    const ws = window.__workspace
    const state = ws.useWorkspace.getState()
    const tab = state.tabs.find((t) => t.id === state.activeId)
    const ed = ws.getEditor(state.activeId)
    const bytes = await ed.getBytes()
    const text = new TextDecoder('latin1').decode(bytes)
    // Also read live annotations from PDFium on every page by saving or checking DOM/engine.
    const engines = [...(window.__pdfEngines ?? [])]
    const eng = engines[engines.length - 1]
    const pageEls = [...document.querySelectorAll('.view[data-active="true"] .page')]
    const pageCount = pageEls.length
    const p1Key = Number(pageEls[0]?.querySelector('.text-layer')?.getAttribute('data-key') ?? NaN)
    const annots = Number.isFinite(p1Key) && eng ? await eng.call('annotations', [p1Key]) : []
    // Each page's turn as the engine has it, in quarter turns: in a file packed into object
    // streams, as an encrypted one is when saved, /Rotate isn't in the bytes as text.
    const rotations = eng ? (await eng.call('rotate', [[], 0])).map((p) => p.rotation) : []
    return {
      rotations,
      dirty: !!tab?.dirty,
      pageCount,
      hasHighlight: annots.some((a) => a.type === 9) || /\/Subtype\s*\/Highlight\b/.test(text),
      hasInk: annots.some((a) => a.type === 15) || /\/Subtype\s*\/Ink\b/.test(text),
      freeTexts: annots.filter((a) => a.type === 3).map((a) => a.raw?.contents ?? ''),
      fields: annots.filter((a) => a.field).map((a) => ({ name: a.field.name, kind: a.field.kind, value: a.field.value, checked: a.field.checked })),
      pdfText: text,
      annotsCount: annots.length,
    }
  })

try {
  await start(page)

  // ── 1. Multi-op WAL editing with 0 PDFium `save` calls + crash reload #1 & #2
  await open(page, FORM_PDF)
  await waitPdfReady()
  await page.waitForSelector('.view[data-active="true"] .page[data-page-number="1"] .text-layer[data-ready]', { timeout: 15_000 })
  await page.waitForSelector('.view[data-active="true"] .form-field[aria-label="ApplicantName"]', { timeout: 15_000 })
  await instrumentPdfSaves()

  const rev0 = await getRevision()
  assert.equal(typeof rev0, 'number', 'PdfEditor must expose numeric getRevision()')

  // 1a. Highlight text on page 1 (select text via Find, then click Highlight)
  await page.keyboard.press('Control+f')
  const findInput = page.locator('.find-bar input').first()
  await findInput.waitFor({ state: 'visible' })
  await findInput.fill('Highlightable sample')
  await page.waitForSelector('.view[data-active="true"] .page[data-page-number="1"] .text-selected', { timeout: 10_000 })
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: 'Highlight', exact: true }).click()
  const snap1 = await waitForIdb((s) => s.docs.length === 1 && s.ops.length === 1, 'highlight WAL op 1')
  const rev1 = await getRevision()
  assert.ok(rev1 > rev0, `revision should increase after highlight (${rev0} -> ${rev1})`)
  assert.ok(snap1.ops[0].length > 0 && snap1.ops[0].length < 4096, `expected tiny WAL delta, got ${snap1.ops[0].length} bytes`)
  assert.equal(await page.evaluate(() => window.__pdfSaveCalls), 0, 'highlight must not trigger PDFium save')

  // 1b. Draw an ink stroke on page 1 and commit by switching to Select tool
  await page.getByRole('button', { name: 'Draw', exact: true }).click()
  const drawLayer = page.locator('.view[data-active="true"] .page[data-page-number="1"] .tool-layer.draw')
  await drawLayer.waitFor({ state: 'visible' })
  const drawBox = await drawLayer.boundingBox()
  await page.mouse.move(drawBox.x + 360, drawBox.y + 300)
  await page.mouse.down()
  await page.mouse.move(drawBox.x + 440, drawBox.y + 330, { steps: 5 })
  await page.mouse.up()
  await page.getByRole('button', { name: 'Select', exact: true }).click()
  const snap2 = await waitForIdb((s) => s.ops.length === 2, 'ink WAL op 2')
  assert.ok(snap2.ops[1].length < 4096, `expected compact ink WAL delta, got ${snap2.ops[1].length}`)
  assert.equal(await page.evaluate(() => window.__pdfSaveCalls), 0, 'ink commit must not trigger PDFium save')

  // 1c. Create a FreeText annotation (WAL_KEEP) and a second FreeText (WAL_DELETE) then delete it, undo delete, redo delete
  await page.getByRole('button', { name: 'Text', exact: true }).click()
  const textLayer = page.locator('.view[data-active="true"] .page[data-page-number="1"] .tool-layer.text')
  await textLayer.waitFor({ state: 'visible' })
  const textBox = await textLayer.boundingBox()
  await page.mouse.click(textBox.x + 360, textBox.y + 420)
  const draft = page.locator('.text-draft')
  await draft.waitFor({ state: 'visible' })
  await page.waitForFunction(() => document.activeElement?.classList.contains('text-draft'))
  await page.keyboard.type('WAL_KEEP_NOTE')
  await page.keyboard.press('Escape')
  await waitForIdb((s) => s.ops.length === 3, 'freetext WAL op 3')

  // Create a second note to test delete + undo + redo
  await page.mouse.click(textBox.x + 360, textBox.y + 480)
  await draft.waitFor({ state: 'visible' })
  await page.waitForFunction(() => document.activeElement?.classList.contains('text-draft'))
  await page.keyboard.type('WAL_DELETED_NOTE')
  await page.keyboard.press('Escape')
  await waitForIdb((s) => s.ops.length === 4, 'second freetext WAL op 4')

  // Switch to Select, select the second note, delete it, undo delete, redo delete
  await page.getByRole('button', { name: 'Select', exact: true }).click()
  await page.waitForTimeout(200)
  const annotHits = page.locator('.view[data-active="true"] .page[data-page-number="1"] .annot-hit')
  await annotHits.last().click()
  await page.locator('.annot-selection').waitFor({ state: 'visible' })
  await page.keyboard.press('Delete')
  await waitForIdb((s) => s.ops.length === 5, 'delete annot WAL op 5')
  // Undo delete -> restores second note
  await page.keyboard.press('Control+z')
  await waitForIdb((s) => s.ops.length === 6, 'undo delete WAL op 6')
  // Redo delete -> removes second note again
  await page.keyboard.press('Control+Shift+z')
  await waitForIdb((s) => s.ops.length === 7, 'redo delete WAL op 7')
  assert.equal(await page.evaluate(() => window.__pdfSaveCalls), 0, 'text + delete + undo/redo must not trigger PDFium save')

  // 1d. Form field edits: fill text field and check checkbox
  const nameField = page.locator('.view[data-active="true"] .form-field[aria-label="ApplicantName"]')
  await nameField.click()
  await nameField.fill('Ada Lovelace')
  await nameField.blur()
  await waitForIdb((s) => s.ops.length === 8, 'form text field WAL op 8')

  const checkField = page.locator('.view[data-active="true"] .form-field[aria-label="AgreeTerms"]')
  await checkField.click()
  await waitForIdb((s) => s.ops.length === 9, 'form checkbox WAL op 9')
  assert.equal(await page.evaluate(() => window.__pdfSaveCalls), 0, 'form edits must not trigger PDFium save')

  // 1e. Page operations: rotate page 1 right, then navigate to page 3 and delete it
  await page.getByRole('button', { name: 'Rotate right', exact: true }).click()
  await waitForIdb((s) => s.ops.length === 10, 'rotate page WAL op 10')

  const pageInput = page.locator('input[aria-label="Page number"]')
  await pageInput.click()
  await pageInput.fill('3')
  await pageInput.press('Enter')
  await page.waitForFunction(() => document.querySelector('input[aria-label="Page number"]')?.value === '3', null, { timeout: 10_000 })
  await page.getByRole('button', { name: 'Delete', exact: true }).click()
  await page.locator('.canvas-bar').getByText('/ 2', { exact: true }).waitFor({ timeout: 10_000 })
  const snapAll = await waitForIdb((s) => s.ops.length === 11, 'delete page WAL op 11')

  const saveCallsBeforeCrash = await page.evaluate(() => ({ saves: window.__pdfSaveCalls, getBytes: window.__pdfGetBytesCalls }))
  assert.equal(saveCallsBeforeCrash.saves, 0, 'all WAL-supported PDF edits must incur 0 PDFium save calls')
  assert.equal(saveCallsBeforeCrash.getBytes, 0, 'all WAL-supported PDF edits must incur 0 getBytes calls')
  const totalWalBytes = snapAll.ops.reduce((sum, o) => sum + o.length, 0)
  assert.ok(totalWalBytes < 16_384, `11 WAL ops should total well under 16 KB, got ${totalWalBytes} B`)

  // ── Crash reload #1
  await page.reload()
  await waitPdfReady()
  await page.waitForTimeout(300)

  const afterCrash1 = await inspectActivePdf()
  assert.equal(afterCrash1.dirty, true, 'recovered PDF tab must be dirty')
  assert.equal(afterCrash1.pageCount, 2, `deleted page 3 must stay deleted after recovery (got ${afterCrash1.pageCount} pages)`)
  assert.equal(afterCrash1.hasHighlight, true, 'highlight must survive crash recovery')
  assert.equal(afterCrash1.hasInk, true, 'ink stroke must survive crash recovery')
  assert.ok(afterCrash1.freeTexts.includes('WAL_KEEP_NOTE'), `expected WAL_KEEP_NOTE after recovery, got ${JSON.stringify(afterCrash1.freeTexts)}`)
  assert.ok(!afterCrash1.freeTexts.includes('WAL_DELETED_NOTE'), `deleted note must not reappear after recovery, got ${JSON.stringify(afterCrash1.freeTexts)}`)
  const recName = afterCrash1.fields.find((f) => f.name === 'ApplicantName')
  const recCheck = afterCrash1.fields.find((f) => f.name === 'AgreeTerms')
  assert.equal(recName?.value, 'Ada Lovelace', `form text value must survive crash recovery, got ${JSON.stringify(recName)}`)
  assert.equal(recCheck?.checked, true, `form checkbox state must survive crash recovery, got ${JSON.stringify(recCheck)}`)
  assert.ok(/\/Rotate\s+90\b/.test(afterCrash1.pdfText), 'page 1 90-degree rotation must survive crash recovery')

  // ── Post-recovery edit -> WAL append (0 save calls) -> Crash reload #2
  await instrumentPdfSaves()
  await page.getByRole('button', { name: 'Rotate right', exact: true }).click()
  await waitForIdb((s) => s.docs.length === 1 && s.ops.length === 12, 'post-recovery rotate WAL op 12')
  assert.equal(await page.evaluate(() => window.__pdfSaveCalls), 0, 'post-recovery edit must still use WAL delta with 0 save calls')

  await page.reload()
  await waitPdfReady()
  await page.waitForTimeout(300)
  const afterCrash2 = await inspectActivePdf()
  assert.equal(afterCrash2.pageCount, 2, 'page count must survive second crash')
  assert.ok(/\/Rotate\s+180\b/.test(afterCrash2.pdfText), 'post-recovery second rotation (180 deg) must survive second crash')
  assert.ok(afterCrash2.freeTexts.includes('WAL_KEEP_NOTE'), 'pre-first-crash note must survive second crash')

  // ── Save clears dirty + docs + WAL
  assert.equal(await page.evaluate(() => window.__workspace.useWorkspace.getState().save()), true, 'saving recovered PDF should succeed')
  await waitForIdb((s) => s.docs.length === 0 && s.ops.length === 0, 'save clears docs and WAL ops')
  assert.equal(await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs[0]?.dirty), false, 'tab should be clean after save')
  await page.evaluate(() => window.__workspace.useWorkspace.getState().closeTab())

  // ── 2. Undo back to clean preserves untouched original bytes (digital signatures intact)
  await open(page, CLEAN_PDF)
  await waitPdfReady()
  await instrumentPdfSaves()
  await page.getByRole('button', { name: 'Rotate right', exact: true }).click()
  await waitForIdb((s) => s.docs.length === 1 && s.ops.length === 1, 'clean PDF rotate WAL op')
  await page.keyboard.press('Control+z')
  await waitForIdb((s) => s.docs.length === 0 && s.ops.length === 0, 'undo back to clean clears WAL')
  const untouchedBytes = await page.evaluate(async () => {
    const ws = window.__workspace
    const b = await ws.getEditor(ws.useWorkspace.getState().activeId).getBytes()
    return [...b]
  })
  assert.ok(Buffer.from(untouchedBytes).equals(cleanBytes), 'undo back to clean must preserve exact original PDF bytes')
  assert.equal(await page.evaluate(() => window.__pdfSaveCalls), 0, 'undo back to clean + getBytes must not call PDFium save')

  // ── 3. Fallback op (insertPdfs) returns null from takeRecoveryDelta and falls back to full snapshot
  await page.evaluate((extraPath) => {
    window.__fake.picked = [extraPath]
  }, EXTRA_PDF)
  await page.getByRole('button', { name: 'Insert', exact: true }).click()
  await page.locator('.canvas-bar').getByText('/ 2', { exact: true }).waitFor({ timeout: 10_000 })
  const fallbackSnap = await waitForIdb((s) => s.docs.length === 1 && s.ops.length === 0, 'insertPdfs full snapshot fallback')
  assert.ok(fallbackSnap.docs[0].byteLength > cleanBytes.length, 'full snapshot fallback should contain inserted page bytes')
  assert.ok((await page.evaluate(() => window.__pdfSaveCalls)) >= 1, 'insertPdfs fallback should serialize via PDFium save')

  await page.reload()
  await waitPdfReady()
  await page.locator('.canvas-bar').getByText('/ 2', { exact: true }).waitFor({ timeout: 10_000 })

  // ── 4. Corrupted WAL entry fails gracefully without crashing
  const injectDelta = (op) => page.evaluate(async (op) => {
    const req = indexedDB.open('writan-recovery', 1)
    const docs = await new Promise((resolve) => {
      req.onsuccess = () => {
        const db = req.result
        const r = db.transaction('docs', 'readonly').objectStore('docs').getAll()
        r.onsuccess = () => { resolve(r.result); db.close() }
      }
    })
    const doc = docs[0]
    const wreq = indexedDB.open('writan-recovery-wal', 1)
    await new Promise((resolve, reject) => {
      wreq.onsuccess = () => {
        const db = wreq.result
        const tx = db.transaction('ops', 'readwrite')
        tx.objectStore('ops').put({ docId: doc.id, seq: 1, gen: doc.walGen, op })
        tx.oncomplete = () => { db.close(); resolve() }
        tx.onerror = () => reject(tx.error)
      }
    })
  }, op)
  const warning = page.getByRole('alertdialog', { name: 'PDF recovery was incomplete' })
  for (const op of ['{corrupted-wal-json', '{"v":1,"ops":[null]}']) {
    await injectDelta(op)
    await page.reload()
    await warning.getByText(/without your later edits/).waitFor()
    assert.ok(await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.some((tab) => tab.recoveryOps?.length)))
    await warning.getByRole('button', { name: 'OK' }).click()
    await waitPdfReady()
  }
  const rotate = { t: 'rotate', pages: [0], turns: 1 }
  await injectDelta(JSON.stringify({ v: 1, ops: [rotate, { t: 'duplicatePage', page: 99 }, rotate] }))
  await page.reload()
  await warning.getByText(/recovered some edits/).waitFor()
  assert.ok(await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.some((tab) => tab.recoveryOps?.length)))
  await warning.getByRole('button', { name: 'OK' }).click()
  await waitPdfReady()
  await page.locator('.canvas-bar').getByText('/ 2', { exact: true }).waitFor({ timeout: 10_000 })
  assert.match((await inspectActivePdf()).pdfText, /\/Rotate\s+90\b/)

  // Clean up tab cleanly
  await page.evaluate(async () => {
    window.__workspace.useWorkspace.setState((s) => ({
      tabs: s.tabs.map((x) => ({ ...x, dirty: false, recovered: false })),
    }))
    const ws = window.__workspace.useWorkspace.getState()
    for (const t of [...ws.tabs]) await ws.closeTab(t.id)
  })
  await waitForIdb((s) => s.docs.length === 0 && s.ops.length === 0, 'cleanup after fallback/corrupt test')

  // A file annotation has no /NM. Two identical squares require a snapshot at deletion,
  // while a unique one comes back from the journal alone.
  for (const count of [1, 2]) {
    const file = join(TMP, `pdf-wal-squares-${count}.pdf`)
    writeFileSync(file, buildOnePagePdf('File annotations', count))
    await open(page, file)
    await waitPdfReady()
    await instrumentPdfSaves()
    await page.getByRole('button', { name: 'Rotate right', exact: true }).click()
    await waitForIdb((s) => s.ops.length === 1, 'rotation keeps the document dirty across undo')
    await page.getByRole('button', { name: 'Select', exact: true }).click()
    await annotHits.last().click()
    await page.locator('.annot-selection').waitFor()
    await page.keyboard.press('Delete')
    if (count === 1) {
      await waitForIdb((s) => s.ops.length === 2, 'unique square deletion')
      await page.keyboard.press('Control+z')
      await waitForIdb((s) => s.ops.length === 3, 'undo of the deletion')
      assert.equal(await page.evaluate(() => window.__pdfSaveCalls), 0, 'undoing a deletion must not trigger PDFium save')
    } else {
      await waitForIdb((s) => s.docs.length === 1 && s.ops.length === 0, 'file annotation snapshot')
      assert.ok(await page.evaluate(() => window.__pdfSaveCalls > 0))
    }
    await page.reload()
    await waitPdfReady()
    assert.equal((await inspectActivePdf()).annotsCount, 1)
    await page.evaluate(() => window.__workspace.useWorkspace.getState().save())
    await waitForIdb((s) => !s.docs.length && !s.ops.length, 'saved square cleanup')
    await page.evaluate(() => window.__workspace.useWorkspace.getState().closeTab())
  }

  // ── 5. Password-protected PDF replays WAL ops cleanly after unlock
  await open(page, PASSWORD_PDF)
  const pwInput = page.locator('.password-box input[type="password"]')
  await pwInput.waitFor({ state: 'visible', timeout: 15_000 })
  await pwInput.fill('user')
  await page.getByRole('button', { name: 'Unlock', exact: true }).click()
  await waitPdfReady()
  await instrumentPdfSaves()
  await page.getByRole('button', { name: 'Rotate right', exact: true }).click()
  await waitForIdb((s) => s.docs.length === 1 && s.ops.length === 1, 'password PDF rotate WAL op')
  assert.equal(await page.evaluate(() => window.__pdfSaveCalls), 0, 'password PDF edit must use WAL with 0 save calls')

  await page.reload()
  await pwInput.waitFor({ state: 'visible', timeout: 15_000 })
  await pwInput.fill('user')
  await page.getByRole('button', { name: 'Unlock', exact: true }).click()
  await waitPdfReady()
  await page.waitForTimeout(250)
  const pwAfter = await inspectActivePdf()
  assert.equal(pwAfter.dirty, true, 'recovered password PDF must stay dirty after unlock')
  assert.equal(pwAfter.rotations[0], 1, 'password PDF WAL rotation must replay after unlock')

  console.log('PASS: pdf-recovery-wal')
} finally {
  await done(browser, logs)
}
