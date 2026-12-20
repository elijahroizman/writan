// Inserted forms keep their own fields. IRS forms all put their fields under one top field,
// `topmostSubform[0]`, and reuse names like `topmostSubform[0].Page1[0].f1_01[0]`, so before,
// the name typed into a W-9 also filled a 1040 inserted after it. Here a filled W-9 gets a 1040
// and a second W-9 inserted after it. Every field keeps its own value through save and reopen,
// the inserted fields get new top names, and the saved /AcroForm lists them all: PDFium, asked
// without loading the pages, finds every field there. Bundling that file with a 1040 and a W-9
// does the same.
// Runs against a VITE_TEST_HOOKS build with a faked Tauri backend. The IRS forms come from
// tests/stress/corpus/manifest.tsv (fetch.sh puts them in ~/stress-corpus-files).
//   node tests/stress/native/pdf-insert-irs-forms.mjs http://localhost:4173/ [chromium|webkit] [corpus folder]
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { homedir } from 'node:os'
import { join } from 'node:path'
import { init } from '@embedpdf/pdfium'
import * as pw from 'playwright'
import { acquireBrowser } from '../ui/harness.mjs'

const url = process.argv[2] ?? 'http://localhost:4173/'
const kind = process.argv[3] ?? 'chromium'
const corpus = process.argv[4] ?? join(homedir(), 'stress-corpus-files')
const w9 = await readFile(join(corpus, 'irs-fw9.pdf'))
const f1040 = await readFile(join(corpus, 'irs-f1040.pdf'))

// ── PDFium in Node, to read the saved file the way other apps would.
const pdfium = await init()
pdfium.PDFiumExt_Init()
const WIDGET = 20
const READ_ONLY = 1
const malloc = (n) => pdfium.pdfium.wasmExports.malloc(n)
const free = (p) => pdfium.pdfium.wasmExports.free(p)
const wide = (read) => {
  const len = read(0, 0)
  if (len <= 2) return ''
  const buf = malloc(len)
  read(buf, len)
  const s = pdfium.pdfium.UTF16ToString(buf)
  free(buf)
  return s
}

/**
 * Every widget's field, by page. With `listedOnly`, PDFium's form is asked before any page loads,
 * so it knows only the fields the /AcroForm lists; a field it doesn't know has type 0.
 */
function readFields(bytes, listedOnly = false) {
  const ptr = malloc(bytes.length)
  pdfium.pdfium.HEAPU8.set(bytes, ptr)
  const doc = pdfium.FPDF_LoadMemDocument(ptr, bytes.length, '')
  assert.ok(doc, 'PDFium couldn’t open the saved file')
  const fields = []
  const info = pdfium.PDFiumExt_OpenFormFillInfo()
  const form = pdfium.PDFiumExt_InitFormFillEnvironment(doc, info)
  for (let i = 0; i < pdfium.FPDF_GetPageCount(doc); i++) {
    const page = pdfium.FPDF_LoadPage(doc, i)
    if (!listedOnly) pdfium.FORM_OnAfterLoadPage(page, form)
    for (let k = 0; k < pdfium.FPDFPage_GetAnnotCount(page); k++) {
      const annot = pdfium.FPDFPage_GetAnnot(page, k)
      if (pdfium.FPDFAnnot_GetSubtype(annot) === WIDGET) {
        fields.push({
          page: i,
          name: wide((b, l) => pdfium.FPDFAnnot_GetFormFieldName(form, annot, b, l)),
          value: wide((b, l) => pdfium.FPDFAnnot_GetFormFieldValue(form, annot, b, l)),
          type: pdfium.FPDFAnnot_GetFormFieldType(form, annot),
          readOnly: !!(pdfium.FPDFAnnot_GetFormFieldFlags(form, annot) & READ_ONLY),
        })
      }
      pdfium.FPDFPage_CloseAnnot(annot)
    }
    if (!listedOnly) pdfium.FORM_OnBeforeClosePage(page, form)
    pdfium.FPDF_ClosePage(page)
  }
  pdfium.PDFiumExt_ExitFormFillEnvironment(form)
  pdfium.PDFiumExt_CloseFormFillInfo(info)
  pdfium.FPDF_CloseDocument(doc)
  free(ptr)
  return fields
}

const b64 = (bytes) => Buffer.from(bytes).toString('base64')
const files = { '/docs/w9.pdf': b64(w9), '/docs/f1040.pdf': b64(f1040), '/docs/w9-copy.pdf': b64(w9) }
const w9Fields = readFields(w9)
const f1040Fields = readFields(f1040)
const name = 'Page1[0].f1_01[0]'

