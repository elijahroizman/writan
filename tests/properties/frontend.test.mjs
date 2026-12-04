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
const layout = await load('editors/pdf/viewer/layout.ts')
const { hiddenAfter, stepBack, leadingAutoSteps, stepDuration } = await load('editors/pptx/animations.ts')
const { fold, pageText, searchPageText } = await load('editors/pdf/ocr.ts')
const { decodeText, encodeText } = await load('lib/textdecode.ts')
const { TextFile } = await load('lib/textcodec.ts')
const { buildThreads } = await load('editors/docx/commentXml.ts')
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

property('fitZoom is always a finite zoom', tuple(elements(['auto', 'page-width', 'page-fit']), oneOf(constant(undefined), record({ width: anyNumber, height: anyNumber })), record({ width: anyNumber, height: anyNumber })), ([mode, page, viewport]) => {
  assert.ok(inZoomRange(layout.fitZoom(mode, page, viewport)))
})

const pages = array(record({ width: float(1, 3000, false), height: float(1, 3000, false) }), 40, 1)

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

test('the Word page window near page 0 settles (9d3cd722)', () => {
  const win = pageWindow([0, 16], 0, 1, 40, 3)
  assert.equal(win, null)
  assert.equal(pageWindow([0, 3], 0, 0, 4, 3), null)
})

// ── editors/pptx/animations.ts

const effect = record({ frame: int(0, 4), class: elements(['entr', 'exit', 'emph', 'path']), preset: int(0, 30), subtype: int(0, 8), delayMs: int(0, 5000), durationMs: int(0, 5000), paragraph: oneOf(constant(undefined), int(0, 2)) })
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
  const targets = new Set(ss.flatMap((s) => s.effects).map((e) => (e.paragraph == null ? String(e.frame) : `${e.frame}/p${e.paragraph}`)))
  for (const t of hidden) assert.ok(targets.has(t))
  for (const s of [...ss, undefined]) {
    const ms = stepDuration(s)
    assert.ok(Number.isFinite(ms) && ms >= 0)
  }
  // Nothing has played: every frame that enters first is hidden.
  for (const t of hiddenAfter(ss, 0)) assert.ok(ss.flatMap((s) => s.effects).some((e) => e.class === 'entr'), t)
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
  const boxes = page.runs.map((r) => r.box)
  const bounds = {
    x: Math.min(...boxes.map((r) => r.x)),
    y: Math.min(...boxes.map((r) => r.y)),
    right: Math.max(...boxes.map((r) => r.x + r.w)),
    bottom: Math.max(...boxes.map((r) => r.y + r.h)),
  }
  for (const q of [query, page.runs[0]?.text ?? '']) {
    for (const hit of searchPageText(page, q)) {
      assert.ok(hit.length >= 1)
      for (const b of hit) {
        assert.ok([b.x, b.y, b.w, b.h].every(Number.isFinite), JSON.stringify(b))
        // A hit across words on a line is their union, so it's inside the words' bounds.
        const e = 1e-6
        assert.ok(b.x >= bounds.x - e && b.y >= bounds.y - e && b.x + b.w <= bounds.right + e && b.y + b.h <= bounds.bottom + e, JSON.stringify(b))
      }
    }
  }
  if (page.runs.length && page.runs[0].text.trim()) assert.ok(searchPageText(page, page.runs[0].text).length >= 1)
})

// ── lib/textdecode.ts and lib/textcodec.ts

test('Windows-1252 maps all 256 bytes to 256 different characters and back', () => {
  const all = Uint8Array.from({ length: 256 }, (_, i) => i)
  const { text, encoding } = decodeText(Uint8Array.of(0x80, ...all))
  assert.equal(encoding, 'windows-1252')
  assert.equal(new Set(text.slice(1)).size, 256)
  assert.deepEqual(encodeText(text, 'windows-1252').bytes, Uint8Array.of(0x80, ...all))
})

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
    notes: notes.map(([paraId, inFile], i) => ({ id: String(i), author: 'A', date: '', text: `note ${i}`, paraId, inFile })),
    parentOf: new Map(links),
    done: new Set(notes.filter(([, inFile]) => inFile).map(([p]) => p)),
  }),
)

