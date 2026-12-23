// Page selection follows the page you go to: after rotating page 2 and moving it up, the moved
// page is current, clicking a thumbnail makes its page current, and "Extract page as PDF…" writes
// the page you clicked. The outline leads to the pages where they are now, without a deleted one.
// Runs against a VITE_TEST_HOOKS build with a faked Tauri backend.
//   node tests/stress/native/pdf-page-select.mjs http://localhost:4173/ [chromium|webkit]
import assert from 'node:assert/strict'
import { inflateSync } from 'node:zlib'
import * as pw from 'playwright'
import { acquireBrowser } from '../ui/harness.mjs'

const url = process.argv[2] ?? 'http://localhost:4173/'
const kind = process.argv[3] ?? 'chromium'

function threePagePdf() {
  const labels = ['Page one', 'Page two', 'Page three']
  const font = 3 + labels.length * 2
  const objects = [
    `<< /Type /Catalog /Pages 2 0 R /Outlines ${font + 1} 0 R >>`,
    `<< /Type /Pages /Kids [${labels.map((_, i) => `${3 + i * 2} 0 R`).join(' ')}] /Count ${labels.length} >>`,
  ]
  for (const [i, label] of labels.entries()) {
    const s = `BT /F1 24 Tf 72 700 Td (${label}) Tj ET`
    objects.push(`<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 ${font} 0 R >> >> /Contents ${4 + i * 2} 0 R >>`)
    objects.push(`<< /Length ${s.length} >>\nstream\n${s}\nendstream`)
  }
  objects.push('<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>')
  // One, Two, Three with Under three in it, which leads to page one.
  const [root, one, two, three, under] = [1, 2, 3, 4, 5].map((k) => font + k)
  objects.push(`<< /Type /Outlines /First ${one} 0 R /Last ${three} 0 R /Count 4 >>`)
  objects.push(`<< /Title (One) /Parent ${root} 0 R /Next ${two} 0 R /Dest [3 0 R /Fit] >>`)
  objects.push(`<< /Title (Two) /Parent ${root} 0 R /Prev ${one} 0 R /Next ${three} 0 R /Dest [5 0 R /Fit] >>`)
  objects.push(`<< /Title (Three) /Parent ${root} 0 R /Prev ${two} 0 R /First ${under} 0 R /Last ${under} 0 R /Count 1 /Dest [7 0 R /Fit] >>`)
  objects.push(`<< /Title (Under three) /Parent ${three} 0 R /Dest [3 0 R /Fit] >>`)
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

/** The text of a PDF's streams, inflated where they're compressed. */
function streams(pdf) {
  return [...pdf.matchAll(/stream\r?\n([\s\S]*?)endstream/g)]
    .map((m) => {
      try {
        return inflateSync(Buffer.from(m[1], 'latin1')).toString('latin1')
      } catch {
        return m[1]
      }
    })
    .join('\n')
}

const browser = kind === 'chromium' && process.env.WRITAN_BROWSER_CDP ? await acquireBrowser({ engine: 'chromium' }) : await pw[kind].launch()
try {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } })
  page.setDefaultTimeout(20000)
  const errors = []
  page.on('pageerror', (e) => errors.push(e.message))
  await page.addInitScript((b64) => {
    localStorage.setItem('workspace.setupDone', '2')
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 1, kinds: {} }, history: false }))
    const bin = atob(b64)
    const files = new Map([['/docs/three.pdf', { bytes: Uint8Array.from(bin, (c) => c.charCodeAt(0)), mtime: 1000 }]])
    let cb = 0
    let opened = false
    window.__fake = { files, writes: [], saveAnswer: null }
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
            return [{ path: '/docs/three.pdf' }]
          }
          case 'plugin:dialog|save':
            return window.__fake.saveAnswer
          case 'plugin:event|listen':
            return ++cb
          case 'installed_plugins': case 'history_list': case 'list_dir': case 'walk_dir':
            return []
          default:
            return null
        }
      },
    }
  }, threePagePdf().toString('base64'))
  await page.goto(url)
  await page.waitForFunction(() => {
    const s = window.__workspace?.useWorkspace.getState()
    if (!s || s.tabs[0]?.kind !== 'pdf') return false
    if (!s.leftOpen.pdf) s.toggleLeft('pdf')
    if (!s.rightOpen.pdf) s.toggleRight('pdf')
    return !!window.__workspace.getEditor(s.activeId)
  })

  const thumb = (n) => page.locator(`.thumb[data-page="${n}"]`)
  const pageNumber = page.getByRole('textbox', { name: 'Page number' })
  const expectCurrent = async (n, step, total = 3) => {
    await thumb(n).and(page.locator('.active')).waitFor({ timeout: 5000 })
    assert.equal(await pageNumber.inputValue(), String(n), `${step}: wrong page number in the footer`)
    await page.locator('.canvas-bar').getByText(`/ ${total}`, { exact: true }).waitFor({ timeout: 5000 })
  }

  await thumb(2).waitFor()
  await thumb(2).click()
  await expectCurrent(2, 'clicking thumbnail 2')
  await page.getByRole('button', { name: 'Rotate right' }).click()
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs[0].dirty)
  await page.getByRole('button', { name: 'Move up' }).click()
  await expectCurrent(1, 'moving the rotated page up')
  await thumb(2).click()
  await expectCurrent(2, 'clicking thumbnail 2 after the move')
  await thumb(1).click()
  await expectCurrent(1, 'clicking thumbnail 1 after the move')

  await page.evaluate(() => (window.__fake.saveAnswer = '/docs/extracted.pdf'))
  await page.getByRole('button', { name: 'Extract', exact: true }).click()
  await page.waitForFunction(() => window.__fake.writes.includes('/docs/extracted.pdf'))
  const extracted = Buffer.from(await page.evaluate(() => btoa(String.fromCharCode(...window.__fake.files.get('/docs/extracted.pdf').bytes))), 'base64').toString('latin1')
  assert.match(extracted, /\/Rotate\s+90\b/, 'the extracted page is not the rotated page that was clicked')
  assert.match(streams(extracted), /\(Page two\)/, 'the extracted page is not "Page two"')

  await pageNumber.fill('1.5')
  await pageNumber.press('Enter')
  await expectCurrent(1, 'entering a fractional page number')
  assert.equal(await pageNumber.inputValue(), '1', 'the page number field kept the rejected value')

  await thumb(3).click()
  await expectCurrent(3, 'clicking thumbnail 3')
  await thumb(3).click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Delete page' }).click()
  await expectCurrent(2, 'deleting the last page', 2)

  // Page two is first by now, and page one second.
  const bookmarks = (titles, step) =>
    page.waitForFunction((titles) => [...document.querySelectorAll('.outline-item .label')].map((l) => l.textContent).join() === titles, titles).catch(async () => {
      assert.equal((await page.locator('.outline-item .label').allTextContents()).join(), titles, step)
    })
  const follow = async (title, n, step) => {
    await page.locator('.outline-item').getByText(title, { exact: true }).click()
    await page.waitForFunction((n) => document.querySelector('.canvas-bar input').value === n, String(n)).catch(async () => assert.equal(await pageNumber.inputValue(), String(n), step))
  }
  const side = (name) => page.getByRole('radio', { name }).or(page.getByRole('tab', { name })).or(page.getByRole('button', { name, exact: true })).first().click()
  await side('Outline')
  await bookmarks('One,Two,Under three', 'the bookmark of the deleted page is gone, and what was under it stays')
  await follow('Two', 1, 'a bookmark to a page that moved')
  await follow('Under three', 2, 'the one that moved up')
  await page.getByRole('button', { name: /^Undo/ }).click()
  await bookmarks('One,Two,Three,Under three', 'undo brings the bookmark back')
  await follow('Three', 3, 'and it leads to its page')
  await page.getByRole('button', { name: /^Redo/ }).click()
  await bookmarks('One,Two,Under three', 'redo takes it out again')

  assert.deepEqual(errors, [])
  console.log(`pdf-page-select: ${kind} passed move, thumbnail clicks, extract, page number, and delete`)
} finally {
  await browser.close()
}
