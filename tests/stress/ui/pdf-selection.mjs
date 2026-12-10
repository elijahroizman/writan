// PDF text selection follows the glyphs PDFium reports, in reading order: two columns drawn right
// column first, a word broken across lines, a sentence that runs onto the next page, a page turned
// with /Rotate, and a scan's invisible text layer. Clicks pick a word, a line or a paragraph;
// Shift-click and Shift-arrow extend; copying gives clean text; the current search match is the
// selection; and the Highlight tool writes Highlight annotations whose quads sit on the glyphs,
// which survive saving and opening the file again.
import assert from 'node:assert/strict'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, done, TMP } from './harness.mjs'

const esc = (s) => s.replace(/[\\()]/g, (c) => `\\${c}`)
const text = (font, size, x, y, s, extra = '') => `BT ${extra}/${font} ${size} Tf ${x} ${y} Td (${esc(s)}) Tj ET`

const LEFT = [
  'Columns are read from the top of the left one',
  'to its foot before the right one starts, and a',
  'word broken at the end of a line is put back to-',
  'gether when it is copied out of the page.',
]
const RIGHT = ['The right column follows the left one, and', 'nothing from the title or the page number gets', 'into a selection that only crosses the columns, and']
const NEXT = ['continues on the next page without a break.', 'A second sentence ends the page.']
const TURNED = ['Turned page text reads across the screen', 'and copies the way it reads.']
const SCANNED = [
  ['Scanned', 'pages', 'keep', 'their', 'words', 'in', 'an', 'invisible', 'layer'],
  ['that', 'selection', 'reads', 'too.'],
]
const ys = [680, 666, 652, 638]

