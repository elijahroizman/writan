// A page's text as the selection uses it: glyphs in reading order, grouped into lines, with a tree
// of columns and bands to find the line under a point. Built from the glyph positions PDFium gives
// (and words recognized on a scanned page), not from the browser's text layout, so a selection
// covers exactly the glyphs drawn and copies them in the order they are read.
//
// Coordinates are display points (the page as shown, from its top-left corner), like the rest of
// the viewer. Lines that run another way than the page's main text (a label turned on its side, a
// page of text turned in a portrait page) are measured in their own frame: `u` along the line, `v`
// across it, so the same rules work for every direction.

import type { Box } from '../engine/protocol'

/** What the worker sends for a page: one entry per PDFium character, in PDFium's order. */
export interface PageGlyphs {
  /** The character's code point. */
  codes: Uint32Array
  /** x, y, w, h per character; NaN for characters without a box (spaces and line breaks PDFium adds). */
  boxes: Float32Array
  /** GLYPH_* bits. */
  flags: Uint8Array
  /**
   * On pages with right-to-left text: the place of each character's text object in the order the
   * page draws them (-1 for none). PDFs write a line's runs in the order they're read.
   */
  order?: Int32Array
}

/** Bits 0 and 1: the way the text runs, in quarter turns clockwise from left to right. */
export const GLYPH_DIR = 3
/** PDFium added it: a space between words or a line break. */
export const GLYPH_ADDED = 4
/** A hyphen PDFium found at the end of a line, where a word was broken. */
export const GLYPH_HYPHEN = 8

/** Ids of glyphs recognized on a scanned page start here: past any PDFium character's index. */
export const OCR_BASE = 1 << 24

/** A word recognized on a scanned page. `at` is where its text starts in the recognized text. */
export interface RecognizedWord {
  text: string
  box: Box
  /** The recognized line it is on. */
  line: number
  /** Its letters go down the page. */
  vertical?: boolean
  at: number
}

export interface Line {
  /** Positions [start, end) in reading order. */
  start: number
  end: number
  /** Bounds of its glyphs, display points. */
  box: Box
  /** Quarter turns clockwise from left to right. */
  dir: number
  /** Right-to-left text: its glyphs go from right to left. */
  rtl: boolean
  /** Paragraph number; lines of one paragraph share it. */
  para: number
  /** In the page's main direction, so it's in the tree below, not an aside. */
  main: boolean
  /** Its glyphs' usual extent across the text, in its own frame: leaves out a tall glyph or a superscript. */
  core: { v0: number; v1: number }
}

/** Lines grouped for finding the one under a point: columns side by side, bands one above the other, rows in a band. */
export type Node = { kind: 'columns' | 'bands'; children: Node[]; lo: number; hi: number; lo2: number; hi2: number } | { kind: 'rows'; rows: number[][]; lo: number; hi: number; lo2: number; hi2: number }

export interface PageText {
  /** Glyph positions, in reading order. Spaces between words have no box (NaN). */
  size: number
  ids: Int32Array
  codes: Uint32Array
  boxes: Float32Array
  lineOf: Int32Array
  lines: Line[]
  /** The page's main direction (quarter turns), the frame `tree` is in. */
  dir: number
  tree: Node | null
  /** Position of each PDFium character id, -1 if it isn't selectable. */
  ownPos: Int32Array
  /** Position of each recognized glyph by id - OCR_BASE. */
  ocrPos: Map<number, number>
  /** Positions of hyphens PDFium found breaking a word at the end of a line. */
  broken: Set<number>
}

// ── Frames

/** A box in a direction's frame: u along the text, v across it (down the lines). */
interface Frame {
  u0: number
  u1: number
  v0: number
  v1: number
}

function frame(dir: number, x: number, y: number, w: number, h: number): Frame {
  switch (dir & 3) {
    case 1:
      // Text runs down; the next line is to its left.
      return { u0: y, u1: y + h, v0: -(x + w), v1: -x }
    case 2:
      return { u0: -(x + w), u1: -x, v0: -(y + h), v1: -y }
    case 3:
      // Text runs up; the next line is to its right.
      return { u0: -(y + h), u1: -y, v0: x, v1: x + w }
    default:
      return { u0: x, u1: x + w, v0: y, v1: y + h }
  }
}

/** A point in a direction's frame. */
export function framePoint(dir: number, x: number, y: number): { u: number; v: number } {
  switch (dir & 3) {
    case 1:
      return { u: y, v: -x }
    case 2:
      return { u: -x, v: -y }
    case 3:
      return { u: -y, v: x }
    default:
      return { u: x, v: y }
  }
}

const RTL_CHAR = /[֐-ࣿיִ-﷿ﹰ-﻿]/
const LTR_CHAR = /[A-Za-zÀ-ɏͰ-ϿЀ-ӿ]/
const SPACE = 0x20
const isSpace = (code: number) => code === SPACE || code === 0xa0 || code === 0x3000 || (code >= 0x2000 && code <= 0x200b)

// ── Building

/** Two glyphs further apart than this many line heights aren't on one line: a column gap, a table cell. */
const GAP_SPLIT = 1.2
/** A gap this many line heights wide between two glyphs is a space, if the PDF has none. */
const GAP_SPACE = 0.22

interface Glyph {
  id: number
  code: number
  x: number
  y: number
  w: number
  h: number
  dir: number
  hyphen: boolean
  /** Id of a space that came after it in the PDF, or -1. */
  spaceAfter: number
  /** Id of the space that came before it in the PDF, or -1: a space goes between two glyphs that share one. */
  spaceBefore: number
  /** PDFium (or recognition) started a new line before it. */
  breakBefore: boolean
  /** Its text object's place in the order the page draws them, or -1. */
  obj: number
}

interface Segment {
  dir: number
  /** Letters stacked down the page without being turned (vertical Chinese or Japanese). */
  stacked: boolean
  glyphs: Glyph[]
  f: Frame
  /** Height of its first glyph, across the text. */
  h: number
  /** Its first glyph's extent across the text. */
  base: { v0: number; v1: number }
}

