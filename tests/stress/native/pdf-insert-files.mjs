// Inserting several PDFs at once: they go in after the page you're on, in the order picked, as
// one step that undo takes out and redo puts back, and the result saves. Two of the files are
// forms whose fields sit under parent fields, as in IRS forms: PDFium's page import used to leave
// their /Parent pointing into the closed file, so saving failed with "Out of bounds memory access"
// and the fields of a saved copy lost their names. Extract copies pages the same way. A file
// that can't be read stops the whole insert before anything changes. Then a
// failing autosave says why. Inserted forms keep their own fields: a top field whose name the
// document already uses gets a new one, and every field is listed in the saved /AcroForm.
// Runs against a VITE_TEST_HOOKS build with a faked Tauri backend.
//   node tests/stress/native/pdf-insert-files.mjs http://localhost:4173/ [chromium|webkit]
import assert from 'node:assert/strict'
import { inflateSync } from 'node:zlib'
import * as pw from 'playwright'
import { acquireBrowser } from '../ui/harness.mjs'

const url = process.argv[2] ?? 'http://localhost:4173/'
const kind = process.argv[3] ?? 'chromium'

/** A PDF whose pages say "<label> page N". With `form`, a text field per page under one parent
 *  field "applicant", and a radio group "kind" on page 1. The text values look like PDF syntax
 *  ("/Parent 1 0 R endstream"), which must stay text. */
