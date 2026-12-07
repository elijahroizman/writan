// A text note added on a rotated page: the saved FreeText annotation must paint its text
// along the box the user saw, not wrapped into slivers and clipped. The appearance stream
// must draw the note in one run (rotated into place via its /Matrix), not one Tj per wrap.
// Runs against a VITE_TEST_HOOKS build.
//   node tests/stress/native/pdf-rotate-note.mjs http://localhost:4173/ [chromium|webkit]
import assert from 'node:assert/strict'
import * as pw from 'playwright'
import zlib from 'node:zlib'

const url = process.argv[2] ?? 'http://localhost:4173/'
const kind = process.argv[3] ?? 'chromium'

/** One landscape page with a line of text; fake Tauri keeps the file in memory. */
function onePagePdf() {
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>',
    '<< /Length 37 >>\nstream\nBT /F1 24 Tf 72 700 Td (Some words) Tj ET\nendstream',
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
  ]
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

/** Decompressed appearance streams of every FreeText annotation in a saved file. */
function freeTextAppearances(pdf) {
  const text = pdf.toString('latin1')
  const aps = []
  for (const m of text.matchAll(/\/AP\s*<<\s*\/N\s+(\d+)\s+0\s+R[\s\S]{0,400}?\/Subtype\s*\/FreeText/g)) {
    const obj = new RegExp(`${m[1]} 0 obj([\\s\\S]*?)stream\\r?\\n`).exec(text)
    const length = obj && Number(/\/Length\s+(\d+)/.exec(obj[1])?.[1])
    if (obj && length) {
      const start = obj.index + obj[0].length
      aps.push({ dict: obj[1], content: zlib.inflateSync(Buffer.from(text.slice(start, start + length), 'latin1')).toString('latin1') })
    }
  }
  return aps
}

function appearanceMatrix(dict) {
  const m = /\/Matrix\s*\[([^\]]+)\]/.exec(dict)
  return m ? m[1].trim().split(/\s+/).map(Number) : null
}

function assertUpright(ap, text, matrix, label) {
  assert.ok(ap.content.includes(`(${text}) Tj`), `${label}: note text is not drawn as a single run: ${ap.content}`)
  const actual = appearanceMatrix(ap.dict)
  assert.ok(actual && matrix.every((v, i) => Math.abs(actual[i] - v) < 0.001), `${label}: wrong appearance matrix ${actual} in ${ap.dict}`)
}