function glyphFrame(g: Glyph, dir: number) {
  return frame(dir, g.x, g.y, g.w, g.h)
}

/** Reads the worker's glyphs and the words recognized on the page into one stream. */
function collect(own: PageGlyphs | null, words: RecognizedWord[], width: number, height: number): Glyph[] {
  const out: Glyph[] = []
  if (own) {
    const n = own.codes.length
    let last: Glyph | null = null
    let broke = false
    let space = -1
    for (let i = 0; i < n; i++) {
      const code = own.codes[i]
      const f = own.flags[i]
      const x = own.boxes[i * 4]
      const y = own.boxes[i * 4 + 1]
      const w = own.boxes[i * 4 + 2]
      const h = own.boxes[i * 4 + 3]
      if (code === 13 || code === 10) {
        broke = true
        continue
      }
      if (Number.isNaN(w) || Number.isNaN(h)) {
        // A space without a box separates words.
        if (last && isSpace(code)) last.spaceAfter = space = i
        continue
      }
      if (code === 0xfffe || code === 0xfeff) continue
      const hyphen = (f & GLYPH_HYPHEN) !== 0 || code === 2
      if (!hyphen && code < 0x20) continue
      // Printer's marks and the like outside the page aren't part of what you can read.
      const cx = x + w / 2
      const cy = y + h / 2
      if (cx < 0 || cy < 0 || cx > width || cy > height) continue
      const g: Glyph = { id: i, code: hyphen ? 0x2d : isSpace(code) ? SPACE : code, x, y, w: Math.max(w, 0.01), h: Math.max(h, 0.01), dir: f & GLYPH_DIR, hyphen, spaceAfter: -1, spaceBefore: space, breakBefore: broke, obj: own.order?.[i] ?? -1 }
      broke = false
      space = -1
      // A space drawn in the PDF keeps its place, so it sorts in between the words it's between.
      if (g.code === SPACE) {
        if (last) last.spaceAfter = space = i
        if (!last || last.code === SPACE) continue
      }
      last = g
      out.push(g)
    }
  }
  let lastWord: RecognizedWord | null = null
  let prev: Glyph | null = null
  for (const word of words) {
    const chars = [...word.text]
    if (!chars.length) continue
    const between = prev && lastWord && lastWord.line === word.line ? OCR_BASE + word.at - 1 : -1
    if (prev && between !== -1) prev.spaceAfter = between
    const rtl = RTL_CHAR.test(word.text) && !LTR_CHAR.test(word.text)
    const n = chars.length
    let unit = word.at
    for (let k = 0; k < n; k++) {
      const ch = chars[k]
      const { x, y, w, h } = word.box
      // Recognition gives a box per word; its letters are spread evenly across it.
      const at = rtl ? n - 1 - k : k
      const box = word.vertical ? { x, y: y + (h * at) / n, w, h: h / n } : { x: x + (w * at) / n, y, w: w / n, h }
      const g: Glyph = { id: OCR_BASE + unit, code: ch.codePointAt(0)!, ...box, dir: word.vertical ? 1 : 0, hyphen: false, spaceAfter: -1, spaceBefore: k === 0 ? between : -1, breakBefore: k === 0 && lastWord?.line !== word.line, obj: -1 }
      out.push(g)
      prev = g
      unit += ch.length
    }
    lastWord = word
  }
  return out
}

/** Glyphs in the order the PDF has them, cut into pieces of lines. */
function segments(glyphs: Glyph[]): Segment[] {
  const out: Segment[] = []
  let seg: Segment | null = null
  for (const g of glyphs) {
    if (seg) {
      const f = glyphFrame(g, seg.dir)
      const h = seg.h
      const mid = (f.v0 + f.v1) / 2
      const sameWay = g.dir === seg.dir || (seg.stacked && g.dir === 0)
      let across: boolean
      let along = f.u0 <= seg.f.u1 + h * GAP_SPLIT && f.u1 >= seg.f.u0 - h * GAP_SPLIT
      if (g.breakBefore) {
        // PDFium started a new line: only one that goes on from the last glyph, overlapping it
        // across (a superscript drawn on its own), is still this line.
        const last = glyphFrame(seg.glyphs[seg.glyphs.length - 1], seg.dir)
        across = Math.min(f.v1, last.v1) - Math.max(f.v0, last.v0) >= Math.min(f.v1 - f.v0, last.v1 - last.v0) * 0.5
        const forward = f.u0 >= last.u1 - h * 0.5 && f.u0 - last.u1 <= h * GAP_SPLIT
        const backward = isRtlCode(g.code) && f.u1 <= last.u0 + h * 0.5 && last.u0 - f.u1 <= h * GAP_SPLIT
        along &&= forward || backward
      } else {
        // Measured against the line's first glyph, so one tall glyph (×, a bracket) doesn't draw
        // the next line in.
        const baseMid = (seg.base.v0 + seg.base.v1) / 2
        across = (mid >= seg.base.v0 - h * 0.1 && mid <= seg.base.v1 + h * 0.1) || (baseMid >= f.v0 && baseMid <= f.v1 && f.v1 - f.v0 < h * 3)
      }
      if (sameWay && across && along) {
        seg.glyphs.push(g)
        seg.f = { u0: Math.min(seg.f.u0, f.u0), u1: Math.max(seg.f.u1, f.u1), v0: Math.min(seg.f.v0, f.v0), v1: Math.max(seg.f.v1, f.v1) }
        continue
      }
      // A second letter straight below the first, not turned: vertical writing.
      if (seg.glyphs.length === 1 && g.dir === 0 && seg.dir === 0) {
        const a = seg.glyphs[0]
        const below = g.y >= a.y + a.h * 0.6 && g.y - (a.y + a.h) < a.h * 0.6 && Math.abs(g.x + g.w / 2 - (a.x + a.w / 2)) < a.w * 0.5
        if (below) {
          seg.dir = 1
          seg.stacked = true
          seg.glyphs.push(g)
          const fa = glyphFrame(a, 1)
          const fg = glyphFrame(g, 1)
          seg.f = { u0: Math.min(fa.u0, fg.u0), u1: Math.max(fa.u1, fg.u1), v0: Math.min(fa.v0, fg.v0), v1: Math.max(fa.v1, fg.v1) }
          seg.h = fa.v1 - fa.v0
          seg.base = { v0: fa.v0, v1: fa.v1 }
          continue
        }
      }
    }
    const f = glyphFrame(g, g.dir)
    seg = { dir: g.dir, stacked: false, glyphs: [g], f, h: f.v1 - f.v0, base: { v0: f.v0, v1: f.v1 } }
    out.push(seg)
  }
  return out
}