function pdf() {
  const pages = []
  // Right column first, then the left, then the title and page number: the order on the page,
  // not in the file, decides what's read first.
  pages.push({
    content: [
      ...RIGHT.map((s, i) => text('F1', 10, 330, ys[i], s)),
      ...LEFT.map((s, i) => text('F1', 10, 72, ys[i], s)),
      text('F2', 16, 200, 730, 'Reading order test'),
      text('F1', 9, 303, 40, '1'),
    ],
  })
  pages.push({ content: NEXT.map((s, i) => text('F1', 10, 72, 720 - i * 14, s)) })
  // Turned a quarter clockwise by /Rotate; the text is drawn turned back, so it reads upright.
  pages.push({ rotate: 90, content: TURNED.map((s, i) => `BT /F1 12 Tf 0 1 -1 0 ${100 + i * 16} 72 Tm (${esc(s)}) Tj ET`) })
  // A scan's text layer: a picture's stand-in, and invisible words one by one, stretched to fit.
  // Times-Roman's widths (thousandths of the size) for the letters used, to put a gap between words.
  const TIMES = { S: 556, a: 444, b: 500, c: 444, d: 500, e: 444, f: 333, g: 500, h: 500, i: 278, j: 278, k: 500, l: 278, m: 778, n: 500, o: 500, p: 500, q: 500, r: 333, s: 389, t: 278, u: 500, v: 500, w: 722, x: 500, y: 500, z: 444, '.': 250 }
  const words = SCANNED.flatMap((line, li) => {
    let x = 72
    return line.map((w) => {
      const op = `BT 3 Tr /F3 1 Tf 11 0 0 11 ${x} ${700 - li * 16} Tm (${esc(w)}) Tj ET`
      x += ([...w].reduce((sum, c) => sum + TIMES[c], 0) / 1000) * 11 + 3.5
      return op
    })
  })
  pages.push({ content: ['0.9 g 36 36 540 720 re f', '0 g', ...words] })
  // Characters beyond U+FFFF, given as /ActualText, which PDFium's text leaves out: one span over
  // two text objects, and one whose text holds a space.
  pages.push({
    content: [
      text('F1', 12, 72, 700, 'Hello '),
      '/Span << /ActualText <FEFFD83DDE00> >> BDC',
      text('F1', 12, 106, 700, '?'),
      text('F1', 12, 113, 700, '?'),
      'EMC',
      text('F1', 12, 120, 700, ' world'),
      '/Span << /ActualText <FEFFD83DDE000020006F006B> >> BDC',
      text('F1', 12, 72, 680, '? ok'),
      'EMC',
    ],
  })

  const objects = ['<< /Type /Catalog /Pages 2 0 R >>', null, '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>', '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>', '<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman >>']
  const kids = []
  for (const p of pages) {
    const stream = p.content.join('\n')
    objects.push(`<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`)
    const contents = objects.length
    objects.push(`<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792]${p.rotate ? ` /Rotate ${p.rotate}` : ''} /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R >> >> /Contents ${contents} 0 R >>`)
    kids.push(`${objects.length} 0 R`)
  }
  objects[1] = `<< /Type /Pages /Kids [${kids.join(' ')}] /Count ${kids.length} >>`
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

const file = join(TMP, 'pdf-selection.pdf')
const { browser, page, logs } = await launch({ viewport: { width: 1300, height: 1000 } })
await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
try {
  writeFileSync(file, pdf())
  await start(page)
  await open(page, file)
  await page.waitForSelector('.page[data-page-number="1"] .text-layer[data-ready]', { timeout: 30000 })

  /** A point on page `n` (1-based) given in PDF points from its bottom-left, as the file has it. */
  const at = async (n, x, y, { rotate = 0 } = {}) => {
    // Pages far from the view aren't on the page yet: scroll towards them until one is, then to it.
    for (let i = 0; i < 20; i++) {
      const done = await page.evaluate((n) => {
        const scroller = document.querySelector('.pdf-container')
        const el = document.querySelector(`.page[data-page-number="${n}"]`)
        if (!el) {
          const shown = [...document.querySelectorAll('.page')].map((p) => Number(p.dataset.pageNumber))
          scroller.scrollTop += (Math.min(...shown) > n ? -1 : 1) * scroller.clientHeight * 0.8
          return false
        }
        const view = scroller.getBoundingClientRect()
        const r = el.getBoundingClientRect()
        if (r.top < view.top || r.bottom > view.bottom) el.scrollIntoView({ block: 'center' })
        // The turned page is wider than the view: show its left edge.
        scroller.scrollLeft = 0
        return true
      }, n)
      if (done) break
      await page.waitForTimeout(100)
    }
    await page.waitForSelector(`.page[data-page-number="${n}"] .text-layer[data-ready]`)
    const r = await page.locator(`.page[data-page-number="${n}"]`).boundingBox()
    if (rotate === 90) {
      const u = r.width / 792
      return { x: r.x + y * u, y: r.y + x * u }
    }
    const u = r.width / 612
    return { x: r.x + x * u, y: r.y + (792 - y) * u }
  }
  const copy = async () => {
    await page.evaluate(() => navigator.clipboard.writeText('-'))
    await page.keyboard.press('ControlOrMeta+c')
    await page.waitForFunction(() => navigator.clipboard.readText().then((t) => t !== '-'), null, { timeout: 3000 }).catch(() => {})
    return page.evaluate(() => navigator.clipboard.readText())
  }
  const drag = async (a, b) => {
    await page.mouse.move(a.x, a.y)
    await page.mouse.down()
    await page.mouse.move(b.x, b.y, { steps: 10 })
    await page.mouse.up()
  }
  // Points in the middle of a line's height (10pt Helvetica: about 3 below the baseline to 9 above).
  const mid = 3

  // A drag down the left column takes it whole, in one paragraph, with the broken word mended.
  await drag(await at(1, 60, ys[0] + mid), await at(1, 300, ys[3] + mid))
  assert.equal(await copy(), 'Columns are read from the top of the left one to its foot before the right one starts, and a word broken at the end of a line is put back together when it is copied out of the page.')

  // From the middle of the left column into the right: the rest of the left, then the top of the
  // right, and nothing from the title or the page number.
  await drag(await at(1, 160, ys[2] + mid), await at(1, 400, ys[0] + mid))
  let got = await copy()
  assert.ok(got.startsWith('the end of a line is put back together') || got.startsWith('end of a line is put back together'), JSON.stringify(got))
  assert.ok(/page\.\nThe right/.test(got) && !/Reading order|\b1\b/.test(got), JSON.stringify(got))

  // A press in the gutter beside a line starts at that line's end.
  await drag(await at(1, 290, ys[1] + mid), await at(1, 140, ys[2] + mid))
  got = await copy()
  assert.ok(got.startsWith('word broken') && !got.includes('starts'), JSON.stringify(got))

  // Double-click: a word. Triple: a line. Four times: the paragraph.
  const word = await at(1, 88, ys[1] + mid)
  await page.mouse.click(word.x, word.y, { clickCount: 2 })
  assert.equal(await copy(), 'its')
  await page.mouse.click(word.x, word.y, { clickCount: 3 })
  assert.equal(await copy(), LEFT[1])
  await page.mouse.click(word.x, word.y, { clickCount: 4 })
  assert.ok((await copy()).startsWith('Columns are read') && (await copy()).endsWith('out of the page.'))

  // Shift-click moves the far end; Shift-Right adds a letter.
  const left = await at(1, 72, ys[0] + mid)
  await page.mouse.click(left.x, left.y)
  const shiftAt = await at(1, 110.5, ys[0] + mid)
  await page.keyboard.down('Shift')
  await page.mouse.click(shiftAt.x, shiftAt.y)
  await page.keyboard.up('Shift')
  assert.equal(await copy(), 'Columns')
  await page.keyboard.press('Shift+ArrowRight')
  await page.keyboard.press('Shift+ArrowRight')
  await page.keyboard.press('Shift+ArrowRight')
  assert.equal(await copy(), 'Columns ar')

  // Shift-Down from the right column's last line goes to the page number, then on to the next
  // page, where the sentence runs on.
  const last = await at(1, 330, ys[2] + mid)
  await page.mouse.click(last.x, last.y, { clickCount: 3 })
  await page.keyboard.press('Shift+ArrowDown')
  assert.equal(await copy(), `${RIGHT[2]}\n1`)
  await page.keyboard.press('Shift+ArrowDown')
  got = await copy()
  assert.ok(got.startsWith(`${RIGHT[2]}\n1 continues on the next page`), JSON.stringify(got))
  await page.keyboard.press('Shift+ArrowUp')
  assert.equal(await copy(), `${RIGHT[2]}\n1`)

  // The current search match is the selection.
  await page.keyboard.press('ControlOrMeta+f')
  await page.locator('.find-bar input').fill('foot before')
  await page.waitForFunction(() => /^1 of 1$/.test(document.querySelector('.find-bar .count')?.textContent ?? ''))
  await page.waitForSelector('.search-hit.current')
  await page.keyboard.press('Escape')
  await page.locator('.pdf-container').focus()
  assert.equal(await copy(), 'foot before')

  // A turned page: a drag along its first line.
  await drag(await at(3, 100 - mid, 60, { rotate: 90 }), await at(3, 100 - mid, 330, { rotate: 90 }))
  assert.equal(await copy(), TURNED[0])

  // A scan's invisible words, two lines of them.
  await drag(await at(4, 60, 700 + mid), await at(4, 200, 684 + mid))
  assert.equal(await copy(), SCANNED.flat().join(' '))

  // Recovered characters copy once each, with their spaces, and search finds them.
  const emoji = await at(5, 80, 703)
  await page.mouse.click(emoji.x, emoji.y, { clickCount: 3 })
  assert.equal(await copy(), 'Hello 😀 world')
  const spaced = await at(5, 80, 683)
  await page.mouse.click(spaced.x, spaced.y, { clickCount: 3 })
  assert.equal(await copy(), '😀 ok')
  await page.keyboard.press('ControlOrMeta+f')
  await page.locator('.find-bar input').fill('😀')
  await page.waitForFunction(() => /^\d+ of 2$/.test(document.querySelector('.find-bar .count')?.textContent ?? ''))
  await page.locator('.find-bar input').fill('Hello 😀 world')
  await page.waitForFunction(() => /^1 of 1$/.test(document.querySelector('.find-bar .count')?.textContent ?? ''))
  await page.keyboard.press('Escape')
  await page.locator('.pdf-container').focus()

  // The Highlight tool: a line of the left column, and the turned page's first line. (Picking it
  // with text selected would highlight that text, so Escape drops the selection first.)
  await page.keyboard.press('Escape')
  assert.equal(await page.locator('.text-selected').count(), 0, 'Escape drops the selection')
  await page.getByRole('button', { name: 'Highlight', exact: true }).click()
  await drag(await at(1, 60, ys[1] + mid), await at(1, 300, ys[1] + mid))
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs[0].dirty)
  await drag(await at(3, 100 - mid, 60, { rotate: 90 }), await at(3, 100 - mid, 330, { rotate: 90 }))
  await page.waitForTimeout(300)
  assert.equal(await page.locator('.text-selected').count(), 0, 'highlighting drops the selection')
  const saved = join(TMP, 'pdf-selection-saved.pdf')
  await page.evaluate(async (to) => {
    if (!(await window.__workspace.useWorkspace.getState().save(undefined, { to, quiet: true }))) throw new Error('not saved')
  }, saved)
  const bytes = Buffer.from(await page.evaluate((p) => btoa(String.fromCharCode(...window.__fake.files.get(p))), saved), 'base64')
  const raw = bytes.toString('latin1')
  assert.equal([...raw.matchAll(/\/Subtype\s*\/Highlight\b/g)].length, 2, 'two highlights')
  const quads = [...raw.matchAll(/\/QuadPoints\s*\[([^\]]*)\]/g)].map((m) => m[1].trim().split(/\s+/).map(Number))
  const xsOf = (q) => q.filter((_, i) => i % 2 === 0)
  const ysOf = (q) => q.filter((_, i) => i % 2 === 1)
  // Line 2 of the left column: from x 72 to its end, the height of 10pt type around baseline 666.
  const flat = quads.find((q) => Math.min(...ysOf(q)) > 600)
  assert.ok(flat, `a quad on page 1: ${JSON.stringify(quads)}`)
  assert.ok(Math.abs(Math.min(...xsOf(flat)) - 72) < 1.5 && Math.max(...xsOf(flat)) < 300 && Math.max(...xsOf(flat)) > 250, `x ${xsOf(flat)}`)
  assert.ok(Math.min(...ysOf(flat)) > 662 && Math.min(...ysOf(flat)) < 666 && Math.max(...ysOf(flat)) > 673 && Math.max(...ysOf(flat)) < 678, `y ${ysOf(flat)}`)
  // On the turned page, in the file's own space: across x 100 (the baseline), along y from 72.
  const turned = quads.find((q) => Math.min(...ysOf(q)) < 100)
  assert.ok(turned, `a quad on page 3: ${JSON.stringify(quads)}`)
  assert.ok(Math.min(...xsOf(turned)) > 88 && Math.max(...xsOf(turned)) < 105 && Math.abs(Math.min(...ysOf(turned)) - 72) < 1.5, `turned ${turned}`)

  // Opened again, the highlights are there for any reader.
  await page.waitForFunction(() => window.__loadPdfOcrTestApi)
  const kinds = await page.evaluate(async (b64) => {
    const { PdfEngine } = await window.__loadPdfOcrTestApi()
    const engine = await PdfEngine.create()
    try {
      const { pages } = await engine.call('open', [Uint8Array.from(atob(b64), (c) => c.charCodeAt(0)).buffer, ''])
      const out = []
      for (const p of pages) out.push((await engine.call('annotations', [p.key])).map((a) => a.type))
      return out
    } finally {
      engine.destroy()
    }
  }, bytes.toString('base64'))
  assert.deepEqual(kinds, [[9], [], [9], [], []], 'one Highlight annotation on pages 1 and 3')

  // The selection stays on its glyphs at another zoom.
  await page.getByRole('button', { name: 'Select', exact: true }).click()
  await drag(await at(1, 60, ys[0] + mid), await at(1, 300, ys[0] + mid))
  const share = () =>
    page.evaluate(() => {
      const box = document.querySelector('.text-selected').getBoundingClientRect()
      const pg = document.querySelector('.page[data-page-number="1"]').getBoundingClientRect()
      return [(box.left - pg.left) / pg.width, (box.top - pg.top) / pg.height, box.width / pg.width, box.height / pg.height]
    })
  const before = await share()
  await page.getByRole('button', { name: /zoom in/i }).first().click()
  await page.getByRole('button', { name: /zoom in/i }).first().click()
  await page.waitForTimeout(300)
  const after = await share()
  before.forEach((v, i) => assert.ok(Math.abs(v - after[i]) < 0.002, `zoom moved the selection: ${before} → ${after}`))
  console.log('PASS  PDF selection reads in order, copies clean text, and highlights the glyphs')
} finally {
  await done(browser, logs)
}