property('every comment lands in exactly one thread, even with reply cycles', commentSet, ({ notes, parentOf, done }) => {
  const anchorOf = (id) => ({ paraId: '', index: Number(id) % 3, start: Number(id), text: '' })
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

test('a two-comment reply cycle keeps both comments', () => {
  const notes = ['a', 'b'].map((p, i) => ({ id: String(i), author: '', date: '', text: '', paraId: p, inFile: true }))
  const threads = buildThreads(notes, new Map([['a', 'b'], ['b', 'a']]), new Set(), () => ({ paraId: '', index: 0, start: 0, text: '' }))
  assert.equal(threads.length, 1)
  assert.equal(threads[0].id, '0')
  assert.deepEqual(threads[0].replies.map((r) => r.id), ['1'])
})

test('an 8,000-note Word comment thread resolves in linear time (M6)', () => {
  const n = 8000
  const notes = Array.from({ length: n }, (_, i) => ({ id: String(i), author: 'A', date: '', text: `n${i}`, paraId: `p${i}`, inFile: true }))
  const parentOf = new Map()
  for (let i = 1; i < n; i++) parentOf.set(`p${i}`, `p${i - 1}`)
  const start = performance.now()
  const threads = buildThreads(notes, parentOf, new Set(), () => ({ paraId: '', index: 0, start: 0, text: '' }))
  const elapsed = performance.now() - start
  assert.equal(threads.length, 1)
  assert.equal(threads[0].id, '0')
  assert.equal(threads[0].replies.length, n - 1)
  assert.ok(elapsed < 500, `8,000-note chain took ${elapsed.toFixed(1)}ms (expected < 500ms)`)
})

// ── state/shortcuts.ts (C9)

const shortcuts = await load('state/shortcuts.ts')
const { SHORTCUTS, useShortcuts, keysFor, scopesOverlap, matchesShortcutKeys, isValidKeys } = shortcuts
const editable = SHORTCUTS.filter((s) => !s.fixed)
const fixed = SHORTCUTS.filter((s) => s.fixed)
const BY_FIXED = new Set(fixed.map((s) => s.id))
const someKeys = elements([...new Set([...SHORTCUTS.map((s) => s.keys), '⌘1', '⌘5', '⌘9', '⌥⌘1', '⇧⌘1', '⌘0', '⌃⌘Q', '⌘J', 'F5', ''])])

/** Shortcuts whose keys someone changed must not take keys a fixed shortcut answers. */
function assertFixedSafe(custom) {
  for (const f of fixed) assert.equal(keysFor(f.id, custom), f.keys, `${f.id} was changed`)
  for (const s of editable) {
    const keys = keysFor(s.id, custom)
    if (!keys || keys === s.keys) continue
    for (const f of fixed) assert.ok(!(scopesOverlap(f.scope, s.scope) && matchesShortcutKeys(f.keys, keys)), `${s.id} took ${keys} from ${f.id}`)
  }
}

const op = oneOf(
  map(tuple(elements(SHORTCUTS.map((s) => s.id)), someKeys), ([id, keys]) => ({ t: 'assign', id, keys })),
  map(elements(SHORTCUTS.map((s) => s.id)), (id) => ({ t: 'reset', id })),
  constant({ t: 'resetAll' }),
)

property('fixed shortcuts can never be taken or changed', array(op, 30), (ops) => {
  useShortcuts.getState().resetAll()
  for (const o of ops) {
    const before = useShortcuts.getState().custom
    if (o.t === 'assign') {
      const losers = useShortcuts.getState().assign(o.id, o.keys)
      assert.ok(losers.every((l) => !l.fixed))
      if (BY_FIXED.has(o.id)) assert.equal(useShortcuts.getState().custom, before)
    } else if (o.t === 'reset') useShortcuts.getState().reset(o.id)
    else useShortcuts.getState().resetAll()
    const custom = useShortcuts.getState().custom
    assertFixedSafe(custom)
    for (const id of Object.keys(custom)) assert.ok(!BY_FIXED.has(id), `${id} is fixed`)
    assert.deepEqual(JSON.parse(stored.get('workspace.shortcuts') ?? '{}'), custom)
  }
})
test('⌘1 to ⌘9 belong to "Go to tab" (C9)', () => {
  useShortcuts.getState().resetAll()
  const target = editable.find((s) => s.scope === 'app')
  for (let n = 1; n <= 9; n++) {
    assert.deepEqual(useShortcuts.getState().assign(target.id, `⌘${n}`), [])
    assert.equal(keysFor(target.id), target.keys)
  }
  assert.ok(matchesShortcutKeys('⌘1–9', '⌘7') && !matchesShortcutKeys('⌘1–9', '⌘0') && !matchesShortcutKeys('⌘1–9', '⇧⌘1'))
})

let fresh = 0
test('settings saved by anyone load without touching fixed shortcuts', async () => {
  for (const raw of ['{"undo":"⌘U","copy":"","tab-number":"⌘T"}', '{"new-tab":"⌘3","save":"⌘C","open":"⌥⌘O"}', '[1,2]', 'not json', '{"__proto__":{"x":1},"new":"⌘Z"}']) {
    stored.set('workspace.shortcuts', raw)
    const again = await import(new URL(`state/shortcuts.ts#${++fresh}`, src).href)
    const custom = again.useShortcuts.getState().custom
    for (const f of fixed) assert.ok(!(f.id in custom), `${f.id} loaded from ${raw}`)
    for (const [id, keys] of Object.entries(custom)) {
      const def = SHORTCUTS.find((s) => s.id === id)
      assert.ok(def && !def.fixed && (keys === '' || isValidKeys(keys)))
      for (const f of fixed) assert.ok(!(keys && scopesOverlap(f.scope, def.scope) && matchesShortcutKeys(f.keys, keys)), `${id}=${keys} loaded`)
    }
  }
  stored.clear()
})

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

test('script, file and data links are refused', () => {
  for (const url of ['javascript:alert(1)', 'JAVASCRIPT:alert(1)', 'file:///etc/passwd', 'data:text/html,<b>', ' https://x', 'vbscript:x', '\u0000https://x'])
    assert.equal(isWebLink(url), false, url)
})