/** Joins pieces of one line the PDF draws apart (a word in another font drawn after the rest). */
function joinSegments(segs: Segment[]): Segment[] {
  const n = segs.length
  const parent = Array.from({ length: n }, (_, i) => i)
  const root = (i: number) => {
    while (parent[i] !== i) i = parent[i] = parent[parent[i]]
    return i
  }
  const mid = (s: Segment) => (s.f.v0 + s.f.v1) / 2
  const order = Array.from({ length: n }, (_, i) => i).sort((a, b) => segs[a].dir - segs[b].dir || mid(segs[a]) - mid(segs[b]))
  for (let a = 0; a < n; a++) {
    const s = segs[order[a]]
    for (let b = a + 1; b < n; b++) {
      const t = segs[order[b]]
      if (t.dir !== s.dir || mid(t) - mid(s) > Math.min(s.h, t.h) * 0.3) break
      const overlap = Math.min(s.f.v1, t.f.v1) - Math.max(s.f.v0, t.f.v0)
      if (overlap < Math.min(s.h, t.h) * 0.5) continue
      const h = Math.max(s.h, t.h)
      if (t.f.u0 > s.f.u1 + h * GAP_SPLIT || s.f.u0 > t.f.u1 + h * GAP_SPLIT) continue
      const [ra, rb] = [root(order[a]), root(order[b])]
      if (ra !== rb) parent[Math.max(ra, rb)] = Math.min(ra, rb)
    }
  }
  const groups = new Map<number, Segment[]>()
  for (let i = 0; i < n; i++) {
    const r = root(i)
    const g = groups.get(r)
    if (g) g.push(segs[i])
    else groups.set(r, [segs[i]])
  }
  const out: Segment[] = []
  for (const group of groups.values()) {
    if (group.length === 1) {
      out.push(group[0])
      continue
    }
    group.sort((a, b) => a.f.u0 - b.f.u0)
    const first = group[0]
    const f = { ...first.f }
    let h = first.h
    for (const part of group) {
      f.u0 = Math.min(f.u0, part.f.u0)
      f.u1 = Math.max(f.u1, part.f.u1)
      f.v0 = Math.min(f.v0, part.f.v0)
      f.v1 = Math.max(f.v1, part.f.v1)
      h = Math.max(h, part.h)
    }
    out.push({
      dir: first.dir,
      stacked: first.stacked,
      glyphs: group.flatMap((s) => s.glyphs),
      f,
      h,
      base: first.base,
    })
  }
  return out
}

const median = (values: number[]) => {
  if (!values.length) return 0
  values.sort((a, b) => a - b)
  return values[values.length >> 1]
}

/** A line while the page is being built: its glyphs in order, and its middle band across the text. */
interface Draft {
  seg: Segment
  glyphs: Glyph[]
  /** Each glyph's frame in the line's direction, as they stand. */
  frames: Frame[]
  /** Glyphs and the spaces between them (no box), in the order they're read. */
  items: Glyph[]
  box: Box
  rtl: boolean
  /** Its glyphs' usual extent across the text: leaves out a drop cap or a superscript. */
  core: { v0: number; v1: number }
  /** Its frame in the page's main direction. */
  m: Frame
  index: number
}

function draft(seg: Segment, mainDir: number, index: number): Draft {
  let strongRtl = 0
  let strongLtr = 0
  for (const g of seg.glyphs) {
    if (isRtlCode(g.code)) strongRtl++
    else if (isLtrCode(g.code)) strongLtr++
  }
  const rtl = strongRtl > strongLtr
  // The glyphs in the order they stand, left to right along the line. PDFium's own order can't
  // be trusted for mixed directions: it turns English words round in a right-to-left paragraph.
  let frames = seg.glyphs.map((g) => glyphFrame(g, seg.dir))
  let glyphs = seg.glyphs
  let sorted = true
  for (let i = 1; i < frames.length && sorted; i++) sorted = frames[i].u0 + frames[i].u1 >= frames[i - 1].u0 + frames[i - 1].u1
  if (!sorted) {
    const order = Array.from({ length: glyphs.length }, (_, i) => i)
    order.sort((a, b) => frames[a].u0 + frames[a].u1 - frames[b].u0 - frames[b].u1 || a - b)
    glyphs = order.map((i) => seg.glyphs[i])
    frames = order.map((i) => frames[i])
  }
  const core = { v0: median(frames.map((f) => f.v0)), v1: median(frames.map((f) => f.v1)) }
  // Spaces where the PDF has one between two glyphs, or a gap; none at either end, nor two together.
  const visual: Glyph[] = []
  let prev = -1
  glyphs.forEach((g, k) => {
    if (g.code === SPACE) return
    if (prev !== -1) {
      const a = glyphs[prev]
      const gap = frames[k].u0 - frames[prev].u1
      // Only spaces were skipped since prev.
      const drawn = k > prev + 1 ? glyphs[prev + 1] : null
      // A space the PDF has between these two glyphs, in either order (right-to-left text).
      const shared = a.spaceAfter !== -1 && a.spaceAfter === g.spaceBefore ? a.spaceAfter : g.spaceAfter !== -1 && g.spaceAfter === a.spaceBefore ? g.spaceAfter : -1
      const id = drawn ? drawn.id : shared
      // Chinese and Japanese don't put spaces between words: only one the PDF has counts there.
      const guessed = !(isCjk(a.code) && isCjk(g.code)) && gap > (core.v1 - core.v0) * GAP_SPACE
      if (drawn || id !== -1 || guessed) visual.push({ ...a, id, code: SPACE, w: NaN })
    }
    visual.push(g)
    prev = k
  })
  let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity]
  for (const g of glyphs) {
    if (g.x < x0) x0 = g.x
    if (g.y < y0) y0 = g.y
    if (g.x + g.w > x1) x1 = g.x + g.w
    if (g.y + g.h > y1) y1 = g.y + g.h
  }
  const box = { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
  return { seg, glyphs, frames, items: strongRtl ? readingOrder(visual, rtl) : visual, rtl, core, box, m: frame(mainDir, box.x, box.y, box.w, box.h), index }
}