const browser = kind === 'chromium' && process.env.WRITAN_BROWSER_CDP ? await acquireBrowser({ engine: 'chromium' }) : await pw[kind].launch()
try {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } })
  page.setDefaultTimeout(20000)
  const errors = []
  page.on('pageerror', (e) => errors.push(e.message))
  await page.addInitScript((given) => {
    localStorage.setItem('workspace.setupDone', '2')
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 1, kinds: {} }, history: false }))
    const files = new Map(Object.entries(given).map(([path, b64]) => [path, { bytes: Uint8Array.from(atob(b64), (c) => c.charCodeAt(0)), mtime: 1000 }]))
    let cb = 0
    let opened = false
    window.__fake = { files, picked: [] }
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: 'main' }, currentWebview: { windowLabel: 'main', label: 'main' } },
      transformCallback: (fn) => { const id = ++cb; window[`_${id}`] = fn; return id },
      unregisterCallback: () => {},
      convertFileSrc: (p) => p,
      invoke: async (cmd, args, opts) => {
        switch (cmd) {
          case 'path_info': {
            const f = files.get(args.path)
            return { exists: !!f, isDir: false, size: f?.bytes.length ?? 0, modifiedMs: f?.mtime ?? 0 }
          }
          case 'read_file': {
            const f = files.get(args.path)
            if (!f) throw `missing ${args.path}`
            return f.bytes.slice().buffer
          }
          case 'write_file': {
            const path = decodeURIComponent(opts.headers['x-path'])
            files.set(path, { bytes: new Uint8Array(args), mtime: (files.get(path)?.mtime ?? 0) + 1000 })
            return null
          }
          case 'take_pending_opens': {
            if (opened) return []
            opened = true
            return [{ path: '/docs/w9.pdf' }]
          }
          case 'plugin:dialog|open':
            return window.__fake.picked
          case 'plugin:event|listen':
            return ++cb
          case 'installed_plugins': case 'history_list': case 'list_dir': case 'walk_dir':
            return []
          default:
            return null
        }
      },
    }
  }, files)
  await page.goto(url)
  const ready = () => page.waitForFunction(() => {
    const s = window.__workspace?.useWorkspace.getState()
    if (!s || s.tabs.length !== 1 || s.tabs[0]?.kind !== 'pdf') return false
    if (!s.leftOpen.pdf) s.toggleLeft('pdf')
    return !!window.__workspace.getEditor(s.activeId)
  })
  await ready()
  const total = (n) => page.locator('.canvas-bar').getByText(`/ ${n}`, { exact: true }).waitFor({ timeout: 20000 })
  /** Go to a page (1-based). The thumbnails list only has the ones near the page shown. */
  const goTo = async (pageNumber) => {
    const box = page.getByLabel('Page number', { exact: true })
    await box.fill(String(pageNumber))
    await box.press('Enter')
  }
  /** The text box of a field, after going to its page. */
  const field = async (pageNumber, fieldName) => {
    await goTo(pageNumber)
    const box = page.getByLabel(fieldName, { exact: true })
    await box.waitFor()
    return box
  }
  const fill = async (pageNumber, fieldName, value) => {
    const box = await field(pageNumber, fieldName)
    await box.fill(value)
    await box.press('Enter')
  }

  // Fill the W-9, then insert a 1040 and a second W-9 after its last page.
  await total(6)
  await fill(1, `topmostSubform[0].${name}`, 'Ada Lovelace')
  await goTo(6)
  await page.locator('.thumb[data-page="6"]').click()
  await page.evaluate(() => (window.__fake.picked = ['/docs/f1040.pdf', '/docs/w9-copy.pdf']))
  await page.getByRole('button', { name: 'Insert', exact: true }).click()
  await total(14)

  // The inserted forms' fields have names of their own and start out as their files had them.
  assert.equal(await (await field(7, `topmostSubform[0]_2.${name}`)).inputValue(), '', 'the 1040 shows the name typed into the W-9')
  assert.equal(await (await field(9, `topmostSubform[0]_3.${name}`)).inputValue(), '', 'the second W-9 shows the name typed into the first')
  await fill(7, `topmostSubform[0]_2.${name}`, 'Tax year 2026')
  await fill(9, `topmostSubform[0]_3.${name}`, 'Grace Hopper')
  assert.equal(await (await field(1, `topmostSubform[0].${name}`)).inputValue(), 'Ada Lovelace', 'filling an inserted form changed the W-9')

  assert.equal(await page.evaluate(() => window.__workspace.useWorkspace.getState().save(window.__workspace.useWorkspace.getState().tabs[0].id)), true, 'saving failed')
  const saved = Buffer.from(await page.evaluate(() => {
    const bytes = window.__fake.files.get('/docs/w9.pdf').bytes
    let s = ''
    for (let i = 0; i < bytes.length; i += 8192) s += String.fromCharCode(...bytes.subarray(i, i + 8192))
    return btoa(s)
  }), 'base64')

  // Every field of the three forms is in the saved file, under its own name, with its own value.
  const fields = readFields(saved)
  const filled = { [`topmostSubform[0].${name}`]: 'Ada Lovelace', [`topmostSubform[0]_2.${name}`]: 'Tax year 2026', [`topmostSubform[0]_3.${name}`]: 'Grace Hopper' }
  const expected = [
    ...w9Fields.map((f) => ({ ...f })),
    ...f1040Fields.map((f) => ({ ...f, page: f.page + 6, name: f.name.replace(/^topmostSubform\[0\]/, 'topmostSubform[0]_2') })),
    ...w9Fields.map((f) => ({ ...f, page: f.page + 8, name: f.name.replace(/^topmostSubform\[0\]/, 'topmostSubform[0]_3') })),
  ].map((f) => ({ ...f, value: filled[f.name] ?? f.value }))
  assert.equal(fields.length, w9Fields.length * 2 + f1040Fields.length, 'the saved file has the wrong number of fields')
  assert.equal(new Set(fields.map((f) => f.name)).size, fields.length, 'two fields in the saved file share a name')
  assert.deepEqual(fields, expected, 'a field lost its name, value, type or read-only flag')

  // The /AcroForm lists them all, so apps that read only the form see every field as fillable.
  const listed = readFields(saved, true)
  assert.deepEqual(listed.filter((f) => f.type <= 0).map((f) => f.name), [], 'these fields are missing from the /AcroForm')
  assert.ok(!saved.includes('WritanDR'), 'the saved file still has the carried form resources')
  assert.ok(!saved.includes('/XFA'), 'the saved form still has XFA, which doesn’t describe the inserted fields')

  // Reopen: the values are still there, each in its own form.
  await page.evaluate(async () => {
    const ws = window.__workspace.useWorkspace.getState()
    await ws.closeTab(ws.tabs[0].id)
    await window.__workspace.useWorkspace.getState().openPaths(['/docs/w9.pdf'])
  })
  await ready()
  await total(14)
  assert.equal(await (await field(1, `topmostSubform[0].${name}`)).inputValue(), 'Ada Lovelace')
  assert.equal(await (await field(7, `topmostSubform[0]_2.${name}`)).inputValue(), 'Tax year 2026')
  assert.equal(await (await field(9, `topmostSubform[0]_3.${name}`)).inputValue(), 'Grace Hopper')

  // Bundling goes through the same insert: the saved file, a blank 1040 and a blank W-9.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().openPaths(['/docs/f1040.pdf', '/docs/w9-copy.pdf']))
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.length === 3)
  await page.keyboard.press(kind === 'webkit' && process.platform === 'darwin' ? 'Meta+k' : 'Control+k')
  await page.fill('.palette input', 'Bundle open files')
  await page.keyboard.press('Enter')
  const bundleDialog = page.locator('[aria-label="Bundle open files into one PDF"]')
  await bundleDialog.locator('.bundle-actions button.primary').click()
  await bundleDialog.waitFor({ state: 'detached', timeout: 60000 })
  await page.waitForFunction(() => {
    const s = window.__workspace.useWorkspace.getState()
    return s.tabs.length === 4 && s.tabs.find((t) => t.id === s.activeId)?.kind === 'pdf' && !!window.__workspace.getEditor(s.activeId)
  })
  await total(22)
  const bundle = Buffer.from(await page.evaluate(async () => {
    const bytes = await window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId).getBytes()
    let s = ''
    for (let i = 0; i < bytes.length; i += 8192) s += String.fromCharCode(...bytes.subarray(i, i + 8192))
    return btoa(s)
  }), 'base64')
  const bundled = readFields(bundle)
  assert.deepEqual(bundled, [
    ...expected,
    ...f1040Fields.map((f) => ({ ...f, page: f.page + 14, name: f.name.replace(/^topmostSubform\[0\]/, 'topmostSubform[0]_4') })),
    ...w9Fields.map((f) => ({ ...f, page: f.page + 16, name: f.name.replace(/^topmostSubform\[0\]/, 'topmostSubform[0]_5') })),
  ], 'a bundled field lost its name, value, type or read-only flag')
  assert.deepEqual(readFields(bundle, true).filter((f) => f.type <= 0).map((f) => f.name), [], 'these bundled fields are missing from the /AcroForm')

  assert.deepEqual(errors, [])
  console.log(`pdf-insert-irs-forms: ${kind} passed a W-9 with a 1040 and a second W-9 inserted: ${fields.length} fields with their own names and values, all in the /AcroForm, after save and reopen; and a bundle of that file, a 1040 and a W-9 with ${bundled.length}`)
} finally {
  await browser.close()
}
