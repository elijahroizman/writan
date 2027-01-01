// Property tests for Writan's frontend logic, run straight from the TypeScript sources:
//
//   node --test tests/properties/frontend.test.mjs
//
// PROP_CASES and PROP_SEED tune the runs (see prop.mjs).

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { array, bool, constant, elements, float, int, map, oneOf, property, record, string, tuple, unicode } from './prop.mjs'

// What the modules expect from a browser.
globalThis.__APP_VERSION__ = '1.0.0'
const stored = new Map()
globalThis.localStorage = {
  getItem: (k) => (stored.has(k) ? stored.get(k) : null),
  setItem: (k, v) => void stored.set(k, String(v)),
  removeItem: (k) => void stored.delete(k),
  clear: () => stored.clear(),
}

const src = new URL('../../src/', import.meta.url)
const load = (path) => import(new URL(path, src).href)

const { compareVersions, versionFromTag, tagFromVersion, nightlyDate } = await load('lib/versions.ts')
const { webAlias, webLink, WEB_DOMAIN } = await load('collab/webLink.ts')
const { mergeFigureRows, overlaps, unionBox } = await load('editors/pdf/engine/boxes.ts')
const layout = await load('editors/pdf/viewer/layout.ts')
const { hiddenAfter, stepBack, leadingAutoSteps, stepDuration } = await load('editors/pptx/animations/steps.ts')
const { fold, pageText, searchPageText } = await load('editors/pdf/ocr.ts')
const { decodeText, encodeText } = await load('lib/textdecode.ts')
const { TextFile } = await load('lib/textcodec.ts')
const { buildThreads, nearest } = await load('editors/docx/commentXml.ts')
const { isWebLink } = await load('lib/platform.ts')
const { pageWindow } = await load('engine/word/pageWindow.ts')
const { ChangeSet, Text } = await import('@codemirror/state')

const sign = (n) => Math.sign(n) || 0

// ── lib/versions.ts

/** The ordering the app's Rust side uses (src-tauri/src/update.rs `version_cmp`), with BigInt. */
function rustVersionCmp(a, b) {
  const split = (v) => {
    v = v.split('+')[0]
    const dash = v.indexOf('-')
    const release = (dash < 0 ? v : v.slice(0, dash)).split('.').map((n) => (/^[0-9]+$/.test(n) ? BigInt(n) : 0n))
    return { release, pre: dash < 0 ? null : v.slice(dash + 1).split('.') }
  }
  const bytes = (s) => new TextEncoder().encode(s)
  const cmpBytes = (x, y) => {
    const [p, q] = [bytes(x), bytes(y)]
    for (let i = 0; i < Math.min(p.length, q.length); i++) if (p[i] !== q[i]) return p[i] < q[i] ? -1 : 1
    return sign(p.length - q.length)
  }
  const [x, y] = [split(a), split(b)]
  for (let i = 0; i < Math.max(x.release.length, y.release.length); i++) {
    const [m, n] = [x.release[i] ?? 0n, y.release[i] ?? 0n]
    if (m !== n) return m < n ? -1 : 1
  }
  if (!x.pre || !y.pre) return x.pre ? -1 : y.pre ? 1 : 0
  for (let i = 0; ; i++) {
    const [p, q] = [x.pre[i], y.pre[i]]
    if (p === undefined || q === undefined) return p === undefined ? (q === undefined ? 0 : -1) : 1
    const [np, nq] = [/^[0-9]+$/.test(p), /^[0-9]+$/.test(q)]
    if (np && nq) {
      if (BigInt(p) !== BigInt(q)) return BigInt(p) < BigInt(q) ? -1 : 1
    } else if (np !== nq) return np ? -1 : 1
    else if (p !== q) return cmpBytes(p, q)
  }
}

const digits = oneOf(map(int(0, 20), String), map(int(0, 2 ** 31), String), string('0123456789', 40, 17), string('0', 3, 1))
const ident = oneOf(digits, elements(['nightly', 'alpha', 'beta', 'rc', 'x', 'ﬀ', '😀', 'Z']), string('0123456789abcXYZ-', 6, 1))
const version = map(
  tuple(array(oneOf(digits, elements(['', 'a', 'x1', '1a', '07x'])), 4, 1), oneOf(constant(null), array(ident, 3, 1)), oneOf(constant(''), string('abc.0', 4, 1))),
  ([release, pre, build]) => release.join('.') + (pre ? `-${pre.join('.')}` : '') + (build ? `+${build}` : ''),
)
const stamp = map(tuple(int(2000, 2099), int(1, 12), int(1, 28), int(0, 23), int(0, 59)), (parts) => parts.map((n, i) => String(n).padStart(i ? 2 : 4, '0')).join(''))

property('compareVersions is reflexive and antisymmetric', tuple(version, version), ([a, b]) => {
  assert.equal(compareVersions(a, a), 0)
  assert.equal(sign(compareVersions(a, b)), sign(-compareVersions(b, a)))
})

property('compareVersions is transitive, and equal versions compare alike', tuple(version, version, version), (vs) => {
  const [a, b, c] = [...vs].sort(compareVersions)
  assert.ok(compareVersions(a, b) <= 0 && compareVersions(b, c) <= 0)
  assert.ok(compareVersions(a, c) <= 0, `${a} > ${c}`)
  if (compareVersions(a, b) === 0) assert.equal(sign(compareVersions(a, c)), sign(compareVersions(b, c)))
})

property('compareVersions agrees with the Rust ordering', tuple(version, version), ([a, b]) => {
  assert.equal(sign(compareVersions(a, b)), rustVersionCmp(a, b), `${a} vs ${b}`)
})

property('pre-release identifiers order as in Rust, by code point', tuple(ident, ident), ([x, y]) => {
  assert.equal(sign(compareVersions(`1.0.0-${x}`, `1.0.0-${y}`)), rustVersionCmp(`1.0.0-${x}`, `1.0.0-${y}`), `${x} vs ${y}`)
})

property('long numbers that differ only in the last digit still differ', tuple(string('0123456789', 30, 16), int(0, 8)), ([d, k]) => {
  assert.equal(sign(compareVersions(`1.${d}${k}.0`, `1.${d}${k + 1}.0`)), -1)
  assert.equal(sign(compareVersions(`1.0.0-rc.${d}${k}`, `1.0.0-rc.${d}${k + 1}`)), -1)
})

property('numeric pre-release identifiers compare by value past 2^53', tuple(string('0123456789', 40, 1), string('0123456789', 40, 1)), ([x, y]) => {
  const expected = BigInt(x) === BigInt(y) ? 0 : BigInt(x) < BigInt(y) ? -1 : 1
  assert.equal(sign(compareVersions(`1.0.0-rc.${x}`, `1.0.0-rc.${y}`)), expected)
  assert.equal(sign(compareVersions(`1.${x}.0`, `1.${y}.0`)), expected)
})

property('a nightly is newer than the release before and older than its own', tuple(int(0, 50), int(0, 50), int(1, 50), stamp, stamp), ([ma, mi, pa, s1, s2]) => {
  const base = `${ma}.${mi}.${pa}`
  const n1 = `${base}-nightly.${s1}`
  assert.ok(compareVersions(n1, base) < 0)
  assert.ok(compareVersions(n1, `${ma}.${mi}.${pa - 1}`) > 0)
  assert.equal(sign(compareVersions(n1, `${base}-nightly.${s2}`)), sign(Number(s1) - Number(s2)))
  assert.ok(nightlyDate(n1) instanceof Date)
  assert.equal(versionFromTag(tagFromVersion(n1)), n1)
  assert.equal(versionFromTag(`v${n1}`), n1)
})

property('tags of any text read back without throwing', unicode(30), (s) => {
  assert.equal(typeof versionFromTag(s), 'string')
  assert.equal(typeof tagFromVersion(s), 'string')
})

// ── collab/webLink.ts

property('web links name a valid host and keep the code', tuple(int(0, 999), int(0, 999), int(0, 999), oneOf(constant(''), stamp), string('0123456789', 6, 6)), ([ma, mi, pa, s, code]) => {
  const version = `${ma}.${mi}.${pa}${s ? `-nightly.${s}` : ''}`
  globalThis.__APP_VERSION__ = version
  try {
    const alias = webAlias(version)
    assert.match(alias, /^v[a-z0-9-]+$/)
    assert.ok(alias.length <= 28, alias)
    const url = new URL(webLink(code))
    assert.equal(url.protocol, 'https:')
    assert.equal(url.hostname, `${alias}.${WEB_DOMAIN}`)
    assert.equal(url.hash.slice(1), code)
    assert.equal(url.pathname, '/')
  } finally {
    globalThis.__APP_VERSION__ = '1.0.0'
  }
})

property('a web alias of any text is a host label', unicode(40), (v) => {
  assert.match(webAlias(v), /^v[a-z0-9-]*$/)
})

// ── editors/pdf/viewer/layout.ts

const anyNumber = oneOf(float(-1e4, 1e4), float(-1e300, 1e300), elements([0, -0, NaN, Infinity, -Infinity, 1e-320]))
const inZoomRange = (z) => Number.isFinite(z) && z >= layout.MIN_ZOOM && z <= layout.MAX_ZOOM

property('clampZoom is always a finite zoom', anyNumber, (z) => {
  assert.ok(inZoomRange(layout.clampZoom(z)))
  if (inZoomRange(z)) assert.equal(layout.clampZoom(z), z)
  assert.ok(inZoomRange(layout.stepZoom(z, 1)) && inZoomRange(layout.stepZoom(z, -1)))
})

property('fitZoom is always a finite zoom', tuple(elements(['auto', 'page-width', 'page-fit']), oneOf(constant(undefined), record({ width: anyNumber, height: anyNumber })), record({ width: anyNumber, height: anyNumber }), anyNumber), ([mode, page, viewport, widest]) => {
  assert.ok(inZoomRange(layout.fitZoom(mode, page, viewport)))
  assert.ok(inZoomRange(layout.fitZoom(mode, page, viewport, widest)))
})

const pages = array(record({ width: float(1, 3000, false), height: float(1, 3000, false) }), 40, 1)