/**
 * A line with right-to-left letters, in the order it's read. Drawn as several text objects, its
 * runs are read in the order the page draws them, each run's glyphs by its own direction (and a
 * space between two runs goes with the first). Drawn as one, it's worked out from the letters.
 */
function readingOrder(visual: Glyph[], rtl: boolean): Glyph[] {
  if (visual.some((g) => g.code !== SPACE && g.obj < 0)) return logical(visual, rtl)
  const runs: { glyphs: Glyph[]; obj: number }[] = []
  /** The space after each run, before the next one along the line. */
  const gapAfter: (Glyph | null)[] = []
  let space: Glyph | null = null
  for (const g of visual) {
    if (g.code === SPACE) {
      space = g
      continue
    }
    const run = runs[runs.length - 1]
    if (run && run.obj === g.obj) {
      if (space) run.glyphs.push(space)
      run.glyphs.push(g)
    } else {
      if (run) gapAfter[runs.length - 1] = space
      runs.push({ glyphs: [g], obj: g.obj })
    }
    space = null
  }
  // Side by side, runs that read the same way are one: a right-to-left word the PDF draws in
  // pieces is drawn left to right, so its pieces' order says nothing.
  const way = (run: { glyphs: Glyph[] }) => {
    const letters = run.glyphs.filter((g) => isRtlCode(g.code) || isLtrCode(g.code))
    return !letters.length ? 'none' : letters.filter((g) => isRtlCode(g.code)).length * 2 > letters.length ? 'rtl' : 'ltr'
  }
  // Merging runs of the same direction preserves that direction. Append each run once
  // instead of copying a growing suffix for every piece of a word.
  let last = 0
  let direction = way(runs[0])
  for (let i = 1; i < runs.length; i++) {
    const w = way(runs[i])
    const gap = gapAfter[i - 1]
    if (w !== 'none' && w === direction) {
      const prev = runs[last]
      if (gap) prev.glyphs.push(gap)
      for (const g of runs[i].glyphs) prev.glyphs.push(g)
      prev.obj = Math.min(prev.obj, runs[i].obj)
    } else {
      gapAfter[last] = gap
      runs[++last] = runs[i]
      direction = w
    }
  }
  runs.length = last + 1
  gapAfter.length = last
  if (runs.length < 2) return logical(visual, rtl)
  const order = runs.map((_, i) => i).sort((a, b) => runs[a].obj - runs[b].obj || a - b)
  const out: Glyph[] = []
  order.forEach((ri, k) => {
    if (k) {
      const prev = order[k - 1]
      const between = Math.abs(prev - ri) === 1 ? gapAfter[Math.min(prev, ri)] : (gapAfter[prev] ?? gapAfter[ri - 1] ?? null)
      if (between) out.push(between)
    }
    const glyphs = runs[ri].glyphs
    const letters = glyphs.filter((g) => g.code !== SPACE)
    const rtl = letters.filter((g) => isRtlCode(g.code)).length * 2 > letters.length
    for (const g of logical(glyphs, rtl)) out.push(g)
  })
  return out
}

/**
 * Glyphs standing left to right, put in the order they're read: the Unicode bidirectional
 * algorithm's levels, worked out from the letters as they stand, then its reversals undone from
 * the lowest level up. Right-to-left letters sit a level above a left-to-right line's, numbers
 * and left-to-right letters a level above a right-to-left line's, and a number next to
 * right-to-left letters goes with them. Spaces and punctuation take the level of the letters on
 * both sides when those agree, and the line's otherwise.
 */
export function logical<T extends { code: number }>(visual: T[], rtl: boolean): T[] {
  const R = 1
  const L = 0
  const EN = 2
  const N = -1
  const kind = visual.map((g) => (isDigit(g.code) ? EN : isNumberSeparator(g.code) ? N : isRtlCode(g.code) ? R : isStrongLtr(g.code) ? L : N))
  // A separator between two digits of one kind is part of the number (١٢٬٣٤٥٫٦٧, 1,234.5).
  const western = (c: number) => c >= 0x30 && c <= 0x39
  for (let i = 1; i + 1 < kind.length; i++) {
    const [a, b] = [visual[i - 1].code, visual[i + 1].code]
    if (kind[i - 1] === EN && kind[i + 1] === EN && western(a) === western(b) && isNumberSeparator(visual[i].code)) kind[i] = EN
  }
  const base = rtl ? R : L
  // A number goes with right-to-left letters on either side of it (across spaces and other numbers).
  // Resolve each stretch between strong letters once, even for a long string of digits.
  const dir = kind.slice()
  for (let i = 0; i < kind.length; ) {
    if (kind[i] === R || kind[i] === L) {
      i++
      continue
    }
    let j = i
    while (j < kind.length && kind[j] !== R && kind[j] !== L) j++
    const numberDir = rtl || kind[i - 1] === R || kind[j] === R ? R : L
    for (; i < j; i++) if (kind[i] === EN) dir[i] = numberDir
  }
  for (let i = 0; i < dir.length; ) {
    if (dir[i] !== N) {
      i++
      continue
    }
    let j = i
    while (j < dir.length && dir[j] === N) j++
    const before = i > 0 ? dir[i - 1] : base
    const after = j < dir.length ? dir[j] : base
    dir.fill(before === after ? before : base, i, j)
    i = j
  }
  const level = dir.map((d, i) => {
    if (kind[i] === EN && d === R) return 2
    if (rtl) return d === R ? 1 : 2
    return d === R ? 1 : 0
  })
  let items = visual.map((g, i) => ({ g, level: level[i] }))
  const top = level.includes(2) ? 2 : level.includes(1) ? 1 : 0
  for (let at = 1; at <= top; at++) {
    const next: typeof items = []
    for (let i = 0; i < items.length; ) {
      if (items[i].level < at) {
        next.push(items[i++])
        continue
      }
      let j = i
      while (j < items.length && items[j].level >= at) j++
      for (let k = j - 1; k >= i; k--) next.push(items[k])
      i = j
    }
    items = next
  }
  return items.map((x) => x.g)
}

