// A text note on a rotated page: the saved FreeText annotation must paint its text along
// the box the user saw, not wrapped into slivers and clipped. Checks creation, moving,
// resizing and editing through the engine, and deleting, undoing and redoing in the editor,
// at every quarter turn, on a plain page and on pages whose visible area doesn't start at
// 0, 0. After each step it checks the saved /Rect, the box the editor shows, the appearance's
// /Matrix and text run, and where the text is drawn. Then it turns a page under an existing
// note and checks the note keeps the way it was drawn, and checks an imported note flagged
// NoRotate on a turned page, an imported callout keeps its leader line, an imported note drawn
// with the Multiply blend mode keeps it, and an imported note on an upright page whose
// /Matrix and content turn against each other stays one horizontal line.
// Runs against a VITE_TEST_HOOKS build.
//   node tests/stress/native/pdf-rotate-note.mjs http://localhost:4173/ [chromium|webkit]
import assert from 'node:assert/strict'
import * as pw from 'playwright'
import zlib from 'node:zlib'

const url = process.argv[2] ?? 'http://localhost:4173/'
const kind = process.argv[3] ?? 'chromium'

// `visible` is the part of the page PDFium shows: the CropBox inside the MediaBox.
const DOCS = {
  plain: { media: [0, 0, 612, 792], visible: [0, 0, 612, 792], text: true },
  // The CropBox reaches past the MediaBox on the left and bottom.
  crop: { media: [20, 30, 632, 822], crop: [10, 15, 620, 800], visible: [20, 30, 620, 800] },
  offset: { media: [20, 30, 632, 822], visible: [20, 30, 632, 822] },
  // Turned a quarter turn in the file, with an upright note PDFium doesn't turn (flag bit 5, NoRotate, with Print).
  fixed: { media: [0, 0, 612, 792], visible: [0, 0, 612, 792], rotate: 90, note: true },
  // Turned a quarter turn in the file, with an imported callout drawn upright on screen.
  callout: { media: [0, 0, 612, 792], visible: [0, 0, 612, 792], rotate: 90, callout: true },
  // Turned a quarter turn in the file, with an imported note drawn upright with the Multiply blend mode.
  multiply: { media: [0, 0, 612, 792], visible: [0, 0, 612, 792], rotate: 90, multiply: true },
  // Upright, with an imported note whose /Matrix turns a quarter turn and whose content turns back with cm.
  upright: { media: [0, 0, 612, 792], visible: [0, 0, 612, 792], upright: true },
}

// The NoRotate note: its /Rect, and the box PDFium draws it in on the turned page (display points).
const FIXED_RECT = [140, 510, 240, 540]
const FIXED_BOX = { x: 540, y: 140, w: 100, h: 30 }

// The upright note's /Rect, 200 x 24.
const UPRIGHT_RECT = [100, 600, 300, 624]

// The callout's leader line /CL in page space, from its tip to the text box's corner.
const CALLOUT_LINE = [130, 430, 160, 460, 200, 500]