// A turned page in a document of upright ones used to run off both sides at the fit zoom. A page
// much wider than the rest (a banner) is scrolled across instead of shrinking them all.
property('at a fit zoom every page but a much wider one fits the width', tuple(elements(['auto', 'page-width', 'page-fit']), pages, int(0, 39), float(200, 3000, false), float(200, 3000, false)), ([mode, ps, at, vw, vh]) => {
  const fit = ps[at % ps.length]
  const zoom = layout.fitZoom(mode, fit, { width: vw, height: vh }, layout.fitWidth(ps))
  const median = ps.map((p) => p.width).sort((a, b) => a - b)[(ps.length - 1) >> 1]
  const usual = ps.filter((p) => p.width <= median * 2.5 || p === fit)
  const l = layout.computeLayout(usual, zoom, vw)
  if (zoom > layout.MIN_ZOOM) assert.ok(l.width <= vw + 1e-6, 'a page is wider than the window')
  assert.ok(layout.fitWidth(ps) >= median, 'the usual pages count')
})

const similar = array(record({ width: float(300, 700, false), height: float(1, 3000, false) }), 40, 1)

property('one very wide page leaves the others at their fit zoom', tuple(similar, float(10, 100, false), float(400, 3000, false), float(400, 3000, false)), ([ps, times, vw, vh]) => {
  const banner = { width: Math.max(...ps.map((p) => p.width)) * times, height: 100 }
  const wide = [...ps, banner]
  for (const mode of ['auto', 'page-width', 'page-fit']) {
    assert.equal(layout.fitZoom(mode, ps[0], { width: vw, height: vh }, layout.fitWidth(wide)), layout.fitZoom(mode, ps[0], { width: vw, height: vh }, layout.fitWidth(ps)))
  }
  // As a cover, it isn't what the automatic zoom is measured against either.
  assert.equal(layout.autoFitPage([banner, ...ps], 0, layout.fitWidth([banner, ...ps])), ps[0])
})

property('pages are laid out top to bottom, and found again by position', tuple(pages, anyNumber, float(0, 4000, false), float(-500, 100000, false), float(0, 3000, false)), ([ps, z, vw, top, span]) => {
  const zoom = layout.clampZoom(z)
  const l = layout.computeLayout(ps, zoom, vw)
  for (let i = 0; i < ps.length; i++) {
    assert.ok(Number.isFinite(l.tops[i]) && l.heights[i] > 0)
    if (i) assert.ok(l.tops[i] > l.tops[i - 1] + l.heights[i - 1] - 1, 'pages overlap')
  }
  assert.ok(l.width >= vw && l.height > 0)
  const at = layout.pageAt(l, top)
  assert.ok(at >= 0 && at < ps.length)
  assert.ok(at === 0 || l.tops[at] <= top)
  assert.ok(at === ps.length - 1 || l.tops[at + 1] > top)
  assert.ok(layout.pageAt(l, top + span) >= at, 'pageAt goes backwards')
  const [first, last] = layout.pagesIn(l, top, top + span)
  const best = layout.mostVisible(l, top, top + span)
  assert.ok(best >= first && best <= last)
})

const box = record({ x: anyNumber, y: anyNumber, w: anyNumber, h: anyNumber })

property('resizing an annotation never gives a NaN or infinite size', tuple(box, record({ width: anyNumber, height: anyNumber }), anyNumber, anyNumber, bool()), ([b, page, dx, dy, keep]) => {
  const s = layout.resizeScale(b, page, dx, dy, keep)
  if (!(b.w > 0) || !(b.h > 0)) assert.equal(s, null)
  if (s === null) return
  assert.ok(Number.isFinite(s.sw) && Number.isFinite(s.sh) && s.sw > 0 && s.sh > 0)
  if (keep) assert.equal(s.sw, s.sh)
})

property('a resized annotation stays on its page', tuple(float(0, 600, false), float(0, 800, false), float(1, 200, false), float(1, 200, false), float(-1000, 1000, false), float(-1000, 1000, false), bool()), ([x, y, w, h, dx, dy, keep]) => {
  const page = { width: 612, height: 1000 }
  const s = layout.resizeScale({ x, y, w, h }, page, dx, dy, keep)
  if (!s) return
  assert.ok(x + w * s.sw <= page.width + 1e-6 && y + h * s.sh <= page.height + 1e-6)
})

// ── engine/word/pageWindow.ts (the window of mounted pages, 9d3cd722)

property('the Word page window settles after one move', tuple(int(1, 500), int(0, 6), int(0, 499), int(0, 40), int(0, 499), int(0, 499)), ([count, keep, a, span, s, e]) => {
  const first = a % count
  const last = Math.min(count - 1, first + span)
  const win = [Math.min(s, e) % count, Math.max(s, e) % count].sort((p, q) => p - q)
  const next = pageWindow(win, first, last, count, keep) ?? win
  assert.equal(pageWindow(next, first, last, count, keep), null, 'it would move again: an endless re-render')
  assert.ok(next[0] >= 0 && next[1] <= count - 1 && next[0] <= next[1])
  assert.ok(next[0] <= Math.max(0, first - keep) && next[1] >= Math.min(count - 1, last + keep))
})

// ── editors/pptx/animations/steps.ts

const effect = record({ target: elements(['1', '2', '3/p0', '3/p1', '4']), class: elements(['entr', 'exit', 'emph', 'path']), at: int(0, 5000), duration: int(0, 5000), repeat: elements([0, 0.5, 1, 3]) })
const steps = array(record({ auto: bool(), effects: array(effect, 4) }), 8)
const done = oneOf(int(-3, 12), elements([NaN, Infinity, -Infinity, 2.5, 1e9]))

property('animation steps never throw, whatever has played', tuple(steps, done), ([ss, d]) => {
  const n = leadingAutoSteps(ss)
  assert.ok(n >= 0 && n <= ss.length && ss.slice(0, n).every((s) => s.auto) && !ss[n]?.auto)
  const back = stepBack(ss, d)
  if (back !== null) {
    assert.ok(Number.isInteger(back) && back >= n && back < Math.min(d, ss.length), `stepBack ${back}`)
    assert.equal(ss[back].auto, false)
  }
  const hidden = hiddenAfter(ss, Number.isFinite(d) ? d : 0)
  const targets = new Set(ss.flatMap((s) => s.effects).map((e) => e.target))
  for (const t of hidden) assert.ok(targets.has(t))
  for (const s of [...ss, undefined]) {
    const ms = stepDuration(s)
    assert.ok(Number.isFinite(ms) && ms >= 0)
  }
  // Nothing has played: every frame that enters first is hidden.
  for (const t of hiddenAfter(ss, 0)) assert.ok(ss.flatMap((s) => s.effects).some((e) => e.class === 'entr'), t)
})

// The original paint-order scan is the reference for the indexed search.
// A join can enable an earlier pair or rule one out on area or intervening text.
function scanFigureRows(input, fragments, pageArea) {
  const rows = input.slice()
  for (let i = 0; i < rows.length; i++) {
    for (let j = i + 1; j < rows.length; j++) {
      const a = rows[i].box
      const b = rows[j].box
      const gap = Math.max(b.x - (a.x + a.w), a.x - (b.x + b.w))
      if (gap < -2 || gap > 64 || Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y) < Math.min(a.h, b.h) * 0.45) continue
      const box = unionBox(a, b)
      if (box.w * box.h > pageArea * 0.6) continue
      const between = { x: Math.min(a.x + a.w, b.x + b.w), y: box.y, w: gap, h: box.h }
      if (gap > 0 && fragments.some((t) => overlaps(between, t))) continue
      rows[i] = { box, count: rows[i].count + rows[j].count, blocks: rows[i].blocks + rows[j].blocks }
      rows.splice(j, 1)
      i = -1
      break
    }
  }
  return rows
}

const iconBox = record({ x: int(0, 500), y: int(0, 200), w: int(3, 65), h: int(3, 100) })
property('PDF figure rows match the first eligible pair in paint order', tuple(array(iconBox, 50), array(iconBox, 30), int(5000, 100000)), ([boxes, text, area]) => {
  const figures = boxes.map((box, i) => ({ box, count: 1, blocks: i }))
  assert.deepEqual(mergeFigureRows(figures, text, area), scanFigureRows(figures, text, area))
})