const isCjk = (c: number) => (c >= 0x3000 && c <= 0x30ff) || (c >= 0x3400 && c <= 0x9fff) || (c >= 0xf900 && c <= 0xfaff) || (c >= 0xff00 && c <= 0xffef) || (c >= 0x20000 && c <= 0x3ffff)
/** Digits, Western and Arabic-Indic: they read left to right inside right-to-left text. */
const isDigit = (c: number) => (c >= 0x30 && c <= 0x39) || (c >= 0x660 && c <= 0x669) || (c >= 0x6f0 && c <= 0x6f9)
/** Commas, points and the like that join the parts of a number, Arabic ones too. */
const isNumberSeparator = (c: number) => c === 0x2c || c === 0x2e || c === 0x3a || c === 0x2f || c === 0x60c || c === 0x66b || c === 0x66c
const isRtlCode = (c: number) => ((c >= 0x590 && c <= 0x8ff) || (c >= 0xfb1d && c <= 0xfdff) || (c >= 0xfe70 && c <= 0xfeff)) && !isDigit(c)
const isLtrCode = (c: number) => (c >= 0x41 && c <= 0x5a) || (c >= 0x61 && c <= 0x7a) || (c >= 0xc0 && c <= 0x24f) || (c >= 0x370 && c <= 0x4ff)
/** Letters and digits that read left to right. */
const isStrongLtr = (c: number) => !isRtlCode(c) && (isLtrCode(c) || isDigit(c) || (c > 0x24f && /[\p{L}\p{N}]/u.test(String.fromCodePoint(c))))

/** The line's middle band in the page's main frame (its full extent for a line turned another way). */
function coreIn(d: Draft, mainDir: number) {
  if (d.seg.dir !== mainDir) return { v0: d.m.v0, v1: d.m.v1 }
  return d.core
}

/** Columns and bands of lines, as they're read. */
function cut(lines: Draft[], mainDir: number, unit: number): Node {
  const bounds = { lo: Infinity, hi: -Infinity, lo2: Infinity, hi2: -Infinity }
  const wide = unit * 5
  let totalWide = 0
  let rtl = 0
  for (const l of lines) {
    const { u0, u1, v0, v1 } = l.m
    bounds.lo = Math.min(bounds.lo, u0)
    bounds.hi = Math.max(bounds.hi, u1)
    bounds.lo2 = Math.min(bounds.lo2, v0)
    bounds.hi2 = Math.max(bounds.hi2, v1)
    if (u1 - u0 >= wide) totalWide++
    if (l.rtl) rtl++
  }
  // median uses the upper middle width. Each column needs at least two lines, at
  // least half of them wide. A table of short cells can skip the column search.
  if (lines.length >= 4 && totalWide * 2 >= lines.length) {
    const byU = lines.slice().sort((a, b) => a.m.u0 - b.m.u0)
    let best: { at: number; width: number } | null = null
    let reach = -Infinity
    let leftWide = 0
    for (let i = 1; i < byU.length; i++) {
      const { u0, u1 } = byU[i - 1].m
      reach = Math.max(reach, u1)
      if (u1 - u0 >= wide) leftWide++
      // At a positive gap all earlier lines end at or before reach, and every
      // remaining line starts after it. Count the two medians without sorting.
      const gap = byU[i].m.u0 - reach
      const right = byU.length - i
      if (i < 2 || right < 2 || leftWide * 2 < i || (totalWide - leftWide) * 2 < right) continue
      if (gap >= unit * 0.8 && (!best || gap > best.width)) best = { at: reach, width: gap }
    }
    if (best) {
      // Keep the original order for ties when sorting bands and rows.
      const left: Draft[] = []
      const right: Draft[] = []
      for (const l of lines) (l.m.u1 <= best.at ? left : right).push(l)
      const sides = [cut(left, mainDir, unit), cut(right, mainDir, unit)]
      if (rtl * 2 > lines.length) sides.reverse()
      return { kind: 'columns', children: sides, ...bounds }
    }
  }
  if (lines.length > 1) {
    // Bands: gaps across the whole region, at the widest of them (and any nearly as wide), so a
    // title over two columns comes off before the columns are told apart.
    const byV = lines.slice().sort((a, b) => coreIn(a, mainDir).v0 - coreIn(b, mainDir).v0)
    const gaps: { after: number; size: number }[] = []
    let widest = 0
    let bottom = coreIn(byV[0], mainDir).v1
    for (let i = 1; i < byV.length; i++) {
      const c = coreIn(byV[i], mainDir)
      if (c.v0 > bottom) {
        widest = Math.max(widest, c.v0 - bottom)
        gaps.push({ after: i, size: c.v0 - bottom })
      }
      bottom = Math.max(bottom, c.v1)
    }
    if (gaps.length) {
      const cuts = gaps.filter((g) => g.size >= widest * 0.85 - 0.01).map((g) => g.after)
      const children: Node[] = []
      let from = 0
      for (const at of [...cuts, byV.length]) {
        children.push(cut(byV.slice(from, at), mainDir, unit))
        from = at
      }
      return { kind: 'bands', children, ...bounds }
    }
  }
  // Rows of lines that overlap across the text (a table row, a superscript, a drop cap), each read
  // along the text.
  const byV = lines.slice().sort((a, b) => coreIn(a, mainDir).v0 - coreIn(b, mainDir).v0 || a.m.u0 - b.m.u0)
  const rows: Draft[][] = []
  for (const l of byV) {
    const c = coreIn(l, mainDir)
    const row = rows[rows.length - 1]
    const joins = row?.some((o) => {
      const oc = coreIn(o, mainDir)
      return Math.min(c.v1, oc.v1) - Math.max(c.v0, oc.v0) >= Math.min(c.v1 - c.v0, oc.v1 - oc.v0) * 0.5
    })
    if (joins) row.push(l)
    else rows.push([l])
  }
  for (const row of rows) {
    const rtl = row.filter((l) => l.rtl).length * 2 > row.length
    row.sort((a, b) => (rtl ? b.m.u1 - a.m.u1 : a.m.u0 - b.m.u0))
  }
  return { kind: 'rows', rows: rows.map((r) => r.map((l) => l.index)), ...bounds }
}