const browser = await pw[kind].launch()
try {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } })
  page.setDefaultTimeout(20000)
  const errors = []
  page.on('pageerror', (e) => errors.push(e.message))
  await page.addInitScript((b64) => {
    localStorage.setItem('workspace.setupDone', '2')
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 1, kinds: {} }, history: false }))
    const bin = atob(b64)
    const files = new Map([['/docs/rot.pdf', { bytes: Uint8Array.from(bin, (c) => c.charCodeAt(0)), mtime: 1000 }]])
    let cb = 0
    let opened = false
    window.__fake = { files, writes: [] }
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
  }, onePagePdf().toString('base64'))
  const openPdf = async () => {
    await page.goto(url)
    await page.waitForFunction(() => {
      const s = window.__workspace?.useWorkspace.getState()
      return s && s.tabs[0]?.kind === 'pdf' && !!window.__workspace.getEditor(s.activeId)
    })
  }

  const rotateRight = async (times) => {
    for (let i = 0; i < times; i++) {
      await page.getByRole('button', { name: 'Rotate right', exact: true }).click()
      await page.waitForFunction((landscape) => {
        const el = document.querySelector('.pdf-pages .page')
        if (!el) return false
        const r = el.getBoundingClientRect()
        return landscape ? r.width > r.height : r.height > r.width
      }, (i + 1) % 2 === 1)
      await page.waitForTimeout(200)
    }
  }

  // Add a text note with the Text tool, after the page has reached the tested rotation.
  const createNote = async () => {
    await page.getByRole('button', { name: 'Text', exact: true }).click()
    const layer = page.locator('.tool-layer.text').first()
    await layer.waitFor()
    const box = await layer.boundingBox()
    await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2)
    const draft = page.locator('.text-draft')
    await draft.waitFor()
    await draft.click()
    await page.keyboard.insertText('Rot note')
    // Leaving the draft saves the note.
    await page.getByRole('button', { name: 'Select', exact: true }).click()
    await page.waitForFunction(() => !document.querySelector('.text-draft'))
    await page.waitForTimeout(500)
  }

  const savePdf = async () => {
    const saved = await page.evaluate(async () => {
      const s = window.__workspace.useWorkspace.getState()
      await s.save(s.activeId, { to: '/saved/rot-note.pdf', quiet: true })
      const f = window.__fake.files.get('/saved/rot-note.pdf')
      return f ? btoa(String.fromCharCode(...f.bytes)) : null
    })
    assert.ok(saved, 'the note was not saved')
    return Buffer.from(saved, 'base64')
  }

  // Moving, resizing and editing regenerate the appearance through updateAnnotation. Check each
  // at every quarter turn: the text stays in one upright run, rotated into place by /Matrix.
  const matrices = {
    1: [0, 1, -1, 0],
    2: [-1, 0, 0, -1],
    3: [0, -1, 1, 0],
  }
  for (const rotation of [1, 2, 3]) {
    await openPdf()
    await rotateRight(rotation)
    await createNote()

    const pdf = await savePdf()
    const aps = freeTextAppearances(pdf)
    assert.equal(aps.length, 1, `expected one FreeText annot, found ${aps.length}`)
    if (rotation === 1) console.log(`saved FreeText /AP: ${aps[0].content.replace(/\n/g, ' | ')}`)
    // The text must be painted as one run; the buggy version wrapped it into ~2-letter lines.
    assertUpright(aps[0], 'Rot note', matrices[rotation], `created at ${rotation * 90} degrees`)

    let noteText = 'Rot note'
    for (const action of ['move', 'resize', 'edit']) {
      if (action === 'edit') noteText = `Up ${rotation}`
      const updated = await page.evaluate(async ({ action, text }) => {
        const engine = [...window.__pdfEngines][0]
        const key = Number(document.querySelector('.text-layer')?.dataset.key)
        if (!engine || !Number.isFinite(key)) throw new Error('No PDF engine or page key')
        const annots = await engine.call('annotations', [key])
        const item = annots.find((annot) => annot.raw?.contents !== undefined)
        if (!item) throw new Error('No FreeText annotation')
        const before = item.raw
        const after = {
          ...before,
          rect: {
            origin: { ...before.rect.origin },
            size: { ...before.rect.size },
          },
        }
        if (action === 'move') {
          after.rect.origin.x += 14
          after.rect.origin.y += 9
        } else if (action === 'resize') {
          after.rect.size.width += 12
          after.rect.size.height += 2
        } else {
          after.contents = text
        }
        await engine.call('updateAnnotation', [key, after])
        const bytes = new Uint8Array(await engine.call('save', []))
        let binary = ''
        for (let i = 0; i < bytes.length; i += 8192) binary += String.fromCharCode(...bytes.subarray(i, i + 8192))
        return btoa(binary)
      }, { action, text: noteText })
      const updatedPdf = Buffer.from(updated, 'base64')
      const updatedAps = freeTextAppearances(updatedPdf)
      assert.equal(updatedAps.length, 1, `expected one FreeText annot after ${action} at ${rotation * 90} degrees, found ${updatedAps.length}`)
      assertUpright(updatedAps[0], noteText, matrices[rotation], `${action} at ${rotation * 90} degrees`)
      console.log(`${action} at ${rotation * 90} degrees: matrix ${appearanceMatrix(updatedAps[0].dict)?.join(' ')}`)
    }
  }
  assert.deepEqual(errors, [])
  console.log(`pdf-rotate-note: ${kind} passed`)
} finally {
  await browser.close()
}