/** One page with a line of text; fake Tauri keeps the file in memory. */
function onePagePdf({ media, crop, text, rotate, note, callout, multiply, upright }) {
  const content = text ? 'BT /F1 24 Tf 72 700 Td (Some words) Tj ET' : ''
  // A framed note, so what PDFium draws fills the note's whole box.
  const look = '0 0 1 RG 1 w 0.5 0.5 99 29 re S BT /F1 12 Tf 6 10 Td (Fixed note) Tj ET'
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    `<< /Type /Page /Parent 2 0 R /MediaBox [${media.join(' ')}]${crop ? ` /CropBox [${crop.join(' ')}]` : ''}${rotate ? ` /Rotate ${rotate}` : ''}${note || callout || multiply || upright ? ' /Annots [6 0 R]' : ''} /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>`,
    `<< /Length ${content.length} >>\nstream\n${content}\nendstream`,
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
  ]
  if (note) {
    objects.push(
      `<< /Type /Annot /Subtype /FreeText /Rect [${FIXED_RECT.join(' ')}] /F 20 /NM (fixed-note) /Contents (Fixed note) /DA (/Helv 12 Tf 0 g) /AP << /N 7 0 R >> >>`,
      `<< /Type /XObject /Subtype /Form /BBox [0 0 100 30] /Resources << /Font << /F1 5 0 R >> >> /Length ${look.length} >>\nstream\n${look}\nendstream`,
    )
  }
  if (callout) {
    // The appearance is turned a quarter turn, so the text reads upright on the turned page.
    // Form point (u, v) lands on page point (300 - v, 400 + u): the leader runs from (30, 170)
    // to (100, 100), and the text box is u 100 to 200, v 0 to 100.
    const callLook = '0 g 1 w 30 170 m 60 140 l 100 100 l S 0 0 1 RG 100.5 0.5 99 99 re S BT /F1 12 Tf 106 40 Td (Callout) Tj ET'
    objects.push(
      `<< /Type /Annot /Subtype /FreeText /IT /FreeTextCallout /Rect [100 400 300 600] /RD [100 0 0 100] /CL [${CALLOUT_LINE.join(' ')}] /F 4 /NM (callout-note) /Contents (Callout) /DA (/Helv 12 Tf 0 g) /AP << /N 7 0 R >> >>`,
      `<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Matrix [0 1 -1 0 0 0] /Resources << /Font << /F1 5 0 R >> >> /Length ${callLook.length} >>\nstream\n${callLook}\nendstream`,
    )
  }
  if (multiply) {
    // A 200 x 100 note on screen, turned a quarter turn into its 100 x 200 /Rect.
    const blendLook = '/GS0 gs 1 1 0 rg 0 0 200 100 re f 0 g BT /F1 12 Tf 6 40 Td (Blend note) Tj ET'
    objects.push(
      '<< /Type /Annot /Subtype /FreeText /Rect [100 400 200 600] /F 4 /NM (blend-note) /Contents (Blend note) /DA (/Helv 12 Tf 0 g) /AP << /N 7 0 R >> >>',
      `<< /Type /XObject /Subtype /Form /BBox [0 0 200 100] /Matrix [0 1 -1 0 0 0] /Resources << /Font << /F1 5 0 R >> /ExtGState << /GS0 << /BM /Multiply >> >> >> /Length ${blendLook.length} >>\nstream\n${blendLook}\nendstream`,
    )
  }
  if (upright) {
    // The /Matrix turns the form a quarter turn and the content's cm turns it back, so the text
    // reads along the page: form point (u, v) inside the cm lands on page point (u - 200, v).
    const uprightLook = 'q 0 -1 1 0 0 200 cm BT /F1 12 Tf 4 7 Td (Upright note) Tj ET Q'
    objects.push(
      `<< /Type /Annot /Subtype /FreeText /Rect [${UPRIGHT_RECT.join(' ')}] /F 4 /NM (upright-note) /Contents (Upright note) /DA (/Helv 12 Tf 0 g) /AP << /N 7 0 R >> >>`,
      `<< /Type /XObject /Subtype /Form /BBox [0 0 24 200] /Matrix [0 1 -1 0 0 0] /Resources << /Font << /F1 5 0 R >> >> /Length ${uprightLook.length} >>\nstream\n${uprightLook}\nendstream`,
    )
  }
  let out = '%PDF-1.7\n'
  const offsets = objects.map((o, i) => {
    const at = out.length
    out += `${i + 1} 0 obj\n${o}\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('')}`
  out += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return Buffer.from(out, 'latin1')
}

const numbers = (s) => s.trim().split(/\s+/).map(Number)

/** Every FreeText annotation in a saved file: its /Rect and its decompressed normal appearance. */
function freeTextNotes(pdf) {
  const text = pdf.toString('latin1')
  const notes = []
  for (const m of text.matchAll(/\/Subtype\s*\/FreeText/g)) {
    const dict = text.slice(text.lastIndexOf(' obj', m.index), text.indexOf('endobj', m.index))
    const rect = /\/Rect\s*\[([^\]]+)\]/.exec(dict)
    const ap = /\/AP\s*<<\s*\/N\s+(\d+)\s+0\s+R/.exec(dict)
    assert.ok(rect && ap, `FreeText annotation without /Rect or /AP: ${dict}`)
    const obj = new RegExp(`(?:^|\\s)${ap[1]} 0 obj([\\s\\S]*?)stream\\r?\\n`).exec(text)
    const length = obj && Number(/\/Length\s+(\d+)/.exec(obj[1])?.[1])
    assert.ok(obj && length, `appearance stream ${ap[1]} not found`)
    const start = obj.index + obj[0].length
    const raw = Buffer.from(text.slice(start, start + length), 'latin1')
    const [x1, y1, x2, y2] = numbers(rect[1])
    const matrix = /\/Matrix\s*\[([^\]]+)\]/.exec(obj[1])
    const cl = /\/CL\s*\[([^\]]+)\]/.exec(dict)
    notes.push({
      cl: cl ? numbers(cl[1]) : null,
      rect: [Math.min(x1, x2), Math.min(y1, y2), Math.max(x1, x2), Math.max(y1, y2)],
      bbox: numbers(/\/BBox\s*\[([^\]]+)\]/.exec(obj[1])[1]),
      matrix: matrix ? numbers(matrix[1]) : [1, 0, 0, 1, 0, 0],
      content: (/\/Filter/.test(obj[1]) ? zlib.inflateSync(raw) : raw).toString('latin1'),
    })
  }
  return notes
}