function flatten(node: Node, out: number[]) {
  if (node.kind === 'rows') for (const row of node.rows) for (const line of row) out.push(line)
  else for (const child of node.children) flatten(child, out)
}

function renumber(node: Node, map: Int32Array) {
  if (node.kind === 'rows') node.rows = node.rows.map((r) => r.map((i) => map[i]))
  else node.children.forEach((c) => renumber(c, map))
}

/**
 * The page's text in reading order. `own` is what PDFium has for the page (null on a page whose
 * text hasn't been read), `words` what was recognized on it, in reading order.
 */
export function buildPageText(own: PageGlyphs | null, words: RecognizedWord[], width: number, height: number): PageText {
  const glyphs = collect(own, words, width, height)
  const segs = joinSegments(segments(glyphs))
  // The page's main direction is the one most of its glyphs go.
  const count = [0, 0, 0, 0]
  for (const s of segs) count[s.dir] += s.glyphs.length
  const mainDir = count.indexOf(Math.max(...count))
  const drafts = segs.map((s, i) => draft(s, mainDir, i))
  const main = drafts.filter((d) => d.seg.dir === mainDir)
  const unit = median(main.map((d) => d.core.v1 - d.core.v0)) || 10
  const tree = main.length ? cut(main, mainDir, unit) : null
  const order: number[] = []
  if (tree) flatten(tree, order)
  // Lines turned another way (a label on its side, a stamp in the margin) come after the page's
  // main text, each way read in its own frame.
  for (const dir of [1, 2, 3, 0].map((d) => (mainDir + d) & 3)) {
    if (dir === mainDir) continue
    const aside = drafts.filter((d) => d.seg.dir === dir).map((d) => ({ ...d, m: frame(dir, d.box.x, d.box.y, d.box.w, d.box.h) }))
    if (aside.length) flatten(cut(aside, dir, unit), order)
  }
  // Lines renumbered in reading order.
  const newIndex = new Int32Array(drafts.length)
  order.forEach((d, i) => (newIndex[d] = i))
  if (tree) renumber(tree, newIndex)

  let size = 0
  const spaced: Glyph[][] = order.map((d) => {
    size += drafts[d].items.length
    return drafts[d].items
  })
  const ids = new Int32Array(size)
  const codes = new Uint32Array(size)
  const boxes = new Float32Array(size * 4)
  const lineOf = new Int32Array(size)
  const ownPos = new Int32Array(own?.codes.length ?? 0).fill(-1)
  const ocrPos = new Map<number, number>()
  const broken = new Set<number>()
  const lines: Line[] = []
  let p = 0
  spaced.forEach((items, li) => {
    const d = drafts[order[li]]
    const start = p
    for (const g of items) {
      lineOf[p] = li
      if (g.code === SPACE) {
        ids[p] = g.id
        codes[p] = SPACE
        boxes.fill(NaN, p * 4, p * 4 + 4)
      } else {
        ids[p] = g.id
        codes[p] = g.code
        boxes[p * 4] = g.x
        boxes[p * 4 + 1] = g.y
        boxes[p * 4 + 2] = g.w
        boxes[p * 4 + 3] = g.h
        if (g.hyphen) broken.add(p)
      }
      const id = ids[p]
      if (id >= OCR_BASE) ocrPos.set(id - OCR_BASE, p)
      else if (id >= 0 && id < ownPos.length) ownPos[id] = p
      p++
    }
    lines.push({ start, end: p, box: d.box, dir: d.seg.dir, rtl: d.rtl, para: 0, main: d.seg.dir === mainDir, core: d.core })
  })
  const text: PageText = { size, ids, codes, boxes, lineOf, lines, dir: mainDir, tree, ownPos, ocrPos, broken }
  paragraphs(text)
  return text
}