test('PDF shading with level and upright edges becomes rectangles', async () => {
  const { rectangles } = await load('editors/pdf/engine/paths.ts')
  const box = (x, y, w, h) => [[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
  assert.deepEqual(rectangles([box(10, 20, 100, 30)]), [{ x: 10, y: 20, w: 100, h: 30 }])
  // An L: its foot is wider than the rest.
  const l = rectangles([[[0, 0], [40, 0], [40, 20], [100, 20], [100, 50], [0, 50]]])
  assert.deepEqual(l, [{ x: 0, y: 0, w: 40, h: 20 }, { x: 0, y: 20, w: 100, h: 30 }])
  // A frame has a hole, and separate boxes stay apart.
  assert.equal(rectangles([box(0, 0, 100, 100), box(10, 10, 80, 80)]).reduce((sum, b) => sum + b.w * b.h, 0), 100 * 100 - 80 * 80)
  assert.equal(rectangles([box(0, 0, 10, 10), box(30, 0, 10, 10)]).length, 2)
})

test('PDF table hints keep the display coordinates and reading order of data rows', async () => {
  const { tableHints } = await load('editors/pdf/engine/tableHints.ts')
  const data = [['Item', 'Qty', 'Cost'], ['Cable', '2', '10'], ['Motor', '5', '40'], ['Pump', '3', '60']]
  const fragments = data.flatMap((row, i) => row.map((text, j) => ({
    x: 80 + 100 * j, baseline: 112 + 16 * i, w: 6 * text.length, size: 11,
    spans: [{ text, font: 'Arial', bold: i === 0, italic: false }],
  })))
  const page = { width: 612, height: 792, fragments, rules: [] }
  const hints = tableHints(page)
  assert.equal(hints.length, 1)
  assert.deepEqual(hints[0].rows, data.map(row => row.join('')))
  assert.equal(hints[0].last, 'Pump360')
  const [, top, , bottom] = hints[0].bbox
  assert.ok(top <= 112 && bottom >= 160 && bottom < 180)
  assert.deepEqual(tableHints({ ...page, fragments: fragments.map(f => ({ ...f, invisible: true })) }), [])
})

test('font names say which text is bold or slanted', async () => {
  const { BOLD_NAME, ITALIC_NAME } = await load('editors/pdf/engine/fontNames.ts')
  const bold = ['Arial-BoldMT', 'TimesNewRomanPS-BoldItalicMT', 'NimbusRomNo9L-Medi', 'NimbusRomNo9L-MediItal', 'URWGothicL-Demi', 'URWGothicL-DemiObli', 'HelveticaNeueLTStd-Bd']
  const plain = ['ArialMT', 'NimbusRomNo9L-Regu', 'NimbusRomNo9L-ReguItal', 'FranklinGothic-Medium', 'HelveticaNeueLTStd-Md', 'URWGothicL-Book']
  for (const name of bold) assert.ok(BOLD_NAME.test(name), name)
  for (const name of plain) assert.ok(!BOLD_NAME.test(name), name)
  assert.deepEqual([...bold, ...plain].filter((name) => ITALIC_NAME.test(name)), ['TimesNewRomanPS-BoldItalicMT', 'NimbusRomNo9L-MediItal', 'URWGothicL-DemiObli', 'NimbusRomNo9L-ReguItal'])
})

test('table hints are only looked for on pages that can have a table', async () => {
  const { mayHaveTable } = await load('editors/pdf/engine/tableHintsClient.ts')
  const at = (x, baseline, w) => ({ x, y: baseline - 8, w, h: 10, baseline, size: 10, spans: [{ text: 'x' }] })
  const rows = (cells) => [100, 114, 128, 142].flatMap(y => cells.map(([x, w]) => at(x, y, w)))
  const page = (fragments, rules = []) => ({ width: 612, height: 792, fragments, rules })
  assert.equal(mayHaveTable(page(rows([[50, 500]]))), false, 'one column of prose')
  assert.equal(mayHaveTable(page(rows([[50, 240], [320, 235]]))), false, 'two columns of prose')
  assert.equal(mayHaveTable(page(rows([[50, 240], [320, 30]]))), true, 'a label beside a number')
  const line = { x: 50, y: 90, w: 500, h: 1 }
  assert.equal(mayHaveTable(page(rows([[50, 240], [320, 235]]), [line, line, line])), true, 'lines')
})

// ── editors/pdf/ocr.ts

const tricky = oneOf(unicode(20), string(['İ', 'ß', 'ǅ', 'Σ', '‘', '’', '“', '”', '–', '—', ' ', 'A', 'a', '😀', 'ﬃ', '\ud800'], 12))

property('fold keeps every position', tricky, (s) => {
  assert.equal(fold(s).length, s.length)
})

const word = record({ text: oneOf(string('abcAB‘’–İß😀', 6, 1), constant(' ')), x: float(0, 500, false), y: float(0, 700, false), w: float(-1, 80, false), h: float(-1, 30, false) })

property('OCR search hits are inside the words they cover', tuple(array(array(word, 6), 6), oneOf(string('abAB‘’ –İ', 5), constant('')), elements([0, 90, 180, 270])), ([lines, query, rotation]) => {
  const result = { widthPx: 1000, heightPx: 1400, detectedRotation: rotation, blocks: [{ paragraphs: [{ lines: lines.map((ws) => ({ words: ws.map((w) => ({ text: w.text, bbox: { x: w.x, y: w.y, w: w.w, h: w.h } })) })) }] }] }
  const page = pageText(result, { width: 500, height: 700 })
  assert.equal(page.word.length, page.text.length)
  assert.equal(page.offset.length, page.text.length)
  assert.equal(page.foldedText.length, page.text.length)
  const boxes = page.words.map((w) => w.box)
  const bounds = {
    x: Math.min(...boxes.map((r) => r.x)),
    y: Math.min(...boxes.map((r) => r.y)),
    right: Math.max(...boxes.map((r) => r.x + r.w)),
    bottom: Math.max(...boxes.map((r) => r.y + r.h)),
  }
  for (const q of [query, page.words[0]?.text ?? '']) {
    for (const hit of searchPageText(page, q)) {
      assert.ok(hit.boxes.length >= 1)
      for (const b of hit.boxes) {
        assert.ok([b.x, b.y, b.w, b.h].every(Number.isFinite), JSON.stringify(b))
        // A hit across words on a line is their union, so it's inside the words' bounds.
        const e = 1e-6
        assert.ok(b.x >= bounds.x - e && b.y >= bounds.y - e && b.x + b.w <= bounds.right + e && b.y + b.h <= bounds.bottom + e, JSON.stringify(b))
      }
    }
  }
  if (page.words.length && page.words[0].text.trim()) assert.ok(searchPageText(page, page.words[0].text).length >= 1)
})

// ── editors/pdf/text/model.ts

const pdfText = await load('editors/pdf/text/model.ts')

/** Glyphs as the worker sends them: lines of words at the given places, each glyph half as wide as it's big. */
function glyphsOf(lines) {
  const codes = []
  const boxes = []
  const flags = []
  for (const { x, y, text, size = 10 } of lines) {
    let at = x
    for (const ch of text) {
      codes.push(ch.codePointAt(0))
      if (ch === ' ') boxes.push(NaN, NaN, NaN, NaN)
      else boxes.push(at, y, size * 0.5, size * 1.2)
      flags.push(ch === ' ' ? pdfText.GLYPH_ADDED : 0)
      at += size * 0.5
    }
    codes.push(13, 10)
    boxes.push(NaN, NaN, NaN, NaN, NaN, NaN, NaN, NaN)
    flags.push(pdfText.GLYPH_ADDED, pdfText.GLYPH_ADDED)
  }
  return { codes: Uint32Array.from(codes), boxes: Float32Array.from(boxes), flags: Uint8Array.from(flags) }
}

const words = string('abcdefgh', 8, 1)
const sentence = map(array(words, 6, 1), (ws) => ws.join(' '))

property('every glyph of a page is in its text once, and every place on the page hits a caret', tuple(array(sentence, 12, 1), array(tuple(float(-50, 650, false), float(-50, 850, false)), 8)), ([texts, points]) => {
  const lines = texts.map((text, i) => ({ x: 30 + (i % 2) * 300, y: 72 + Math.floor(i / 2) * 14, text }))
  const g = glyphsOf(lines)
  const page = pdfText.buildPageText(g, [], 612, 792)
  const ids = [...page.ids].filter((id) => id >= 0 && page.codes[page.ownPos[id]] !== 32)
  const letters = [...g.codes].filter((c, i) => !Number.isNaN(g.boxes[i * 4]))
  assert.equal(ids.length, letters.length, 'each glyph once')
  assert.equal(new Set(ids).size, ids.length)
  for (const [x, y] of points) {
    const h = pdfText.hit(page, x, y)
    assert.ok(h && h.pos >= 0 && h.pos <= page.size)
  }
  // The whole page's text has every word.
  const all = pdfText.textOf(page)
  for (const t of texts) for (const w of t.split(' ')) assert.ok(all.includes(w), w)
})

property("a selection's boxes are inside the page and cover what it copies", tuple(array(sentence, 8, 1), int(0, 400), int(0, 400)), ([texts, a, b]) => {
  const page = pdfText.buildPageText(glyphsOf(texts.map((text, i) => ({ x: 72, y: 72 + i * 14, text }))), [], 612, 792)
  const [s, e] = [Math.min(a, b) % (page.size + 1), Math.max(a, b) % (page.size + 1)].sort((x, y) => x - y)
  const boxes = pdfText.rangeBoxes(page, s, e)
  const copied = pdfText.textOf(page, s, e)
  if (copied.trim()) assert.ok(boxes.length >= 1)
  for (const box of boxes) assert.ok(box.x >= 0 && box.y >= 0 && box.x + box.w <= 612 && box.y + box.h <= 792, JSON.stringify(box))
})

test('two columns read one after the other, and a word broken over two lines copies whole', () => {
  const left = ['The first column has some words in it and', 'runs on to the next line where a word is bro-', 'ken in two and then it ends.']
  const right = ['The second column starts here and goes on', 'down the page to its own last line.']
  // The right column comes first in the file.
  const lines = [...right.map((text, i) => ({ x: 300, y: 100 + i * 14, text })), ...left.map((text, i) => ({ x: 50, y: 100 + i * 14, text })), { x: 200, y: 60, text: 'A Title Over Both', size: 16 }]
  const page = pdfText.buildPageText(glyphsOf(lines), [], 612, 792)
  assert.equal(pdfText.textOf(page), `A Title Over Both\n${left.join(' ').replace('bro- ken', 'broken')}\n${right.join(' ')}`)
})

test('a line in two directions reads as written', () => {
  // As drawn: "Hello 2026 םולש" (a left-to-right paragraph of "Hello שלום 2026"), one object.
  const visual = [...'Hello 2026 ', ...'שלום'].map((c) => ({ code: c.codePointAt(0) }))
  const hebrew = visual.slice(11).reverse()
  const drawn = [...visual.slice(0, 11), ...hebrew]
  assert.equal(String.fromCodePoint(...pdfText.logical(drawn, false).map((g) => g.code)), 'Hello שלום 2026')
  // A right-to-left line, drawn as "2026 םולש Hello".
  const rtlDrawn = [...'2026 '].concat([...'שלום'].reverse(), [...' Hello']).map((c) => ({ code: c.codePointAt(0) }))
  assert.equal(String.fromCodePoint(...pdfText.logical(rtlDrawn, true).map((g) => g.code)), 'Hello שלום 2026')
})

test('Arabic-Indic digits keep their order in right-to-left text', () => {
  const drawn = [...'١٢٣ ', ...[...'عدد'].reverse()].map((c) => ({ code: c.codePointAt(0) }))
  assert.equal(String.fromCodePoint(...pdfText.logical(drawn, true).map((g) => g.code)), 'عدد ١٢٣')
  const number = [...'١٢٬٣٤٥٫٦٧ ', ...[...'عدد'].reverse()].map((c) => ({ code: c.codePointAt(0) }))
  assert.equal(String.fromCodePoint(...pdfText.logical(number, true).map((g) => g.code)), 'عدد ١٢٬٣٤٥٫٦٧')
  const arabicComma = [...'١٢،٣٤٥ ', ...[...'عدد'].reverse()].map((c) => ({ code: c.codePointAt(0) }))
  assert.equal(String.fromCodePoint(...pdfText.logical(arabicComma, true).map((g) => g.code)), 'عدد ١٢،٣٤٥')
})

test('a right-to-left page reads its right column first', () => {
  const right = ['שורה ראשונה בטור הימני של העמוד', 'שורה שנייה בטור הימני של העמוד']
  const left = ['שורה ראשונה בטור השמאלי של העמוד', 'שורה שנייה בטור השמאלי של העמוד']
  // Each line as drawn, letters left to right.
  const drawn = (t) => [...t].reverse().join('')
  const lines = [...left.map((t, i) => ({ x: 40, y: 100 + i * 14, text: drawn(t) })), ...right.map((t, i) => ({ x: 330, y: 100 + i * 14, text: drawn(t) }))]
  const page = pdfText.buildPageText(glyphsOf(lines), [], 612, 792)
  assert.equal(pdfText.textOf(page).split('\n')[0].split(' ').slice(0, 4).join(' '), 'שורה ראשונה בטור הימני')
})

test("words recognized on a scan join the page's text in reading order", () => {
  const words = [
    { text: 'Scanned', box: { x: 72, y: 100, w: 50, h: 12 }, line: 0, at: 0 },
    { text: 'words', box: { x: 128, y: 100, w: 36, h: 12 }, line: 0, at: 8 },
    { text: 'here.', box: { x: 72, y: 116, w: 30, h: 12 }, line: 1, at: 14 },
  ]
  const page = pdfText.buildPageText(null, words, 612, 792)
  assert.equal(pdfText.textOf(page), 'Scanned words here.')
  const [s, e] = pdfText.idRange(page, [8, 9, 10, 11, 12].map((i) => pdfText.OCR_BASE + i))
  assert.equal(pdfText.textOf(page, s, e), 'words')
})

// One glyph per cell makes the PDF character ids independent of the line order.
function cellPage(cells, rtl = false) {
  return pdfText.buildPageText({
    codes: Uint32Array.from(cells, (_, i) => (rtl ? 0x5d0 : 65) + i % 20),
    flags: new Uint8Array(cells.length),
    boxes: Float32Array.from(cells.flatMap(([x, y, w]) => [x, y, w, 10])),
  }, [], 50000, 50000)
}

// Describe the expected tree with original character ids. Check the renumbered rows,
// the bounds of every region and the inverse mapping used for search and selection.
function checkCells(cells, expected, rtl = false) {
  const page = cellPage(cells, rtl)
  const ids = []
  function tree([kind, ...parts]) {
    const start = ids.length
    const node = kind === 'rows'
      ? { kind, rows: [parts.map((id) => ids.push(id) - 1)] }
      : { kind, children: parts.map(tree) }
    const region = ids.slice(start).map((id) => cells[id])
    return {
      ...node,
      lo: Math.min(...region.map(([x]) => x)),
      hi: Math.max(...region.map(([x, , w]) => x + Math.max(w, 0.01))),
      lo2: Math.min(...region.map(([, y]) => y)),
      hi2: Math.max(...region.map(([, y]) => y + 10)),
    }
  }
  assert.deepEqual(page.tree, tree(expected))
  assert.deepEqual([...page.ids], ids)
  for (const [pos, id] of ids.entries()) {
    assert.equal(page.ownPos[id], pos)
    assert.equal(page.lineOf[pos], pos)
    assert.equal(page.lines[pos].start, pos)
    assert.equal(page.lines[pos].end, pos + 1)
  }
}

property('PDF columns agree with sorting the widths on each side', array(tuple(int(0, 85), int(0, 85)), 12, 2), (rows) => {
  const cells = rows.flatMap(([a, b], i) => [[100, i * 20, b], [0, i * 20, a]])
  const wide = (side) => rows.map((r) => r[side]).sort((a, b) => a - b)[rows.length >> 1] >= 50
  const column = (offset) => ['bands', ...rows.map((_, i) => ['rows', 2 * i + offset])]
  checkCells(cells, wide(0) && wide(1)
    ? ['columns', column(1), column(0)]
    : ['bands', ...rows.map((_, i) => ['rows', 2 * i + 1, 2 * i])])
})

test('PDF text pieces drawn as separate objects keep their spaces and number order', () => {
  const g = glyphsOf([{ x: 0, y: 10, text: 'abc םולש 123 xyz' }])
  g.order = Int32Array.from(g.codes, (_, i) => i)
  const page = pdfText.buildPageText(g, [], 612, 792)
  assert.equal(pdfText.textOf(page), 'abc שלום 123 xyz')
  assert.deepEqual([...page.ids], [0, 1, 2, 3, 7, 6, 5, 4, 8, 9, 10, 11, 12, 13, 14, 15])
})

// ── editors/pdf/engine/photo.ts

const { jpegStreams, plainImageStream } = await load('editors/pdf/engine/photo.ts')

function streamFile(entries) {
  return Buffer.concat(entries.flatMap(([bytes, extra = ''], i) => [
    Buffer.from(`${i + 1} 0 obj\n<< /Filter /DCTDecode ${extra} >>\nstream${i % 2 ? '\r' : ''}\n`),
    bytes, Buffer.from('\nendstream\nendobj\n'),
  ]))
}

test('PDF photo matching rejects missing, encrypted, duplicate and modified images', () => {
  const jpeg = Buffer.alloc(1503, 42)
  jpeg.set([0xff, 0xd8, 0xff, 0xe0])
  const matches = (file) => plainImageStream(file, jpegStreams(file), jpeg)
  assert.equal(matches(streamFile([[jpeg, '/ColorSpace /DeviceRGB']])), true)
  // The worker checks the color space separately using PDFium metadata.
  assert.equal(matches(streamFile([[jpeg, '/ColorSpace /DeviceCMYK']])), true)
  for (const key of ['Mask', 'SMask', 'ImageMask', 'Decode', 'DecodeParms', 'Alternates', 'OC']) {
    assert.equal(matches(streamFile([[jpeg, `/${key} 7 0 R ${' '.repeat(300)}`]])), false)
  }
  assert.equal(matches(Buffer.from('1 0 obj << /Filter /FlateDecode >> stream\n')), false)
  assert.equal(matches(streamFile([[Buffer.alloc(jpeg.length, 0x81)]])), false)
  assert.equal(matches(streamFile([[jpeg], [jpeg]])), false)
  assert.equal(matches(streamFile([[jpeg, '/Mask 7 0 R'], [jpeg]])), false)
  const other = Buffer.from(jpeg)
  other[other.length - 1]++
  assert.equal(matches(streamFile([[other], [jpeg]])), true)
  assert.equal(matches(streamFile([[other], [jpeg, '/Decode [1 0]']])), false)
  assert.equal(matches(streamFile([[other], [other]])), false)
})

test('PDF photos with shared headers match only exact bytes, including short and unaligned views', () => {
  const images = Array.from({ length: 1024 }, (_, i) => {
    const bytes = Buffer.alloc(2049, 0).subarray(1)
    bytes.set([0xff, 0xd8, 0xff, 0xe0])
    bytes.writeUInt32BE(i, 764)
    return bytes
  })
  const file = streamFile(images.map((jpeg, i) => [jpeg, i % 3 ? '' : '/Mask [0 1]']))
  const streams = jpegStreams(file)
  assert.equal(streams.length, images.length)
  for (const [i, jpeg] of images.entries()) {
    assert.equal(plainImageStream(file.subarray(), streams, jpeg), i % 3 !== 0)
  }
  // A prefix can match without relying on a direct /Length or an endstream marker.
  const last = images.at(-2)
  for (const n of [1, 63, 64, 65, 765, 768, 1023, 1024, 2047]) {
    assert.equal(plainImageStream(file, streams, last.subarray(0, n)), n >= 768)
  }
  const truncated = file.subarray(0, streams[0].start + 30)
  assert.equal(plainImageStream(truncated, jpegStreams(truncated), last), false)
})

// ── lib/textdecode.ts and lib/textcodec.ts

const bytes = map(array(int(0, 255), 40), (xs) => Uint8Array.from(xs))

property('text that is not UTF-8 round-trips byte for byte as Windows-1252', bytes, (b) => {
  const input = Uint8Array.of(0x80, ...b)
  const { text, encoding } = decodeText(input)
  assert.equal(encoding, 'windows-1252')
  assert.deepEqual(encodeText(text, encoding).bytes, input)
})

const encodings = elements(['utf-8', 'utf-8-bom', 'utf-16le', 'utf-16be', 'utf-32le', 'utf-32be'])

property('each encoding is told apart by its BOM and reads back', tuple(unicode(30), encodings), ([text, enc]) => {
  // UTF-8 text starting with U+FEFF reads as having a BOM.
  if (enc === 'utf-8' && text.startsWith('\ufeff')) return
  const encoded = encodeText(text, enc)
  assert.equal(encoded.encoding, enc)
  const back = decodeText(encoded.bytes)
  // UTF-16LE text starting with U+0000 begins FF FE 00 00 like UTF-32LE. Only when it's valid
  // UTF-32LE as well is it read that way, and then it saves back to the same bytes.
  if (enc === 'utf-16le' && back.encoding === 'utf-32le') {
    assert.ok(text.startsWith('\0'))
    assert.deepEqual(encodeText(back.text, 'utf-32le').bytes, encoded.bytes)
    return
  }
  assert.deepEqual(back, { text, encoding: enc })
})

test('a UTF-32LE BOM wins over UTF-16LE (C14)', () => {
  assert.equal(decodeText(Uint8Array.of(0xff, 0xfe, 0, 0, 0x41, 0, 0, 0)).encoding, 'utf-32le')
  assert.equal(decodeText(Uint8Array.of(0xff, 0xfe, 0x41, 0)).encoding, 'utf-16le')
  // Not valid UTF-32 (U+110000, or a cut-off character): it's UTF-16LE text starting with U+0000.
  assert.equal(decodeText(Uint8Array.of(0xff, 0xfe, 0, 0, 0, 0, 0x11, 0)).encoding, 'utf-16le')
  assert.deepEqual(decodeText(Uint8Array.of(0xff, 0xfe, 0, 0, 0x20, 0)), { text: '\0 ', encoding: 'utf-16le' })
})

const anyFile = oneOf(
  bytes,
  map(tuple(elements([[0xef, 0xbb, 0xbf], [0xff, 0xfe], [0xfe, 0xff], [0xff, 0xfe, 0, 0], [0, 0, 0xfe, 0xff], []]), array(int(0, 255), 30)), ([bom, rest]) => Uint8Array.of(...bom, ...rest)),
  map(tuple(unicode(20), encodings), ([t, e]) => encodeText(t, e).bytes),
)

property('an unchanged or undone file saves its exact bytes, malformed or not (5f57f3a1, 654fde06)', tuple(anyFile, int(0, 50), unicode(5)), ([b, at, insert]) => {
  const file = new TextFile(b)
  assert.deepEqual(file.getBytes(), b)
  const doc = Text.of(file.text.split('\n'))
  const pos = Math.min(at, file.text.length)
  const change = ChangeSet.of([{ from: pos, insert: insert || 'x' }], file.text.length)
  file.update(change)
  file.update(change.invert(doc))
  assert.deepEqual(file.getBytes(), b)
})

property('an edit to a clean file saves in its encoding (C14)', tuple(unicode(20), encodings, unicode(5)), ([text, enc, insert]) => {
  const b = encodeText(text, enc).bytes
  const file = new TextFile(b)
  file.update(ChangeSet.of([{ from: file.text.length, insert: insert.replace(/[\r\0]/g, '') + 'x' }], file.text.length))
  const saved = file.getBytes()
  assert.equal(decodeText(saved).encoding, decodeText(b).encoding)
  assert.ok(decodeText(saved).text.endsWith('x'))
})

test('truncated UTF-32LE is flagged malformed and refuses silent UTF-16LE lossy save (M5)', () => {
  const truncated = new Uint8Array([0xff, 0xfe, 0x00, 0x00, 0x41, 0x00, 0x00, 0x00, 0x42, 0x00])
  const decoded = decodeText(truncated)
  assert.equal(decoded.encoding, 'utf-32le')
  assert.equal(decoded.text, 'A\ufffd')
  const file = new TextFile(truncated)
  assert.deepEqual(file.getBytes(), truncated, 'unchanged save must preserve exact original bytes')
  file.update(ChangeSet.of([{ from: file.text.length, insert: '!' }], file.text.length))
  assert.throws(() => file.getBytes(), /UTF-32/i, 'editing a truncated UTF-32LE file must refuse silent lossy save')
})

// ── editors/docx/commentXml.ts (C8)

const commentSet = map(
  tuple(array(tuple(elements(['', 'p0', 'p1', 'p2', 'p3', 'p4', 'p5']), bool()), 10), array(tuple(elements(['p0', 'p1', 'p2', 'p3', 'p4', 'p5', 'gone']), elements(['p0', 'p1', 'p2', 'p3', 'p4', 'p5', 'gone'])), 12)),
  ([notes, links]) => ({
    notes: notes.map(([paraId], i) => ({ id: String(i), author: 'A', date: '', text: `note ${i}`, paraId })),
    parentOf: new Map(links),
    done: new Set(notes.filter(([, resolved]) => resolved).map(([p]) => p)),
  }),
)

property('every comment lands in exactly one thread, even with reply cycles', commentSet, ({ notes, parentOf, done }) => {
  const anchorOf = (id) => ({ index: Number(id) % 3, start: Number(id), text: '' })
  const threads = buildThreads(notes, parentOf, done, anchorOf)
  const seen = threads.flatMap((t) => [t.id, ...t.replies.map((r) => r.id)])
  assert.deepEqual([...seen].sort(), notes.map((n) => n.id).sort(), 'a comment vanished or doubled')
  for (const t of threads) {
    const order = t.replies.map((r) => Number(r.id))
    assert.deepEqual(order, [...order].sort((a, b) => a - b), 'replies out of order')
    assert.equal(t.resolved, done.has(t.paraId))
  }
  for (let i = 1; i < threads.length; i++) {
    const [a, b] = [threads[i - 1].anchor, threads[i].anchor]
    assert.ok(a.index < b.index || (a.index === b.index && a.start <= b.start))
  }
  assert.deepEqual(buildThreads(notes, parentOf, done, anchorOf), threads)
})

test('an 8,000-note Word comment thread resolves in linear time (M6)', () => {
  const n = 8000
  const notes = Array.from({ length: n }, (_, i) => ({ id: String(i), author: 'A', date: '', text: `n${i}`, paraId: `p${i}` }))
  const parentOf = new Map()
  for (let i = 1; i < n; i++) parentOf.set(`p${i}`, `p${i - 1}`)
  const start = performance.now()
  const threads = buildThreads(notes, parentOf, new Set(), () => ({ index: 0, start: 0, text: '' }))
  const elapsed = performance.now() - start
  assert.equal(threads.length, 1)
  assert.equal(threads[0].id, '0')
  assert.equal(threads[0].replies.length, n - 1)
  assert.ok(elapsed < 500, `8,000-note chain took ${elapsed.toFixed(1)}ms (expected < 500ms)`)
})

property('nearest picks exact start when needle is at start, and closest occurrence otherwise', tuple(string('ab ', 30), string('ab ', 5), int(-3, 35)), ([text, needle, start]) => {
  const at = nearest(text, needle, start)
  if (!needle || !text.includes(needle)) {
    assert.equal(at, -1)
    return
  }
  assert.ok(text.startsWith(needle, at))
  if (start >= 0 && text.startsWith(needle, start)) assert.equal(at, start)
  for (let i = text.indexOf(needle); i !== -1; i = text.indexOf(needle, i + 1)) {
    assert.ok(Math.abs(at - start) <= Math.abs(i - start))
  }
})

// state/shortcuts.ts has its own file, shortcuts.test.mjs, which runs once per platform.

// ── lib/platform.ts: which links a document may open (0adedb22, 43319c7c)

const ALLOWED = ['http:', 'https:', 'mailto:', 'tel:']
const scheme = elements(['http://', 'https://', 'HTTPS://', 'mailto:', 'tel:', 'javascript:', 'JavaScript:', ' javascript:', 'java\tscript:', 'file://', 'data:', 'vbscript:', 'blob:', 'about:', 'ms-settings:', 'writan:', '//', ''])
const rest = oneOf(string('abc./:@?#%-', 15), unicode(15))
const control = map(int(0, 0x20), (c) => String.fromCharCode(c === 0x20 ? 0x7f : c))

property('documents open only web, mail and phone links', tuple(scheme, rest), ([s, r]) => {
  const url = s + r
  if (!isWebLink(url)) return
  assert.ok(ALLOWED.some((a) => url.toLowerCase().startsWith(a)), url)
  assert.ok(!/[\u0000-\u001f\u007f]/.test(url))
  let parsed = null
  try { parsed = new URL(url) } catch { /* not every allowed link parses */ }
  if (parsed) assert.ok(ALLOWED.includes(parsed.protocol), parsed.protocol)
})

property('a control character anywhere refuses the link', tuple(elements(['https://example.com/', 'mailto:a@b.c', 'http://x']), control, int(0, 30)), ([url, c, at]) => {
  const i = Math.min(at, url.length)
  assert.equal(isWebLink(url.slice(0, i) + c + url.slice(i)), false)
})

// ── lib/themeRuntime.ts: every theme stays readable
//
// The fixtures in themes/ are real VS Code themes, trimmed to the colors Writan reads.

const { builtInThemes, themeVars, DEV_THEME, PRESET_THEMES: PRESETS, DEFAULT_THEME_ID: DEFAULT_THEME, ROLE_KEYS: ROLE_NAMES } = await load('lib/themeRuntime.ts')
const { parseThemeFile } = await load('lib/themes.ts')
const { readFileSync: readText, readdirSync: listDir } = await import('node:fs')

const appCss = readText(new URL('styles/app.css', src), 'utf8')
const cssBlock = (selector) => Object.fromEntries([...appCss.slice(appCss.indexOf(selector)).split('}')[0].matchAll(/(--[\w-]+):\s*([^;]+);/g)].map((m) => [m[1], m[2].trim()]))
const APP_VARS = { dark: { ...cssBlock(':root {'), ...cssBlock(":root[data-theme='dark']") }, light: { ...cssBlock(':root {'), ...cssBlock(":root[data-theme='light']") } }

/** A CSS color as [r, g, b, a], following var() and color-mix(in srgb) the way the browser does. */
function cssColor(value, vars) {
  const v = value.trim()
  let m
  if ((m = /^var\((--[\w-]+)(?:,\s*(.+))?\)$/.exec(v))) return cssColor(vars[m[1]] ?? m[2], vars)
  if ((m = /^#([0-9a-f]{3})$/i.exec(v))) return cssColor(`#${[...m[1]].map((c) => c + c).join('')}`, vars)
  if ((m = /^#([0-9a-f]{6})([0-9a-f]{2})?$/i.exec(v))) {
    const n = parseInt(m[1], 16)
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255, m[2] ? parseInt(m[2], 16) / 255 : 1]
  }
  if ((m = /^rgba?\(([^)]+)\)$/.exec(v))) {
    const p = m[1].split(/[\s,/]+/).filter(Boolean).map(Number)
    return [p[0], p[1], p[2], p[3] ?? 1]
  }
  if ((m = /^color-mix\(in srgb,\s*(.+?)\s+([\d.]+)%,\s*(.+)\)$/.exec(v))) {
    const [a, b, t] = [cssColor(m[1], vars), cssColor(m[3], vars), Number(m[2]) / 100]
    return a.map((x, i) => x * t + b[i] * (1 - t))
  }
  throw new Error(`unexpected color ${v}`)
}
const onTop = (c, below) => [0, 1, 2].map((i) => c[i] * c[3] + below[i] * (1 - c[3])).concat(1)
const lum = (c) => {
  const [r, g, b] = c.slice(0, 3).map((v) => ((v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4))
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}
const ratio = (a, b) => (Math.max(lum(a), lum(b)) + 0.05) / (Math.min(lum(a), lum(b)) + 0.05)

/** Fails unless text, the accent and the surfaces of one appearance meet the rules in themeRuntime.ts. */
function assertReadable(vars, what) {
  const get = (name, below) => onTop(cssColor(`var(${name})`, vars), below)
  const chrome = get('--chrome', [0, 0, 0])
  const panel = get('--panel', chrome)
  const block = get('--block', panel)
  const accent = get('--accent', panel)
  const surfaces = {
    panel, block, chrome,
    canvas: get('--canvas', panel), tab: get('--tab-active', panel),
    raised: get('--raised', panel), field: get('--field', block), fieldHover: get('--field-hover', block),
    selected: get('--selected', block), softOnPanel: get('--accent-soft', panel), softOnBlock: get('--accent-soft', block),
  }
  const at = (text, keys, min) => {
    for (const k of keys) {
      const r = ratio(get(text, surfaces[k]), surfaces[k])
      assert.ok(r >= min - 0.01, `${what}: ${text} on ${k} is ${r.toFixed(2)}:1, under ${min}:1`)
    }
  }
  at('--fg', ['panel', 'block', 'canvas', 'tab'], 7)
  at('--fg', Object.keys(surfaces), 4.5)
  at('--fg-muted', Object.keys(surfaces), 4.5)
  at('--fg-faint', ['panel', 'block', 'canvas', 'field', 'raised'], 3)
  at('--accent-ink', ['panel', 'block', 'softOnPanel', 'softOnBlock'], 4.5)
  at('--scrollbar', ['panel', 'block', 'canvas', 'raised'], 3)
  for (const k of ['panel', 'block']) assert.ok(ratio(accent, surfaces[k]) >= 2.99, `${what}: the accent on ${k} is ${ratio(accent, surfaces[k]).toFixed(2)}:1`)
  assert.ok(ratio(get('--accent-fg', accent), accent) >= 3, `${what}: text on the accent is ${ratio(get('--accent-fg', accent), accent).toFixed(2)}:1`)
  // The round 3 layering: the title bar under the panel, blocks over it.
  assert.ok(lum(chrome) < lum(panel) && ratio(chrome, panel) >= 1.05, `${what}: the title bar doesn't sit under the panel`)
  assert.ok(lum(block) > lum(panel) && ratio(block, panel) >= 1.05, `${what}: blocks don't stand off the panel`)
}

const fixtures = listDir(new URL('themes/', import.meta.url)).filter((f) => f.endsWith('.json')).map((f) => JSON.parse(readText(new URL(`themes/${f}`, import.meta.url), 'utf8')))

const hexColor = map(int(0, 0xffffff), (n) => `#${n.toString(16).padStart(6, '0')}`)
const anyColor = oneOf(hexColor, map(tuple(int(0, 255), int(0, 255), int(0, 255), float(0, 1, false)), ([r, g, b, a]) => `rgba(${r}, ${g}, ${b}, ${a.toFixed(2)})`))
test('Writan Dev’s theme changes only Writan’s accent, and stays readable', () => {
  for (const mode of ['dark', 'light']) {
    const vars = themeVars(DEV_THEME, mode)
    const writan = themeVars(builtInThemes(null).find((t) => t.id === 'workspace'), mode)
    assertReadable({ ...APP_VARS[mode], ...vars }, `Writan Dev ${mode}`)
    for (const surface of ['--chrome', '--panel', '--block', '--canvas', '--raised', '--field']) assert.equal(vars[surface], writan[surface], `${mode} changes ${surface}`)
  }
})

property('Writan’s own theme stays readable in any accent color Windows has, and keeps its blue logo', record({ light: hexColor, dark: hexColor }), (accent) => {
  const theme = builtInThemes(accent).find((t) => t.id === 'workspace')
  for (const mode of ['dark', 'light']) {
    const vars = themeVars(theme, mode)
    assertReadable({ ...APP_VARS[mode], ...vars }, `${JSON.stringify(accent)} ${mode}`)
    assert.ok(!('--logo-front' in vars), `${mode} colors the logo`)
  }
})

const maybe = (g) => oneOf(constant(undefined), g)
const roleColors = map(array(tuple(elements(ROLE_NAMES), anyColor), 12), (pairs) => Object.fromEntries(pairs))
property(
  'any theme, with any colors set by hand, meets the contrast rules',
  record({ accent: hexColor, light: hexColor, dark: hexColor, lightOwn: maybe(roleColors), darkOwn: maybe(roleColors) }),
  ({ accent, light, dark, lightOwn, darkOwn }) => {
    const theme = { id: 'random', name: 'Random', accent, light, dark, variants: { light: lightOwn ?? {}, dark: darkOwn ?? {} } }
    for (const mode of ['dark', 'light']) assertReadable({ ...APP_VARS[mode], ...themeVars(theme, mode) }, `${JSON.stringify(theme)} ${mode}`)
  },
)

// ── MediaCache LRU eviction

globalThis.OffscreenCanvas ??= class {
  getContext() {
    return { font: '', measureText: (t) => ({ width: t.length * 8, fontBoundingBoxAscent: 12, fontBoundingBoxDescent: 4 }) }
  }
}
const { MediaCache } = await load('engine/paint.ts')

test('MediaCache enforces byte and entry budgets with LRU eviction and Blob URL revocation', () => {
  const revoked = []
  let seq = 0
  const origCreate = URL.createObjectURL
  const origRevoke = URL.revokeObjectURL
  URL.createObjectURL = () => `blob:test-${++seq}`
  URL.revokeObjectURL = (u) => void revoked.push(u)
  try {
    const blobs = new Map([
      ['a', { bytes: new Uint8Array(400), type: 'image/png' }],
      ['b', { bytes: new Uint8Array(400), type: 'image/png' }],
      ['c', { bytes: new Uint8Array(400), type: 'image/png' }],
    ])
    const cache = new MediaCache((id) => blobs.get(id) ?? null, undefined, 900, 10)
    const uA = cache.url('a')
    const uB = cache.url('b')
    assert.equal(cache.urlCount, 2)
    assert.equal(cache.urlBytes, 800)
    // Touch 'a' to promote it to MRU before adding 'c', so 'b' is evicted.
    assert.equal(cache.url('a'), uA)
    cache.url('c')
    assert.equal(cache.urlCount, 2)
    assert.equal(cache.urlBytes, 800)
    assert.deepEqual(revoked, [uB])
    cache.dispose()
    assert.equal(cache.urlCount, 0)
    assert.equal(cache.urlBytes, 0)
    // A dark page's shadow doesn't take a big picture of the slide it's on away, which would draw it again for ever.
    const slide = new MediaCache((id) => blobs.get(id) ?? null, undefined, 900, 10)
    const shown = slide.renderPinned((url) => ['a', 'b', 'c'].map(url))
    assert.ok(slide.beside('shadow:000000,1,9,9,2,0,0,1'))
    assert.ok(shown.every((u) => !revoked.includes(u)), revoked.join())
    assert.deepEqual(slide.takeLateIds(), [])
    slide.dispose()
  } finally {
    URL.createObjectURL = origCreate
    URL.revokeObjectURL = origRevoke
  }
})

// ── engine/host.ts: text measured before its font loads

test('text is measured again when a bundled font loads, even if the computer has one of the same name', async () => {
  const { host, onFontsChanged } = await load('engine/host.ts')
  const face = { status: 'loading' }
  const fonts = Object.assign(new Set([face]), {
    check: () => true, // Chromium's answer for a font that's also installed.
    load: async () => ((face.status = 'loaded'), [face]),
  })
  const before = { document: globalThis.document, window: globalThis.window, CSS: globalThis.CSS }
  Object.assign(globalThis, { document: { fonts }, window: globalThis, CSS: { supports: () => true } })
  let changes = 0
  const stop = onFontsChanged(() => changes++)
  const settle = () => new Promise((done) => setTimeout(done, 60))
  try {
    host.width('16px "Aptos", "Carlito", sans-serif', 'Hello')
    await settle()
    assert.equal(changes, 1)
    host.width('bold 16px "Aptos", "Carlito", sans-serif', 'Hello')
    await settle()
    assert.equal(changes, 1, 'a font that had already loaded changes nothing')
  } finally {
    stop()
    Object.assign(globalThis, before)
  }
})

// ── engine/pageColorMap.ts and pageColors.ts: dark pages

const { mapCss, mapDots, PixelMap } = await load('engine/pageColorMap.ts')
const { darkHtml, slidePaper } = await load('engine/pageColors.ts')

const rgbOf = (css) => cssColor(css, {}).slice(0, 3)
const DARK = { page: rgbOf(APP_VARS.dark['--page']), ink: rgbOf(APP_VARS.dark['--page-ink']) }
const hueOf = ([r, g, b]) => {
  const max = Math.max(r, g, b)
  const d = max - Math.min(r, g, b)
  return d === 0 ? null : ((max === r ? ((g - b) / d + 6) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4) * 60)
}
const hueGap = (a, b) => Math.min(Math.abs(a - b), 360 - Math.abs(a - b))

property(
  'a theme’s page color stays dark, with text that reads on it',
  tuple(hexColor, hexColor),
  ([dark, page]) => {
    const vars = { ...APP_VARS.dark, ...themeVars({ id: 'random', name: 'Random', accent: '#4f8cff', light: '#eeeeee', dark, variants: { dark: { page } } }, 'dark') }
    const p = cssColor(vars['--page'], vars)
    assert.ok(lum(p) <= 0.06)
    assert.ok(ratio(cssColor(vars['--page-ink'], vars), p) >= 7 - 0.01)
  },
)

property('any text color reads on the dark page as well as it read on paper, in its own hue', hexColor, (hex) => {
  const c = rgbOf(hex)
  const out = rgbOf(mapCss(hex, 'ink', DARK))
  const onPaper = ratio(c, [255, 255, 255])
  // Near white: light text on a dark fill, which stays dark.
  if (onPaper < 1.15) return assert.deepEqual(out, c)
  assert.ok(ratio(out, DARK.page) >= Math.min(onPaper, 4.5) - 0.01, `${hex} became ${out} on the page`)
  const [h0, h1] = [hueOf(c), hueOf(out)]
  const chroma = Math.max(...c) - Math.min(...c)
  if (h0 !== null && h1 !== null && chroma > 40 && lum(out) < 0.9) assert.ok(hueGap(h0, h1) < 12, `${hex}'s hue moved to ${out}`)
})

property('any fill keeps the page’s text as readable as black was on it, or stays as it is when the text already reads', hexColor, (hex) => {
  const c = rgbOf(hex)
  const out = rgbOf(mapCss(hex, 'fill', DARK))
  if (ratio(c, DARK.ink) >= 4.5) return assert.deepEqual(out, c)
  assert.ok(ratio(DARK.ink, out) >= Math.min(ratio(c, [0, 0, 0]), 4.5) - 0.01, `${hex} became ${out} under the ink`)
})

test('a dark page maps a page’s colors, and leaves pictures, text, links and charts alone', () => {
  const html =
    '<div class="rc" style="left:1px;top:2px;width:30px;height:40px;background:#ffffff"></div>' +
    '<div class="ln-h" style="left:0px;top:9px;width:100px;border-top:2px dashed #000000"></div>' +
    '<svg class="pa"><line x1="0" y1="0" x2="10" y2="10" stroke="#000000" stroke-width="1.5"/></svg>' +
    '<svg class="pa" style="left:0px;top:0px"><path d="M0 0" fill="#ffffff" stroke="#000000"/></svg>' +
    '<span class="w0_0 ln" style="left:0px;top:0px" data-link="https://a.test/px;background:#ffffff">px;background:#ffffff&quot; fill=&quot;#ffffff&quot;</span>' +
    '<div class="im" style="left:5px;top:6px;width:10px;height:10px"><img src="blob:x" draggable="false" style="left:0px;top:0px;width:10px;height:10px" alt=""></div>' +
    '<div class="gr" style="left:0px;top:0px;width:9px;height:9px" data-id="7"><div class="gr clip" style="left:0px;top:0px;width:9px;height:9px" data-id="chart"><div class="rc" style="left:0px;top:0px;width:1px;height:1px;background:#ffffff"></div><div class="gr" style="left:0px;top:0px;width:1px;height:1px"></div></div><div class="rc" style="left:0px;top:0px;width:1px;height:1px;background:#ffffff"></div></div>'
  const dark = { ...DARK, key: 'test' }
  const out = darkHtml(html, dark)
  const page = mapCss('#ffffff', 'fill', DARK)
  const ink = mapCss('#000000', 'ink', DARK)
  assert.ok(out.startsWith(`<div class="rc" style="left:1px;top:2px;width:30px;height:40px;background:${page}"></div>`))
  assert.ok(out.includes(`border-top:2px dashed ${ink}"`))
  assert.ok(out.includes(`stroke="${ink}" stroke-width="1.5"`))
  assert.ok(out.includes(`<path d="M0 0" fill="${page}" stroke="${ink}"/>`))
  assert.ok(out.includes('data-link="https://a.test/px;background:#ffffff">px;background:#ffffff&quot; fill=&quot;#ffffff&quot;</span>'))
  assert.ok(out.includes('<img src="blob:x"'))
  // The chart keeps its white; the frame's own rectangle after it is mapped.
  assert.ok(out.includes('data-id="chart"><div class="rc" style="left:0px;top:0px;width:1px;height:1px;background:#ffffff"></div><div class="gr" style="left:0px;top:0px;width:1px;height:1px"></div></div>'))
  assert.ok(out.endsWith(`background:${page}"></div></div>`))
  assert.equal(darkHtml(html, null), html)
})

const { deflatedPixels, recolorPixels, recoloredSize } = await load('lib/images/recolor.ts')
const { mediaOf, pictureOf } = await load('engine/media.ts')

const { itemsHtml } = await load('engine/paint.ts')
const { host } = await load('engine/host.ts')
const { parseGradient, gradientAt } = await load('engine/gradient.ts')

test('a pattern’s dots show on every theme’s dark page, in a fill light text reads on and in a line', () => {
  const themes = [...PRESETS, ...fixtures.map((data) => ({ ...parseThemeFile(data), id: 'imported' }))]
  for (const vars of [APP_VARS.dark, ...themes.map((t) => ({ ...APP_VARS.dark, ...themeVars(t, 'dark') }))]) {
    const dark = { page: cssColor(vars['--page'], vars).slice(0, 3), ink: cssColor(vars['--page-ink'], vars).slice(0, 3) }
    for (const [dots, back] of [['#000000', '#ffffff'], ['#ffffff', '#000000'], ['#1f3864', '#ffffff'], ['#000000', '#595959']]) {
      const [front, behind] = [mapDots(dots, back, 'fill', dark), mapCss(back, 'fill', dark)].map(rgbOf)
      const told = `${dots} on ${back} became ${front} on ${behind}, under ${dark.ink}`
      assert.ok(ratio(front, behind) >= 1.95, `${told}: ${ratio(front, behind)}`)
      assert.ok(ratio(front, dark.ink) >= 3, `${told}: ${ratio(front, dark.ink)}`)
      // In a line or letters, both stand out from the page.
      const [dot, line] = [mapDots(dots, back, 'ink', dark), mapCss(back, 'ink', dark)].map(rgbOf)
      const lined = `${dots} on ${back} became ${dot} on ${line}, on ${dark.page}`
      assert.ok(ratio(dot, line) >= 1.95, `${lined}: ${ratio(dot, line)}`)
      assert.ok(Math.min(ratio(dot, dark.page), ratio(line, dark.page)) >= 3, lined)
    }
  }
  // In a page: as crates/office-sheets/src/view/fills.rs and crates/office-slides/src/view/pattern.rs draw one.
  const rect = (fill) => ({ t: 'rect', x: 0, y: 0, w: 9, h: 9, fill })
  const group = (look, items) => ({ t: 'group', x: 0, y: 0, w: 9, h: 9, path: 'M0 0H1V1H0Z', ...look, items })
  const pattern = (a, b, look) => itemsHtml([rect(b), group(look, [rect(a)])], {}, () => undefined)
  const black = (look) => darkHtml(pattern('#000000', '#ffffff', look), DARK)
  assert.equal(black({ tile: 8 }), pattern(mapDots('#000000', '#ffffff', 'fill', DARK), mapCss('#ffffff', 'fill', DARK), { tile: 8 }))
  const line = (a, b) => itemsHtml([group({ line: true }, [rect(b), group({ tile: 8 }, [rect(a)])])], {}, () => undefined)
  assert.equal(darkHtml(line('#000000', '#ffffff'), DARK), line(mapDots('#000000', '#ffffff', 'ink', DARK), mapCss('#ffffff', 'ink', DARK)))
  // Letters, as crates/office-slides/src/view/letters.rs draws them: the same colors as in a line.
  const letters = (a, b) => itemsHtml([group({ tile: 8, ink: [a, 3], behind: b }, [{ t: 'text', x: 3, y: 9, w: 9, s: 0, text: 'a' }])], { prefix: 's', top: (_, y) => y, scale: () => 1, style: () => undefined }, () => undefined)
  assert.match(letters('#000000', '#ffffff'), /fill=%22%23ffffff%22 d=%22M0 0H8V8H0Z%22\/%3E%3Cpath fill=%22%23000000%22 d=%22M0 0H1V1H0Z%22\/%3E%3C\/svg%3E'\) 3px -3px\/8px 8px;-webkit-background-clip:text"/)
  assert.equal(darkHtml(letters('#000000', '#ffffff'), DARK), letters(mapDots('#000000', '#ffffff', 'ink', DARK), mapCss('#ffffff', 'ink', DARK)))
  const clear = 'rgba(0, 0, 255, 0.5)'
  assert.equal(darkHtml(letters('#000000', clear), DARK), letters(mapDots('#000000', clear, 'ink', DARK), mapCss(clear, 'ink', DARK)))
  // Two shapes that aren't a pattern are mapped apart.
  assert.equal(black({}), pattern('#000000', mapCss('#ffffff', 'fill', DARK), {}))
})

test('a gradient that fills a line is ink on a dark page, a shape’s is a fill', () => {
  const rect = { t: 'rect', x: 0, y: 0, w: 3, h: 4, fill: 'linear-gradient(90deg,#ffffff 0%,#000000 100%)' }
  const shape = itemsHtml([{ t: 'group', x: 1, y: 2, w: 3, h: 4, path: 'M0 0L3 4Z', items: [rect] }], {}, () => undefined)
  // As crates/office-engine/src/html.rs writes them.
  assert.equal(shape, `<div class="gr" style="left:1px;top:2px;width:3px;height:4px;clip-path:path('M0 0L3 4Z')"><div class="rc" style="left:0px;top:0px;width:3px;height:4px;background:${rect.fill}"></div></div>`)
  const line = itemsHtml([{ t: 'group', x: 0, y: 0, w: 3, h: 4, path: 'M0 0L3 4', sw: 1.5, dash: 'dash', line: true, items: [rect] }], {}, () => undefined)
  assert.equal(
    line,
    `<div class="gr" style="left:0px;top:0px;width:3px;height:4px;-webkit-mask:url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%223%22 height=%224%22%3E%3Cpath fill=%22none%22 stroke=%22%23fff%22 stroke-width=%221.5%22 stroke-dasharray=%226 4.5%22 d=%22M0 0L3 4%22/%3E%3C/svg%3E') 0 0/3px 4px no-repeat"><div class="rc ik" style="left:0px;top:0px;width:3px;height:4px;background:${rect.fill}"></div></div>`,
  )
  // Effects, as crates/office-engine/src/html.rs has them in its test.
  const at = { t: 'group', x: 0, y: 0, w: 9, h: 9 }
  const { colored } = host
  host.colored = (_, text) => text.split(/(😀)/)
  const effects = itemsHtml(
    [
      { ...at, tint: '#abcdef', blur: 2.5, m: [1.02, 0, 0, 1, 3, 4], items: [
        { t: 'path', x: 0, y: 0, d: 'M0 0L9 9', fill: '#000' },
        { t: 'text', x: 0, y: 239.1, w: 10, s: 1, text: 'cast😀' },
        { t: 'image', x: 1, y: 2, w: 80, h: 50, media: 'm1', crop: [0.2, 0, 0, 0] },
      ] },
      { ...at, x: 1, tint: '#abcdef', blur: 2.5, alpha: 0.4, m: [1, 0, 0, 1, 3, 4], items: [
        { t: 'path', x: 0, y: 0, d: 'M0 0L9 9', fill: '#111' },
        { t: 'path', x: 1, y: 2, d: 'M0 0', stroke: '#111', sw: 1.5, dash: 'dash' },
      ] },
      { ...at, x: 2, w: 90, h: 40.5, tint: '#abcdef', blur: 1.78, alpha: 0.4, round: [0.67, 8.67, 6.67], m: [1.02, 0, 0, 1, 3, 4], items: [] },
      { ...at, w: 90, h: 40, ink: ['linear-gradient(90deg,#fff 10%,#000 90%)', 9], items: [{ t: 'text', x: 9, y: 29.1, w: 10, s: 1, text: 'in😀&k' }] },
      { ...at, w: 90, h: 40, ink: ['#f00', 9], behind: 'rgba(0, 0, 255, 0.5)', path: 'M0 0H1V1H0Z', tile: 32, items: [{ t: 'text', x: 12, y: 29.1, w: 10, s: 1, text: 'dots' }] },
      { ...at, path: 'M0 0H1V1H0Z', tile: 8, items: [] },
      { ...at, fade: [0, 0, 0.5, 0.35, 0], items: [] },
      { ...at, path: 'M0 0L9 9Z', soft: 8, items: [] },
    ],
    { prefix: 'w0_', top: (_, y) => (y > 99 ? 229.86 : 19.87), style: () => ({ style: { font: '10px A' } }) },
    () => 'blob:ok',
  )
  host.colored = colored
  const rust = readText(new URL('../../crates/office-engine/src/html.rs', import.meta.url), 'utf8')
  const wanted = (name) => [...new RegExp(`const ${name}: &str = concat!\\(([^]*?)\\n    \\);`).exec(rust)[1].matchAll(/"((?:[^"\\]|\\.)*)",/g)].map((m) => m[1].replaceAll('\\"', '"')).join('')
  assert.equal(effects, wanted('EFFECTS'))
  // Dashes, slanted first, as a level "dashed" or "dotted" line is a border.
  const dashed = (y2, w, dash) => ({ t: 'line', x1: 0, y1: 0, x2: 9, y2, color: '#000', w, dash })
  const presets = ['dash', 'lgDash', 'dashDot', 'lgDashDot', 'lgDashDotDot', 'dot', 'sysDash', 'sysDot', 'sysDashDot', 'sysDashDotDot', 'dashed', 'dotted']
  assert.equal(itemsHtml([...presets.map((dash) => dashed(9, 1.33, dash)), dashed(0, 6, 'dash'), dashed(0, 6, 'dashed'), dashed(0, 2, 'double')], {}, () => undefined), wanted('DASHED'))
  // For WebKit, a box's shadow is a picture too.
  host.boxShadows = false
  const box = { ...at, x: 2, w: 90, h: 40.5, tint: '#abcdef', blur: 1.78, alpha: 0.4, round: [0.67, 8.67, 6.67], m: [1.02, 0, 0, 1, 3, 4], items: [] }
  assert.equal(itemsHtml([box], { prefix: 'w0_', top: () => 0 }, () => undefined), wanted('BOX_PICTURE'))
  const made = (it) => itemsHtml([it], { prefix: 'w0_', top: () => 0 }, () => 'blob:s')
  assert.equal(made(box), wanted('BOX_MADE'))
  assert.equal(made({ ...box, h: 20 }), wanted('BOX_MADE_WHOLE'))
  // A dark page has one in its own color.
  assert.equal(darkHtml(made(box), DARK, 'ink', (id) => `blob:${id.length}`), made(box).replaceAll('abcdef', mapCss('#abcdef', 'fill', DARK).slice(1)).replace('blob:s', 'blob:43'))
  host.boxShadows = true
  // On a dark page a shadow is dark, as the text over it is light.
  assert.ok(darkHtml('<span class="w0_1" style="left:0px;top:0px;color:#dddddd;background:none">cast</span>', DARK).includes(`;color:${mapCss('#dddddd', 'fill', DARK)};background:none"`))
  assert.ok(darkHtml('<div class="rc" style="left:0px;box-shadow:9px 0 4px;color:#dddddd"></div>', DARK).includes(`;color:${mapCss('#dddddd', 'fill', DARK)}"`))
  const picture = (color) => `<div class="rc" style="left:0px;background:url('data:image/svg+xml,%3Csvg%3E%3Cg color=%22%23${color}%22%3E') 0 0/9px 9px no-repeat"></div>`
  assert.equal(darkHtml(picture('dddddd'), DARK), picture(mapCss('#dddddd', 'fill', DARK).slice(1)))
  // Text filled with a gradient is ink, whatever it says.
  const inked = (css, text) => `<span class="w0_1" style="left:0px;color:transparent;background:${css} 0px -9px/90px 40px no-repeat;-webkit-background-clip:text">${text}</span>`
  const gray = 'linear-gradient(90deg,#000000 10%,rgba(0,0,0,0.5) 90%)'
  assert.equal(darkHtml(inked(gray, gray), DARK), inked(mapCss(gray, 'ink', DARK), gray))
  const lineShadow = darkHtml('<path class="sh" fill="none" d="M0 0" stroke="#000000"/>', DARK)
  assert.ok(lineShadow.includes(`fill="none" d="M0 0" stroke="${mapCss('#000000', 'fill', DARK)}"`), lineShadow)
  const [white, black] = [(role) => mapCss('#ffffff', role, DARK), (role) => mapCss('#000000', role, DARK)]
  assert.ok(darkHtml(shape, DARK).includes(`(90deg,${white('fill')} 0%,${black('fill')} 100%)`))
  assert.ok(darkHtml(line, DARK).includes(`(90deg,${white('ink')} 0%,${black('ink')} 100%)`))
})

const { renderMarkdownCore } = await load('editors/markdown/renderCore.ts')
const mdHtml = (src) => renderMarkdownCore(src).blocks.map((b) => b.rawHtml).join('')
const texOf = (html) => [...html.matchAll(/data-tex="([^"]*)"/g)].map((m) => m[1])

test('Markdown reads TeX between dollars and leaves prices alone', () => {
  assert.deepEqual(texOf(mdHtml('Inline $x^2$ and \\(y\\).')), ['x^2', 'y'])
  assert.deepEqual(texOf(mdHtml('It costs $5 and $10.')), [])
  assert.deepEqual(texOf(mdHtml('The cost is $5.00, but $x$ is unknown.')), ['x'])
  assert.deepEqual(texOf(mdHtml('[a $3 link](https://a.test/$4) then $z$')), ['z'])
  assert.deepEqual(texOf(mdHtml('Escaped \\$x$ is text.')), [])
  const block = mdHtml('$$\n\\frac{a}{b}\n$$\n\nafter')
  assert.ok(block.includes('<div class="math-display" data-tex="\\frac{a}{b}">'), block)
  assert.deepEqual(texOf(mdHtml('\\[ a < b \\]')), ['a &lt; b'])
})

// ── editors/latex/prose.ts

const { latexProse } = await load('editors/latex/prose.ts')

property('LaTeX spelling keeps every offset and reads from where it is asked', string('ab \\${}[]%\n()*@verbgin', 80), (src) => {
  const out = latexProse(src)
  assert.equal(out.length, src.length)
  for (let i = 0; i < src.length; i++) assert.ok(out[i] === src[i] || out[i] === ' ', `${JSON.stringify(src)} changed at ${i}`)
  for (const from of [0, src.length >> 1, src.length]) assert.equal(latexProse(src, from), out.slice(from))
})

// ── editors/docx/sharedComments.ts

const { sharedThreads, numbered, sorted } = await load('editors/docx/sharedComments.ts')

test('shared comments: the file’s and the new ones, in the order of their text', () => {
  const note = (id, extra) => ({ id, author: 'Wes', date: '', text: id, paraId: `P${id}`, ...extra })
  const anchor = { index: 3, start: 0, text: 'old' }
  const file = [note('0', { replies: [note('1'), note('2')], resolved: false, anchor }), note('3', { replies: [note('4')], resolved: true, anchor }), note('5', { replies: [], resolved: false, anchor })]
  const made = (id, thread, number) => ({ id, number, thread, paraId: id, author: 'Bo', date: '', text: id })
  const shared = {
    notes: [made('b-1', null, '6'), made('b-2', '0', '7'), made('b-3', '3', '8')],
    deleted: ['1', '3'],
    resolved: { 0: true },
    places: {
      0: { at: [[[4], 2, 5]], text: 'new', lost: false },
      'b-1': { at: [[[2, 0, 1, 0], 3, 3]], text: 'was here', lost: true },
    },
  }
  const { threads, lost, deleted } = sharedThreads(file, shared)
  // A comment with no place in the text comes last, and one deleted takes its answers along.
  assert.deepEqual(threads.map((t) => [t.id, t.replies.map((r) => r.id), t.resolved, t.anchor.text]), [
    ['b-1', [], false, 'was here'],
    ['0', ['2', 'b-2'], true, 'new'],
    ['5', [], false, 'old'],
  ])
  assert.deepEqual([...lost], ['b-1'])
  assert.deepEqual([...deleted], ['1', '3', '4'])
  assert.deepEqual(numbered(threads, shared).map((t) => [t.id, t.replies.map((r) => r.id)]), [['6', []], ['0', ['2', '7']], ['5', []]])
  assert.equal(file[0].replies.length, 2, 'the file’s own are left as they were')
})