/** A page-space point on the visible page, in display points at `rotation` quarter turns. */
function toDisplay(doc, rotation, x, y) {
  const [l, b, r, t] = DOCS[doc].visible
  const [W, H, X, Y] = [r - l, t - b, x - l, y - b]
  return [[X, H - Y], [Y, X], [W - X, Y], [H - Y, W - X]][rotation]
}

/** The page-space rect [x1 y1 x2 y2] as a display box. */
function displayOf(doc, rotation, [x1, y1, x2, y2]) {
  const corners = [toDisplay(doc, rotation, x1, y1), toDisplay(doc, rotation, x2, y2)]
  const xs = corners.map((c) => c[0])
  const ys = corners.map((c) => c[1])
  return { x: Math.min(...xs), y: Math.min(...ys), w: Math.max(...xs) - Math.min(...xs), h: Math.max(...ys) - Math.min(...ys) }
}

function assertBox(actual, expected, label, tolerance = 0.5) {
  for (const k of ['x', 'y', 'w', 'h']) {
    assert.ok(Math.abs(actual[k] - expected[k]) <= tolerance, `${label}: ${k} is ${actual[k]}, expected ${expected[k]} (${JSON.stringify(actual)} vs ${JSON.stringify(expected)})`)
  }
}

/** Where the bounding box of the appearance lands once its /Matrix is applied. */
function transformedBBox([x1, y1, x2, y2], [a, b, c, d, e, f]) {
  const pts = [[x1, y1], [x1, y2], [x2, y1], [x2, y2]].map(([x, y]) => [a * x + c * y + e, b * x + d * y + f])
  const xs = pts.map((p) => p[0])
  const ys = pts.map((p) => p[1])
  return [Math.min(...xs), Math.min(...ys), Math.max(...xs), Math.max(...ys)]
}

const LINEAR = { 0: [1, 0, 0, 1], 1: [0, 1, -1, 0], 2: [-1, 0, 0, -1], 3: [0, -1, 1, 0] }

/** Distance from the box's left and top edges to the drawn text. The note reads upright on screen at every rotation. */
const insets = (rect, ink) => ({ left: ink.x0 - rect.x, top: ink.y0 - rect.y })