const SENTENCE_END = /[.!?:;。！？」』"”)]$/

/** Numbers the lines' paragraphs: a new one after a wider gap, an indent, a short last line, or a column. */
function paragraphs(text: PageText) {
  let para = 0
  let prev: Line | null = null
  for (const line of text.lines) {
    if (prev && breaksBefore(text, prev, line)) para++
    line.para = para
    prev = line
  }
}

function breaksBefore(text: PageText, a: Line, b: Line): boolean {
  if (a.dir !== b.dir) return true
  const fa = { ...frame(a.dir, a.box.x, a.box.y, a.box.w, a.box.h), ...a.core }
  const fb = { ...frame(b.dir, b.box.x, b.box.y, b.box.w, b.box.h), ...b.core }
  const ha = fa.v1 - fa.v0
  const hb = fb.v1 - fb.v0
  // Not the next line down: another column, or a row of a table.
  if (fb.v0 < fa.v1 - Math.min(ha, hb) * 0.5) return true
  if (fb.v0 - fa.v1 > Math.min(ha, hb) * 0.6) return true
  if (Math.max(ha, hb) > Math.min(ha, hb) * 1.15) return true
  const overlap = Math.min(fa.u1, fb.u1) - Math.max(fa.u0, fb.u0)
  if (overlap < Math.min(fa.u1 - fa.u0, fb.u1 - fb.u0) * 0.3) return true
  // A first-line indent starts a paragraph.
  if (fb.u0 > fa.u0 + hb * 0.8) return true
  // A line that stops well short, after the end of a sentence, ends one.
  if (fa.u1 < fb.u1 - hb * 3 && SENTENCE_END.test(lineText(text, a.start, a.end))) return true
  return false
}

// ── Reading

function lineText(text: PageText, start: number, end: number) {
  let s = ''
  for (let i = start; i < end; i++) s += String.fromCodePoint(text.codes[i])
  return s
}

const WORD_CHAR = /[\p{L}\p{N}\p{M}_]/u
const isWordChar = (code: number) => WORD_CHAR.test(String.fromCodePoint(code))

/**
 * The text of positions [start, end): lines of a paragraph joined with spaces, a word broken
 * across lines with a hyphen put back together, and paragraphs on lines of their own.
 */
export function textOf(text: PageText, start = 0, end = text.size): string {
  start = Math.max(0, start)
  end = Math.min(text.size, end)
  let out = ''
  let li = start < end ? text.lineOf[start] : text.lines.length
  while (li < text.lines.length) {
    const line = text.lines[li]
    if (line.start >= end) break
    const from = Math.max(start, line.start)
    const to = Math.min(end, line.end)
    let part = lineText(text, from, to)
    const next = text.lines[li + 1]
    const more = next && next.start < end
    if (more && to === line.end) {
      const joined = joins(text, line, next)
      if (joined && endsBroken(text, line, next)) part = part.slice(0, -1)
      out += part + (joined ? (endsBroken(text, line, next) ? '' : ' ') : '\n')
    } else out += part
    li++
  }
  return out.replace(/ +\n/g, '\n')
}

/** Whether a line runs on into the next: one paragraph, or a sentence that goes on in the next column. */
export function joins(text: PageText, a: Line, b: Line): boolean {
  if (a.para === b.para) return true
  if (a.dir !== b.dir) return false
  const last = lineText(text, a.start, a.end).trimEnd()
  const first = lineText(text, b.start, b.end).trimStart()
  return !!last && !SENTENCE_END.test(last) && /^\p{Ll}/u.test(first) && a.box.w + a.box.h > (b.core.v1 - b.core.v0) * 8
}

/** Whether a line ends in a hyphen that broke a word, so the hyphen goes when the lines are joined. */
function endsBroken(text: PageText, a: Line, b: Line): boolean {
  if (a.end - a.start < 2) return false
  const last = a.end - 1
  const code = text.codes[last]
  if (code !== 0x2d && code !== 0xad) return false
  if (!isWordChar(text.codes[last - 1])) return false
  // PDFium marks the hyphens it found at the ends of lines.
  return text.broken.has(last) || /^\p{Ll}/u.test(lineText(text, b.start, Math.min(b.end, b.start + 2)))
}

/** Boxes over positions [start, end): one per line, around the glyphs in it. */
export function rangeBoxes(text: PageText, start: number, end: number): Box[] {
  const out: Box[] = []
  start = Math.max(0, start)
  end = Math.min(text.size, end)
  if (start >= end) return out
  for (let li = text.lineOf[start]; li < text.lines.length; li++) {
    const line = text.lines[li]
    if (line.start >= end) break
    const [s, e] = [Math.max(start, line.start), Math.min(end, line.end)]
    out.push(...lineBoxes(text, li, (p) => p >= s && p < e))
  }
  return out
}

/**
 * Boxes over a line's selected glyphs: one, unless unselected glyphs stand between selected ones
 * (part of a line in two directions), then one for each stretch of selected glyphs side by side.
 */
function lineBoxes(text: PageText, li: number, selected: (p: number) => boolean): Box[] {
  const line = text.lines[li]
  const glyphs: { p: number; u: number; box: Box }[] = []
  for (let p = line.start; p < line.end; p++) {
    const box = glyphBox(text, p)
    if (!box) continue
    const f = frame(line.dir, box.x, box.y, box.w, box.h)
    glyphs.push({ p, u: f.u0 + f.u1, box })
  }
  glyphs.sort((a, b) => a.u - b.u)
  const out: Box[] = []
  let box: Box | null = null
  for (const g of glyphs) {
    if (selected(g.p)) box = box ? union(box, g.box) : g.box
    else if (box) {
      out.push(box)
      box = null
    }
  }
  if (box) out.push(box)
  return out
}

/** Boxes over the glyphs with these ids (a search match): one per line they're on. */
export function idBoxes(text: PageText, ids: Iterable<number>): Box[] {
  const positions: number[] = []
  for (const id of ids) {
    const p = posOf(text, id)
    if (p !== -1) positions.push(p)
  }
  const chosen = new Set(positions)
  const out: Box[] = []
  for (const li of new Set(positions.map((p) => text.lineOf[p]))) out.push(...lineBoxes(text, li, (p) => chosen.has(p)))
  return out
}

/**
 * Positions [start, end) of the glyphs with these ids, when they're one stretch of the reading
 * order (spaces between them aside); null when they aren't, as a match PDFium finds across two
 * columns it reads in another order can be.
 */
export function idRange(text: PageText, ids: Iterable<number>): [number, number] | null {
  const chosen = new Set<number>()
  for (const id of ids) {
    const p = posOf(text, id)
    if (p !== -1) chosen.add(p)
  }
  if (!chosen.size) return null
  const lo = Math.min(...chosen)
  const hi = Math.max(...chosen)
  for (let p = lo; p <= hi; p++) if (!chosen.has(p) && text.codes[p] !== SPACE) return null
  return [lo, hi + 1]
}

export function posOf(text: PageText, id: number): number {
  if (id >= OCR_BASE) return text.ocrPos.get(id - OCR_BASE) ?? -1
  return id >= 0 && id < text.ownPos.length ? text.ownPos[id] : -1
}

export function glyphBox(text: PageText, p: number): Box | null {
  const w = text.boxes[p * 4 + 2]
  if (Number.isNaN(w)) return null
  return { x: text.boxes[p * 4], y: text.boxes[p * 4 + 1], w, h: text.boxes[p * 4 + 3] }
}

function union(a: Box, b: Box): Box {
  const x = Math.min(a.x, b.x)
  const y = Math.min(a.y, b.y)
  return { x, y, w: Math.max(a.x + a.w, b.x + b.w) - x, h: Math.max(a.y + a.h, b.y + b.h) - y }
}

// ── Finding the place under a point

const distance = (p: number, lo: number, hi: number) => (p < lo ? lo - p : p > hi ? p - hi : 0)

/**
 * The line under a point (display points), or the one it belongs to: in the column it's in, the
 * band nearest it, and in that the row and line nearest it. A point beside a short line goes to
 * that line, not to a longer one in the next column.
 */
export function lineAt(text: PageText, x: number, y: number): number {
  if (!text.lines.length) return -1
  // A line turned another way is only found right over it.
  for (let i = 0; i < text.lines.length; i++) {
    const l = text.lines[i]
    if (l.main) continue
    const b = l.box
    if (x >= b.x - 2 && x <= b.x + b.w + 2 && y >= b.y - 2 && y <= b.y + b.h + 2) return i
  }
  if (!text.tree) {
    // Only turned lines: the nearest.
    let best = 0
    let bestD = Infinity
    text.lines.forEach((l, i) => {
      const d = Math.hypot(distance(x, l.box.x, l.box.x + l.box.w), distance(y, l.box.y, l.box.y + l.box.h))
      if (d < bestD) [best, bestD] = [i, d]
    })
    return best
  }
  const { u, v } = framePoint(text.dir, x, y)
  let node: Node = text.tree
  for (;;) {
    if (node.kind === 'rows') {
      let bestRow = node.rows[0]
      let bestD = Infinity
      for (const row of node.rows) {
        const boxes = row.map((i) => lineFrame(text.dir, text.lines[i]))
        const d = distance(v, Math.min(...boxes.map((f) => f.v0)), Math.max(...boxes.map((f) => f.v1)))
        if (d < bestD) [bestRow, bestD] = [row, d]
      }
      let best = bestRow[0]
      let bestU = Infinity
      for (const i of bestRow) {
        const f = lineFrame(text.dir, text.lines[i])
        const d = distance(u, f.u0, f.u1)
        if (d < bestU) [best, bestU] = [i, d]
      }
      return best
    }
    const along = node.kind === 'columns' ? u : v
    let best: Node = node.children[0]
    let bestD = Infinity
    for (const child of node.children) {
      const d = node.kind === 'columns' ? distance(along, child.lo, child.hi) : distance(along, child.lo2, child.hi2)
      if (d < bestD) [best, bestD] = [child, d]
    }
    node = best
  }
}

const lineFrame = (dir: number, l: Line): Frame => frame(dir, l.box.x, l.box.y, l.box.w, l.box.h)

/**
 * The caret position nearest a point on line `li`, and the glyph it's by: the glyph nearest the
 * point along the line, and before or after it by which half of it the point is in, read the way
 * that glyph reads (a Hebrew letter's first half is on its right).
 */
export function caretInLine(text: PageText, li: number, x: number, y: number): { pos: number; glyph: number } {
  const line = text.lines[li]
  const { u } = framePoint(line.dir, x, y)
  let best = -1
  let bestD = Infinity
  let bestMid = 0
  for (let p = line.start; p < line.end; p++) {
    const b = glyphBox(text, p)
    if (!b) continue
    const f = frame(line.dir, b.x, b.y, b.w, b.h)
    const d = distance(u, f.u0, f.u1)
    if (d < bestD) [best, bestD, bestMid] = [p, d, (f.u0 + f.u1) / 2]
  }
  if (best === -1) return { pos: line.start, glyph: line.start }
  const rtl = isRtlCode(text.codes[best]) || (line.rtl && !isStrongLtr(text.codes[best]))
  const after = rtl ? u < bestMid : u > bestMid
  return { pos: after ? best + 1 : best, glyph: best }
}

/** The caret position for a point, and the glyph under it or nearest it (for picking a word). */
export function hit(text: PageText, x: number, y: number): { pos: number; glyph: number; end: boolean } | null {
  const li = lineAt(text, x, y)
  if (li === -1) return null
  const line = text.lines[li]
  const { pos, glyph } = caretInLine(text, li, x, y)
  return { pos, glyph, end: pos === line.end && pos > line.start }
}

/** The line a caret is on: at a line's end (`end`), the line before the position. */
export function caretLine(text: PageText, pos: number, end = false): number {
  if (!text.size) return -1
  if (pos >= text.size || (end && pos > 0)) return text.lineOf[Math.min(pos, text.size) - 1]
  return text.lineOf[Math.max(0, pos)]
}

// ── Units: words, lines, paragraphs

/** Positions [start, end) of the word at glyph `p`: letters and digits together, any other glyph alone. */
export function wordAt(text: PageText, p: number): [number, number] {
  if (p < 0 || p >= text.size) return [p, p]
  const line = text.lines[text.lineOf[p]]
  if (!isWordChar(text.codes[p])) return [p, p + 1]
  let s = p
  let e = p + 1
  while (s > line.start && isWordChar(text.codes[s - 1])) s--
  while (e < line.end && isWordChar(text.codes[e])) e++
  return [s, e]
}

export function lineRange(text: PageText, p: number): [number, number] {
  const line = text.lines[text.lineOf[Math.min(Math.max(p, 0), text.size - 1)]]
  return line ? [line.start, line.end] : [p, p]
}

export function paragraphRange(text: PageText, p: number): [number, number] {
  const li = text.lineOf[Math.min(Math.max(p, 0), text.size - 1)]
  if (li === undefined || !text.lines[li]) return [p, p]
  const para = text.lines[li].para
  let a = li
  let b = li
  while (a > 0 && text.lines[a - 1].para === para) a--
  while (b < text.lines.length - 1 && text.lines[b + 1].para === para) b++
  return [text.lines[a].start, text.lines[b].end]
}

/** The start of the word before position `p` (or of the line, at its start). */
export function wordBefore(text: PageText, p: number): number {
  let i = p - 1
  while (i > 0 && !isWordChar(text.codes[i])) i--
  while (i > 0 && isWordChar(text.codes[i - 1]) && text.lineOf[i - 1] === text.lineOf[i]) i--
  return Math.max(0, i)
}

/** The end of the word after position `p`. */
export function wordAfter(text: PageText, p: number): number {
  let i = p
  while (i < text.size && !isWordChar(text.codes[i])) i++
  const li = text.lineOf[i]
  while (i < text.size && isWordChar(text.codes[i]) && text.lineOf[i] === li) i++
  return i
}