function makePdf(label, pageCount, form) {
  const o = []
  const add = (s = '') => (o.push(s), o.length)
  const catalog = add()
  const pages = add()
  const font = add('<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>')
  const applicant = form ? add() : 0
  const radio = form ? add() : 0
  const kids = []
  const fields = []
  const radios = []
  for (let i = 0; i < pageCount; i++) {
    const text = `BT /F1 24 Tf 72 700 Td (${label} page ${i + 1}) Tj ET`
    const content = add(`<< /Length ${text.length} >>\nstream\n${text}\nendstream`)
    const page = add()
    const annots = []
    if (form) {
      fields.push(add(`<< /Type /Annot /Subtype /Widget /Parent ${applicant} 0 R /T (line${i + 1}) /FT /Tx /V (${label} ${i + 1} /Parent 1 0 R endstream) /Rect [72 600 300 630] /P ${page} 0 R /F 4 /DA (/Helv 12 Tf 0 g) >>`))
      annots.push(fields.at(-1))
      if (i === 0) {
        for (const state of ['yes', 'no']) {
          radios.push(add(`<< /Type /Annot /Subtype /Widget /Parent ${radio} 0 R /Rect [${state === 'yes' ? 72 : 100} 500 ${state === 'yes' ? 90 : 118} 518] /P ${page} 0 R /F 4 /AS /${state === 'yes' ? 'yes' : 'Off'} >>`))
          annots.push(radios.at(-1))
        }
      }
    }
    o[page - 1] = `<< /Type /Page /Parent ${pages} 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 ${font} 0 R >> >> /Contents ${content} 0 R${annots.length ? ` /Annots [${annots.map((a) => `${a} 0 R`).join(' ')}]` : ''} >>`
    kids.push(page)
  }
  if (form) {
    o[applicant - 1] = `<< /T (applicant) /Kids [${fields.map((f) => `${f} 0 R`).join(' ')}] >>`
    o[radio - 1] = `<< /T (kind) /FT /Btn /Ff 49152 /V /yes /Kids [${radios.map((r) => `${r} 0 R`).join(' ')}] >>`
  }
  o[catalog - 1] = `<< /Type /Catalog /Pages ${pages} 0 R${form ? ` /AcroForm << /Fields [${applicant} 0 R ${radio} 0 R] >>` : ''} >>`
  o[pages - 1] = `<< /Type /Pages /Kids [${kids.map((k) => `${k} 0 R`).join(' ')}] /Count ${pageCount} >>`
  let out = '%PDF-1.7\n'
  const offsets = o.map((obj, i) => {
    const at = out.length
    out += `${i + 1} 0 obj\n${obj}\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 ${o.length + 1}\n0000000000 65535 f \n${offsets.map((v) => `${String(v).padStart(10, '0')} 00000 n \n`).join('')}`
  out += `trailer\n<< /Size ${o.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return Buffer.from(out, 'latin1').toString('base64')
}

/** Objects of a PDF Writan saved (plain objects, uncompressed here). */
function objectsOf(pdf) {
  return new Map([...pdf.matchAll(/(\d+) 0 obj\s*([\s\S]*?)endobj/g)].map((m) => [Number(m[1]), m[2]]))
}

/** Each page's text, in page order, the full name of each form field on the pages, and the top
 *  fields the pages have but the /AcroForm doesn't list, from a saved PDF. */
function readSaved(pdf) {
  const objects = objectsOf(pdf)
  // Keys are read with strings blanked out, since the field values look like keys.
  const ref = (text, key) => Number(new RegExp(`/${key}\\s*(\\d+) 0 R`).exec(text.replace(/\((?:\\.|[^\\)])*\)/g, '()'))?.[1])
  const root = objects.get(ref(pdf.slice(pdf.lastIndexOf('trailer')), 'Root'))
  const order = []
  const walk = (num) => {
    const node = objects.get(num)
    if (/\/Type\s*\/Pages\b/.test(node)) for (const m of /\/Kids\s*\[([^\]]*)\]/.exec(node)[1].matchAll(/(\d+) 0 R/g)) walk(Number(m[1]))
    else order.push(num)
  }
  walk(ref(root, 'Pages'))
  const streamText = (obj) => {
    const data = Buffer.from(/stream\r?\n([\s\S]*?)\r?\nendstream/.exec(obj)[1], 'latin1')
    return (/\/FlateDecode/.test(obj) ? inflateSync(data) : data).toString('latin1')
  }
  const texts = order.map((num) => /\(([^)]*page \d+)\) Tj/.exec(streamText(objects.get(ref(objects.get(num), 'Contents'))))?.[1])
  const names = []
  const tops = new Set()
  const annots = order.flatMap((num) => [...(/\/Annots\s*\[([^\]]*)\]/.exec(objects.get(num))?.[1] ?? '').matchAll(/(\d+) 0 R/g)].map((m) => Number(m[1])))
  for (const num of annots) {
    const text = objects.get(num)
    if (!/\/Subtype\s*\/Widget/.test(text)) continue
    let name = /\/T\s*\(([^)]*)\)/.exec(text)?.[1] ?? ''
    let top = num
    let parent = ref(text, 'Parent')
    for (let depth = 0; parent && depth < 8; depth++) {
      const p = objects.get(parent)
      assert.ok(p, `field ${num} points at object ${parent}, which isn't in the saved file`)
      name = `${/\/T\s*\(([^)]*)\)/.exec(p)?.[1]}${name ? '.' + name : ''}`
      top = parent
      parent = ref(p, 'Parent')
    }
    names.push(name)
    tops.add(top)
  }
  const form = ref(root, 'AcroForm') ? objects.get(ref(root, 'AcroForm')) : root
  const listed = new Set([...(/\/Fields\s*\[([^\]]*)\]/.exec(form ?? '')?.[1] ?? '').matchAll(/(\d+) 0 R/g)].map((m) => Number(m[1])))
  return { texts, names, unlisted: [...tops].filter((t) => !listed.has(t)) }
}

const files = {
  '/docs/base.pdf': makePdf('Base', 2, true),
  '/docs/one.pdf': makePdf('One', 2, true),
  '/docs/two.pdf': makePdf('Two', 3, false),
  '/docs/three.pdf': makePdf('Three', 2, true),
  '/docs/broken.pdf': Buffer.from('%PDF-1.7\nnot a PDF\n').toString('base64'),
}