const browser = await pw[kind].launch()
try {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } })
  page.setDefaultTimeout(20000)
  const errors = []
  page.on('pageerror', (e) => errors.push(e.message))
  const files = Object.fromEntries(Object.entries(DOCS).map(([name, doc]) => [name, onePagePdf(doc).toString('base64')]))
  await page.addInitScript((files) => {
    localStorage.setItem('workspace.setupDone', '2')
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 1, kinds: {} }, history: false }))
    // The test picks the file to open before each load.
    const bin = atob(files[sessionStorage.getItem('rotate-note-doc') ?? 'plain'])
    const fakeFiles = new Map([['/docs/rot.pdf', { bytes: Uint8Array.from(bin, (c) => c.charCodeAt(0)), mtime: 1000 }]])
    let cb = 0
    let opened = false
    window.__fake = { files: fakeFiles, writes: [] }
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: 'main' }, currentWebview: { windowLabel: 'main', label: 'main' } },
      transformCallback: (fn) => { const id = ++cb; window[`_${id}`] = fn; return id },
      unregisterCallback: () => {},
      convertFileSrc: (p) => p,
      invoke: async (cmd, args, opts) => {
        switch (cmd) {
          case 'path_info': {
            const f = fakeFiles.get(args.path)
            return { exists: !!f, isDir: false, size: f?.bytes.length ?? 0, modifiedMs: f?.mtime ?? 0 }
          }
          case 'read_file': {
            const f = fakeFiles.get(args.path)
            if (!f) throw `missing ${args.path}`
            return f.bytes.slice().buffer
          }
          case 'write_file': {
            const path = decodeURIComponent(opts.headers['x-path'])
            fakeFiles.set(path, { bytes: new Uint8Array(args), mtime: (fakeFiles.get(path)?.mtime ?? 0) + 1000 })
            window.__fake.writes.push(path)
            return null
          }
          case 'take_pending_opens': {
            if (opened) return []
            opened = true
            return ['/docs/rot.pdf']
          }
          case 'plugin:dialog|save':
            return null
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

  const openPdf = async (doc) => {
    await page.goto(url)
    if ((await page.evaluate(() => sessionStorage.getItem('rotate-note-doc') ?? 'plain')) !== doc) {
      await page.evaluate((doc) => sessionStorage.setItem('rotate-note-doc', doc), doc)
      await page.goto(url)
    }
    await page.waitForFunction(() => {
      const s = window.__workspace?.useWorkspace.getState()
      return s && s.tabs[0]?.kind === 'pdf' && !!window.__workspace.getEditor(s.activeId) && document.querySelector('.text-layer')
    })
  }

  const rotateRight = async (times, portrait) => {
    for (let i = 0; i < times; i++) {
      await page.getByRole('button', { name: 'Rotate right', exact: true }).click()
      await page.waitForFunction((landscape) => {
        const el = document.querySelector('.pdf-pages .page')
        if (!el) return false
        const r = el.getBoundingClientRect()
        return landscape ? r.width > r.height : r.height > r.width
      }, portrait === ((i + 1) % 2 === 1))
      await page.waitForTimeout(200)
    }
  }

  // Add a text note with the Text tool, after the page has reached the tested rotation.
  const createNote = async (text) => {
    await page.getByRole('button', { name: 'Text', exact: true }).click()
    const layer = page.locator('.tool-layer.text').first()
    await layer.waitFor()
    const box = await layer.boundingBox()
    await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2)
    const draft = page.locator('.text-draft')
    await draft.waitFor()
    await draft.click()
    await page.keyboard.insertText(text)
    // Leaving the draft saves the note.
    await page.getByRole('button', { name: 'Select', exact: true }).click()
    await page.waitForFunction(() => !document.querySelector('.text-draft'))
    await page.waitForTimeout(500)
  }

  /** The FreeText notes as the editor reads them (display points), on the only page. */
  const readNotes = () =>
    page.evaluate(async () => {
      const engine = [...window.__pdfEngines][0]
      const key = Number(document.querySelector('.text-layer')?.dataset.key)
      if (!engine || !Number.isFinite(key)) throw new Error('No PDF engine or page key')
      const annots = await engine.call('annotations', [key])
      return annots.filter((a) => a.raw?.contents !== undefined).map((a) => ({ box: a.box, raw: a.raw }))
    })

  const waitForNotes = async (count) => {
    const started = Date.now()
    for (;;) {
      const notes = await readNotes()
      if (notes.length === count) return notes
      assert.ok(Date.now() - started < 10000, `expected ${count} notes, found ${notes.length}`)
      await page.waitForTimeout(100)
    }
  }

  /** The bounds of what's drawn in and around `box` (display points), from the engine's own rendering. */
  const inkAround = (box) =>
    page.evaluate(async (box) => {
      const engine = [...window.__pdfEngines][0]
      const key = Number(document.querySelector('.text-layer')?.dataset.key)
      const pad = 12
      const scale = 2
      const region = { x: box.x - pad, y: box.y - pad, w: box.w + 2 * pad, h: box.h + 2 * pad }
      const bitmap = await engine.call('render', [key, scale, region])
      let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity]
      for (const band of bitmap.bands) {
        let px
        if (band.data) px = new Uint8Array(band.data)
        else {
          const canvas = new OffscreenCanvas(bitmap.width, band.height)
          const g = canvas.getContext('2d')
          g.drawImage(band.image, 0, 0)
          px = g.getImageData(0, 0, bitmap.width, band.height).data
        }
        for (let i = 0; i < px.length; i += 4) {
          if (px[i] > 160 && px[i + 1] > 160 && px[i + 2] > 160) continue
          const x = (i / 4) % bitmap.width
          const y = band.y + Math.floor(i / 4 / bitmap.width)
          x0 = Math.min(x0, x)
          y0 = Math.min(y0, y)
          x1 = Math.max(x1, x + 1)
          y1 = Math.max(y1, y + 1)
        }
      }
      if (x0 === Infinity) return null
      return { x0: region.x + x0 / scale, y0: region.y + y0 / scale, x1: region.x + x1 / scale, y1: region.y + y1 / scale }
    }, box)

  const savePdf = () =>
    page.evaluate(async () => {
      const engine = [...window.__pdfEngines][0]
      const bytes = new Uint8Array(await engine.call('save', []))
      let binary = ''
      for (let i = 0; i < bytes.length; i += 8192) binary += String.fromCharCode(...bytes.subarray(i, i + 8192))
      return btoa(binary)
    }).then((b64) => Buffer.from(b64, 'base64'))

  // Where the text sits inside the box on a plain, upright page, per step.
  const baseline = new Map()

  /**
   * The note the editor shows is `expected` (display points), the saved /Rect is that box,
   * the appearance draws `text` in one run turned to read upright, and the drawn text sits
   * where it does on a plain, upright page.
   */
  const checkNote = async (doc, rotation, step, text, expected) => {
    const label = `${doc} page, ${rotation * 90} degrees, ${step}`
    const [note] = await waitForNotes(1)
    assertBox(note.box, expected, `${label}: shown box`)
    const saved = freeTextNotes(await savePdf())
    assert.equal(saved.length, 1, `${label}: expected one saved FreeText note, found ${saved.length}`)
    const [ap] = saved
    assertBox(displayOf(doc, rotation, ap.rect), expected, `${label}: saved /Rect`)
    assert.ok(ap.content.includes(`(${text}) Tj`), `${label}: note text is not drawn as a single run: ${ap.content}`)
    assert.ok(LINEAR[rotation].every((v, i) => Math.abs(ap.matrix[i] - v) < 0.001), `${label}: wrong appearance matrix ${ap.matrix}`)
    const placed = transformedBBox(ap.bbox, ap.matrix)
    assert.ok(placed.every((v, i) => Math.abs(v - ap.rect[i]) < 0.5), `${label}: appearance lands on ${placed}, not the /Rect ${ap.rect}`)
    const ink = await inkAround(expected)
    assert.ok(ink, `${label}: nothing drawn around the note`)
    const at = insets(expected, ink)
    const key = `${step}:${text === 'Rot note' ? 'first' : 'edited'}`
    if (!baseline.has(key)) baseline.set(key, at)
    const base = baseline.get(key)
    assert.ok(
      Math.abs(at.left - base.left) <= 1.5 && Math.abs(at.top - base.top) <= 1.5,
      `${label}: text drawn at ${JSON.stringify(at)} from the box's leading edges, ${JSON.stringify(base)} on a plain upright page`,
    )
    console.log(`${label}: box ${[expected.x, expected.y, expected.w, expected.h].map((v) => v.toFixed(1)).join(' ')}, matrix ${ap.matrix.map((v) => +v.toFixed(2)).join(' ')}`)
  }

  const updateNote = (raw) =>
    page.evaluate(async (raw) => {
      const engine = [...window.__pdfEngines][0]
      const key = Number(document.querySelector('.text-layer')?.dataset.key)
      await engine.call('updateAnnotation', [key, raw])
    }, raw)

  const moved = (b, dx, dy) => ({ ...b, x: b.x + dx, y: b.y + dy })
  const asRect = (b) => ({ origin: { x: b.x, y: b.y }, size: { width: b.w, height: b.h } })

  for (const doc of ['plain', 'crop', 'offset']) {
    const [l, b, r, t] = DOCS[doc].visible
    for (const rotation of [0, 1, 2, 3]) {
      await openPdf(doc)
      await rotateRight(rotation, t - b > r - l)
      await createNote('Rot note')
      const [created] = await waitForNotes(1)
      if (rotation % 2) assert.ok(created.box.w > created.box.h, `${doc} page, ${rotation * 90} degrees: the new note isn't wide (${JSON.stringify(created.box)})`)
      await checkNote(doc, rotation, 'create', 'Rot note', created.box)

      // Delete it in the editor, then undo: the note comes back with the same box, upright.
      await page.locator('.annot-hit').first().click()
      const selection = page.locator('.annot-selection')
      await selection.waitFor()
      await selection.focus()
      await page.keyboard.press('Delete')
      await waitForNotes(0)
      await page.keyboard.press('Control+z')
      await checkNote(doc, rotation, 'undo delete', 'Rot note', created.box)

      // Undo and redo the creation: redo restores the note the same way.
      await page.keyboard.press('Control+z')
      await waitForNotes(0)
      await page.keyboard.press('Control+Shift+z')
      await checkNote(doc, rotation, 'redo create', 'Rot note', created.box)

      // Moving, resizing and editing regenerate the appearance through updateAnnotation.
      let [note] = await waitForNotes(1)
      const movedBox = moved(note.box, 14, 9)
      await updateNote({ ...note.raw, rect: asRect(movedBox) })
      await checkNote(doc, rotation, 'move', 'Rot note', movedBox)

      ;[note] = await waitForNotes(1)
      const resized = { ...note.box, w: note.box.w + 12, h: note.box.h + 2 }
      await updateNote({ ...note.raw, rect: asRect(resized) })
      await checkNote(doc, rotation, 'resize', 'Rot note', resized)

      ;[note] = await waitForNotes(1)
      await updateNote({ ...note.raw, contents: `Up ${rotation}` })
      await checkNote(doc, rotation, 'edit', `Up ${rotation}`, resized)
    }
  }
  /** The only saved FreeText note, checked to draw `text` in one run with an identity /Matrix. */
  const savedUnturned = async (label, text) => {
    const saved = freeTextNotes(await savePdf())
    assert.equal(saved.length, 1, `${label}: expected one saved FreeText note, found ${saved.length}`)
    const [ap] = saved
    assert.ok(ap.content.includes(`(${text}) Tj`), `${label}: note text is not drawn as a single run: ${ap.content}`)
    assert.ok(LINEAR[0].every((v, i) => Math.abs(ap.matrix[i] - v) < 0.001), `${label}: the appearance is turned, matrix ${ap.matrix}`)
    const placed = transformedBBox(ap.bbox, ap.matrix)
    assert.ok(placed.every((v, i) => Math.abs(v - ap.rect[i]) < 0.5), `${label}: appearance lands on ${placed}, not the /Rect ${ap.rect}`)
    return ap.rect
  }

  const assertRect = (actual, expected, label) =>
    assert.ok(actual.every((v, i) => Math.abs(v - expected[i]) < 0.5), `${label}: saved /Rect ${actual}, expected ${expected}`)

  const deleteAndUndo = async () => {
    await page.locator('.annot-hit').first().click()
    const selection = page.locator('.annot-selection')
    await selection.waitFor()
    await selection.focus()
    await page.keyboard.press('Delete')
    await waitForNotes(0)
    await page.keyboard.press('Control+z')
  }

  // A note made on an upright page, then the page turned under it: deleting and undoing, and
  // moving, keep the text laid out the way it was typed, along the page. Undoing the turn
  // leaves the note as it was made.
  {
    const label = 'plain page, note made at 0 degrees'
    await openPdf('plain')
    await createNote('Rot note')
    const [created] = await waitForNotes(1)
    const rect = await savedUnturned(`${label}, create`, 'Rot note')
    await rotateRight(1, true)
    let [note] = await waitForNotes(1)
    assertBox(note.box, displayOf('plain', 1, rect), `${label}, turned right: shown box`)

    await deleteAndUndo()
    ;[note] = await waitForNotes(1)
    assertBox(note.box, displayOf('plain', 1, rect), `${label}, turned right, undo delete: shown box`)
    assertRect(await savedUnturned(`${label}, turned right, undo delete`, 'Rot note'), rect, `${label}, turned right, undo delete`)

    await page.keyboard.press('Control+z')
    await page.waitForFunction(() => {
      const r = document.querySelector('.pdf-pages .page')?.getBoundingClientRect()
      return r && r.height > r.width
    })
    ;[note] = await waitForNotes(1)
    assertBox(note.box, created.box, `${label}, turn undone: shown box`)
    assertRect(await savedUnturned(`${label}, turn undone`, 'Rot note'), rect, `${label}, turn undone`)

    await rotateRight(1, true)
    ;[note] = await waitForNotes(1)
    // A move by (14, 9) on the page turned right is (9, 14) in page space.
    await updateNote({ ...note.raw, rect: asRect(moved(note.box, 14, 9)) })
    ;[note] = await waitForNotes(1)
    const movedRect = [rect[0] + 9, rect[1] + 14, rect[2] + 9, rect[3] + 14]
    assertBox(note.box, displayOf('plain', 1, movedRect), `${label}, turned right, move: shown box`)
    assertRect(await savedUnturned(`${label}, turned right, move`, 'Rot note'), movedRect, `${label}, turned right, move`)
    console.log(`${label}: kept its layout through turning, delete and undo, and a move`)
  }

  // An imported note flagged NoRotate on a page turned in the file: PDFium draws it unturned
  // from the /Rect's top left corner, and the editor's box must match that drawing.
  {
    const label = 'NoRotate note on a page turned 90 degrees'
    await openPdf('fixed')
    const inkMatches = async (box, step, tolerance) => {
      const ink = await inkAround(box)
      assert.ok(ink, `${label}, ${step}: nothing drawn around the note`)
      const drawn = { x: ink.x0, y: ink.y0, w: ink.x1 - ink.x0, h: ink.y1 - ink.y0 }
      if (tolerance) assertBox(drawn, box, `${label}, ${step}: drawn box`, tolerance)
      else {
        assert.ok(ink.x0 >= box.x - 1 && ink.y0 >= box.y - 1 && ink.x1 <= box.x + box.w + 1 && ink.y1 <= box.y + box.h + 1, `${label}, ${step}: drawn at ${JSON.stringify(ink)}, outside the box ${JSON.stringify(box)}`)
      }
    }
    let [note] = await waitForNotes(1)
    assertBox(note.box, FIXED_BOX, `${label}, open: shown box`)
    await inkMatches(FIXED_BOX, 'open', 1.5)

    await deleteAndUndo()
    ;[note] = await waitForNotes(1)
    assertBox(note.box, FIXED_BOX, `${label}, undo delete: shown box`)
    assertRect(await savedUnturned(`${label}, undo delete`, 'Fixed note'), FIXED_RECT, `${label}, undo delete`)
    await inkMatches(FIXED_BOX, 'undo delete')

    const movedBox = moved(FIXED_BOX, 14, 9)
    await updateNote({ ...note.raw, rect: asRect(movedBox) })
    ;[note] = await waitForNotes(1)
    assertBox(note.box, movedBox, `${label}, move: shown box`)
    const [x1, y1, x2, y2] = FIXED_RECT
    assertRect(await savedUnturned(`${label}, move`, 'Fixed note'), [x1 + 9, y1 + 14, x2 + 9, y2 + 14], `${label}, move`)
    await inkMatches(movedBox, 'move')
    console.log(`${label}: box matches the drawing through delete, undo and a move`)
  }

  // An imported callout on a turned page: its leader line /CL stays in page space, so its
  // appearance isn't turned. Deleting and undoing, and editing, keep the leader drawn.
  {
    const label = 'callout on a page turned 90 degrees'
    await openPdf('callout')
    const leaderDrawn = async (step) => {
      const [x, y] = toDisplay('callout', 1, CALLOUT_LINE[0], CALLOUT_LINE[1])
      assert.ok(await inkAround({ x: x - 3, y: y - 3, w: 6, h: 6 }), `${label}, ${step}: the leader line isn't drawn at its tip`)
      const saved = freeTextNotes(await savePdf())
      assert.equal(saved.length, 1, `${label}, ${step}: expected one saved FreeText note, found ${saved.length}`)
      assert.ok(saved[0].cl && CALLOUT_LINE.every((v, i) => Math.abs(saved[0].cl[i] - v) < 0.5), `${label}, ${step}: /CL is ${saved[0].cl}`)
    }
    let [note] = await waitForNotes(1)
    await leaderDrawn('open')
    await deleteAndUndo()
    ;[note] = await waitForNotes(1)
    await leaderDrawn('undo delete')
    await updateNote({ ...note.raw, contents: 'Callout 2' })
    await waitForNotes(1)
    await leaderDrawn('edit')
    console.log(`${label}: kept its leader line through delete, undo and an edit`)
  }

  // An imported note drawn with the Multiply blend mode on a turned page keeps it when its
  // appearance is regenerated. Writan didn't turn it, so it's redrawn along the page, as on main.
  {
    const label = 'Multiply note on a page turned 90 degrees'
    await openPdf('multiply')
    const checkBlend = async (step, text, turns = 0) => {
      const [note] = await waitForNotes(1)
      assert.equal(note.raw.blendMode, 1, `${label}, ${step}: blend mode is ${note.raw.blendMode}, not Multiply`)
      const [ap] = freeTextNotes(await savePdf())
      assert.ok(ap.content.includes(`(${text}) Tj`), `${label}, ${step}: note text is not drawn as a single run: ${ap.content}`)
      assert.ok(LINEAR[turns].every((v, i) => Math.abs(ap.matrix[i] - v) < 0.001), `${label}, ${step}: wrong appearance matrix ${ap.matrix}`)
      return note
    }
    let note = await checkBlend('open', 'Blend note', 1)
    await deleteAndUndo()
    note = await checkBlend('undo delete', 'Blend note')
    await updateNote({ ...note.raw, contents: 'Blend 2' })
    note = await checkBlend('edit', 'Blend 2')
    await updateNote({ ...note.raw, rect: asRect(moved(note.box, 14, 9)) })
    await checkBlend('move', 'Blend 2')
    console.log(`${label}: kept Multiply through delete, undo, an edit and a move`)
  }

  // An imported note on an upright page whose /Matrix turns a quarter turn while its content
  // turns the text back with cm. Writan didn't turn it, so deleting and undoing, and moving it,
  // leave it to embedpdf as on main: one line of text along the page.
  {
    const label = 'upright page, imported note turned twice'
    await openPdf('upright')
    const box = displayOf('upright', 0, UPRIGHT_RECT)
    const checkLine = async (step, expected) => {
      const [note] = await waitForNotes(1)
      assertBox(note.box, expected, `${label}, ${step}: shown box`)
      const saved = freeTextNotes(await savePdf())
      assert.equal(saved.length, 1, `${label}, ${step}: expected one saved FreeText note, found ${saved.length}`)
      const [ap] = saved
      assertBox(displayOf('upright', 0, ap.rect), expected, `${label}, ${step}: saved /Rect`)
      assert.equal(ap.content.match(/Tj/g)?.length, 1, `${label}, ${step}: note text is not drawn as a single run: ${ap.content}`)
      assert.ok(ap.content.includes('(Upright note) Tj'), `${label}, ${step}: note text is not drawn as a single run: ${ap.content}`)
      const ink = await inkAround(expected)
      assert.ok(ink, `${label}, ${step}: nothing drawn around the note`)
      assert.ok(ink.x1 - ink.x0 > 3 * (ink.y1 - ink.y0), `${label}, ${step}: the text isn't one horizontal line, drawn at ${JSON.stringify(ink)}`)
      return note
    }
    await checkLine('open', box)
    await deleteAndUndo()
    const note = await checkLine('undo delete', box)
    const movedBox = moved(box, 14, 9)
    await updateNote({ ...note.raw, rect: asRect(movedBox) })
    await checkLine('move', movedBox)
    console.log(`${label}: stayed one horizontal line through delete, undo and a move`)
  }

  assert.deepEqual(errors, [])
  console.log(`pdf-rotate-note: ${kind} passed`)
} finally {
  await browser.close()
}