const browser = kind === 'chromium' && process.env.WRITAN_BROWSER_CDP ? await acquireBrowser({ engine: 'chromium' }) : await pw[kind].launch()
try {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } })
  page.setDefaultTimeout(20000)
  const errors = []
  page.on('pageerror', (e) => errors.push(e.message))
  await page.addInitScript((given) => {
    localStorage.setItem('workspace.setupDone', '2')
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: true, delay: 1, kinds: {} }, history: false }))
    const files = new Map(Object.entries(given).map(([path, b64]) => [path, { bytes: Uint8Array.from(atob(b64), (c) => c.charCodeAt(0)), mtime: 1000 }]))
    let cb = 0
    let opened = false
    window.__fake = { files, writes: [], picked: [], writeError: null }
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
            if (window.__fake.writeError) throw window.__fake.writeError
            const path = decodeURIComponent(opts.headers['x-path'])
            files.set(path, { bytes: new Uint8Array(args), mtime: (files.get(path)?.mtime ?? 0) + 1000 })
            window.__fake.writes.push(path)
            return null
          }
          case 'take_pending_opens': {
            if (opened) return []
            opened = true
            return [{ path: '/docs/base.pdf' }]
          }
          case 'plugin:dialog|open':
            return window.__fake.picked
          case 'plugin:dialog|save':
            return '/docs/extracted.pdf'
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
  await page.waitForFunction(() => {
    const s = window.__workspace?.useWorkspace.getState()
    if (!s || s.tabs[0]?.kind !== 'pdf') return false
    if (!s.leftOpen.pdf) s.toggleLeft('pdf')
    if (!s.rightOpen.pdf) s.toggleRight('pdf')
    return !!window.__workspace.getEditor(s.activeId)
  })

  const total = (n) => page.locator('.canvas-bar').getByText(`/ ${n}`, { exact: true }).waitFor({ timeout: 10000 })
  const saved = async (path) => {
    const b64 = await page.evaluate((p) => {
      const bytes = window.__fake.files.get(p).bytes
      let s = ''
      for (let i = 0; i < bytes.length; i += 8192) s += String.fromCharCode(...bytes.subarray(i, i + 8192))
      return btoa(s)
    }, path)
    return Buffer.from(b64, 'base64').toString('latin1')
  }
  const tabState = () => page.evaluate(() => window.__workspace.useWorkspace.getState().tabs[0])

  // A file that can't be read stops the whole insert before anything changes.
  await page.locator('.thumb[data-page="1"]').click()
  await page.evaluate(() => (window.__fake.picked = ['/docs/one.pdf', '/docs/broken.pdf']))
  await page.getByRole('button', { name: 'Insert', exact: true }).click()
  await page.getByRole('alertdialog').getByText(/^broken\.pdf: /).waitFor()
  await page.getByRole('alertdialog').getByRole('button', { name: 'OK' }).click()
  await total(2)
  assert.equal((await tabState()).dirty, false, 'a failed insert marked the tab edited')

  // Insert three files at once after page 1.
  await total(2)
  await page.locator('.thumb[data-page="1"]').click()
  await page.evaluate(() => (window.__fake.picked = ['/docs/one.pdf', '/docs/two.pdf', '/docs/three.pdf']))
  await page.getByRole('button', { name: 'Insert', exact: true }).click()
  await total(9)

  // One undo takes all three out; redo puts them back.
  await page.getByRole('button', { name: /^Undo/ }).click()
  await total(2)
  await page.getByRole('button', { name: /^Redo/ }).click()
  await total(9)

  assert.equal(await page.evaluate(() => window.__workspace.useWorkspace.getState().save(window.__workspace.useWorkspace.getState().tabs[0].id)), true, 'saving after the insert failed')
  assert.equal((await tabState()).dirty, false, 'the tab is still marked unsaved')
  const pdf = await saved('/docs/base.pdf')
  assert.ok(!pdf.includes('WritanParent'), 'the saved file still has the temporary parent links')
  assert.ok(!/<<\s*\/Type\s*\/Annot\s*\/T\b/.test(pdf), 'a parent field kept the temporary /Type /Annot')
  assert.ok(!pdf.includes('WritanDR'), 'the saved file still has the carried form resources')
  const { texts, names, unlisted } = readSaved(pdf)
  assert.ok(pdf.includes('(One 1 /Parent 1 0 R endstream)'), 'a field value that looks like PDF syntax was changed')
  assert.deepEqual(texts, ['Base page 1', 'One page 1', 'One page 2', 'Two page 1', 'Two page 2', 'Two page 3', 'Three page 1', 'Three page 2', 'Base page 2'], 'pages are not in the order picked')
  assert.deepEqual(
    names.sort(),
    ['applicant.line1', 'applicant.line2', 'applicant_2.line1', 'applicant_2.line2', 'applicant_3.line1', 'applicant_3.line2', 'kind', 'kind', 'kind_2', 'kind_2', 'kind_3', 'kind_3'],
    'the inserted form fields lost their parent fields or share a name with the document’s',
  )
  assert.deepEqual(unlisted, [], 'the /AcroForm doesn’t list the inserted fields')

  // Reopen what was saved: all nine pages are there.
  await page.evaluate(async () => {
    const ws = window.__workspace.useWorkspace.getState()
    await ws.closeTab(ws.tabs[0].id)
    await window.__workspace.useWorkspace.getState().openPaths(['/docs/base.pdf'])
  })
  await page.waitForFunction(() => {
    const s = window.__workspace.useWorkspace.getState()
    return s.tabs.length === 1 && s.tabs[0].kind === 'pdf' && !!window.__workspace.getEditor(s.activeId)
  })
  await total(9)

  // Extracting an inserted form page keeps its fields' names too.
  await page.locator('.thumb[data-page="2"]').click()
  await page.getByRole('button', { name: 'Extract', exact: true }).click()
  await page.waitForFunction(() => window.__fake.writes.includes('/docs/extracted.pdf'))
  const extracted = readSaved(await saved('/docs/extracted.pdf'))
  assert.deepEqual(extracted.texts, ['One page 1'], 'the extracted page is not the one clicked')
  assert.deepEqual(extracted.names.sort(), ['applicant_2.line1', 'kind_2', 'kind_2'], 'the extracted form fields lost their parent fields')

  // A failing autosave says why, and so does a failing save.
  await page.evaluate(() => (window.__fake.writeError = 'The disk is full.'))
  await page.locator('.thumb[data-page="1"]').click()
  await page.getByRole('button', { name: 'Rotate right' }).click()
  const chip = page.getByRole('button', { name: 'Couldn’t autosave' })
  await chip.waitFor({ timeout: 10000 })
  assert.equal(await chip.getAttribute('title'), 'The disk is full.')
  await chip.click()
  await page.getByRole('alertdialog').getByText('The disk is full. Writan will keep trying.', { exact: true }).waitFor()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Close' }).click()
  void page.evaluate(() => window.__workspace.useWorkspace.getState().save(window.__workspace.useWorkspace.getState().tabs[0].id))
  const dialog = page.getByRole('alertdialog')
  await dialog.getByRole('heading', { name: 'Couldn’t save “base”' }).waitFor()
  await dialog.getByText('The disk is full.', { exact: true }).waitFor()
  await dialog.getByRole('button', { name: 'OK' }).click()

  assert.deepEqual(errors, [])
  console.log(`pdf-insert-files: ${kind} passed an unreadable file stopping the insert, a three-file insert in order, one-step undo and redo, save, form fields with their own names in the /AcroForm, reopen, extract, autosave error and save error`)
} finally {
  await browser.close()
}
