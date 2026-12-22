// Text in Arabic and other scripts whose font isn't in the file. PDFium asks a font from outside the
// file for one glyph for each letter, but an Arabic letter's shape depends on its neighbours. The
// file does say which shape it means: each has a code of its own, though all of them stand for the
// same letter. So this finds out from the pages which neighbours each code is joined to (worker.ts
// reads them), has a font made with a glyph for each code (office-pdf's glyph_font), and puts that
// font in the copy PDFium opens. A save takes it out again (withoutFonts).
//
// It reads the file as PDFium saves it, whole and unencrypted, and adds to the original.

import type { Security } from './crypt'
import { OTHER_SCRIPTS } from './fontScan'
import { encodedLetters, letterOf } from './glyphNames'
import type { GlyphsWanted } from './protocol'
import { drop, entries, get, parse, put, readDict, refOf, rewrite, scanDict, mapStrings, type Text } from './relink'

type Inflate = (data: Uint8Array, limit: number) => Promise<Uint8Array | null>
type Parsed = ReturnType<typeof parse>

const MAX_CMAP = 4 << 20
const MAX_FONTS = 200
/** Codes read from one CMap or list of widths. A font has at most 65,536, but a file can list them over and over. */
const MAX_CODES = 1 << 18
/** Private characters, each standing for one code while the pages are read. */
const PRIVATE = [0xe000, 0xf8ff] as const

const latin1 = (b: Uint8Array) => {
  let s = ''
  for (let i = 0; i < b.length; i += 8192) s += String.fromCharCode(...b.subarray(i, i + 8192))
  return s
}
const ascii = (s: string) => Uint8Array.from(s, (c) => c.charCodeAt(0))
const plain = (text: string): Text => ({ text, mask: text })
const hex = (n: number, digits = 4) => n.toString(16).padStart(digits, '0')
const hexText = (s: string) => s.split('').map((c) => hex(c.charCodeAt(0))).join('')

/** A font whose text this has to draw. */
export interface OtherFont {
  /** The object it's in, and the keys that lead to it there: a font can be written out inside a page. */
  num: number
  path: string[]
  /** Its codes are two bytes each (a CID font), or one. */
  wide: boolean
  name: string
  /** What each code stands for, and how wide it is in thousandths of the size. */
  codes: Map<number, { text: string; width: number }>
}

// ── Reading

/** Calls `fn` with each dictionary inside `d`, and the keys that lead to it. */
function eachDict(d: Text, path: string[], fn: (d: Text, path: string[]) => void) {
  fn(d, path)
  if (path.length < 6) for (const [key, [, start, end]] of entries(d)) if (d.mask.startsWith('<<', start)) eachDict({ text: d.text.slice(start, end), mask: d.mask.slice(start, end) }, [...path, key], fn)
}

/** Changes the dictionary that `path` leads to in `d`. */
function change(d: Text, path: string[], fn: (d: Text) => void) {
  if (!path.length) return fn(d)
  const inner = get(d, path[0])
  if (!inner) return
  change(inner, path.slice(1), fn)
  put(d, path[0], inner)
}

/** An object's text after "obj", whatever it is. */
function objectText(p: Parsed, num: number): string {
  const o = p.byNum.get(num)
  return o ? latin1(p.bytes.subarray(o.start, o.end)).replace(/^\s*\d+\s+\d+\s+obj\s*/, '') : ''
}

/** A stream's data as it's stored, from its object's dictionary. */
function streamData(p: Parsed, num: number): { dict: Text; data: Uint8Array } | null {
  const o = p.byNum.get(num)
  const d = o && readDict(p.bytes, o.start, o.end)
  if (!o || !d?.stream) return null
  let at = d.end
  while (at < o.end && p.bytes[at] !== 0x73 /* s */) at++
  at += 6
  if (p.bytes[at] === 13) at++
  if (p.bytes[at] === 10) at++
  const said = get(d, 'Length')
  const length = Number(refOf(said) ? /^\d+/.exec(objectText(p, refOf(said)))?.[0] : said?.mask.trim())
  if (!Number.isInteger(length) || length < 0 || at + length > o.end) return null
  return { dict: d, data: p.bytes.subarray(at, at + length) }
}

async function unpacked(p: Parsed, num: number, inflate: Inflate): Promise<string> {
  const s = streamData(p, num)
  if (!s) return ''
  const filter = get(s.dict, 'Filter')?.mask.replace(/[[\]\s]/g, '')
  if (!filter) return latin1(s.data.subarray(0, MAX_CMAP))
  const data = filter === '/FlateDecode' ? await inflate(s.data, MAX_CMAP) : null
  return data ? latin1(data) : ''
}

/** What each code of a ToUnicode CMap stands for. */
export function toUnicode(cmap: string): Map<number, string> {
  const out = new Map<number, string>()
  const text = (h: string) => (h.match(/.{4}/g) ?? []).map((u) => String.fromCharCode(parseInt(u, 16))).join('')
  const clean = (h: string) => h.replace(/\s/g, '')
  let left = MAX_CODES
  for (const block of cmap.matchAll(/beginbf(char|range)([^]*?)endbf\1/g)) {
    if (block[1] === 'char') {
      for (const m of block[2].matchAll(/<([0-9a-f\s]*)>\s*<([0-9a-f\s]*)>/gi)) if (left-- > 0) out.set(parseInt(clean(m[1]), 16), text(clean(m[2])))
      continue
    }
    for (const m of block[2].matchAll(/<([0-9a-f\s]*)>\s*<([0-9a-f\s]*)>\s*(?:<([0-9a-f\s]*)>|\[([^\]]*)\])/gi)) {
      const [from, to] = [parseInt(clean(m[1]), 16), parseInt(clean(m[2]), 16)]
      if (left <= 0) return out
      const list = m[4] === undefined ? null : [...m[4].matchAll(/<([0-9a-f\s]*)>/gi)].map((x) => text(clean(x[1])))
      const first = text(clean(m[3] ?? ''))
      for (let code = from; code <= to && left-- > 0; code++) {
        const s = list ? list[code - from] : first && first.slice(0, -1) + String.fromCharCode(first.charCodeAt(first.length - 1) + code - from)
        if (s) out.set(code, s)
      }
    }
  }
  return out
}

/** A CID font's widths: /W, and /DW for the rest. */
function cidWidths(p: Parsed, cid: Text): (code: number) => number {
  const list = get(cid, 'W')
  const w = (refOf(list) ? objectText(p, refOf(list)) : (list?.mask ?? '')).match(/[[\]]|-?\d*\.?\d+/g) ?? []
  const widths = new Map<number, number>()
  let left = MAX_CODES
  for (let i = 1; i < w.length && w[i] !== ']'; ) {
    const from = Number(w[i])
    if (w[i + 1] === '[') {
      i += 2
      for (let code = from; i < w.length && w[i] !== ']'; code++) widths.set(code, Number(w[i++]))
      i++
    } else {
      for (let code = from; code <= Number(w[i + 1]) && left-- > 0; code++) widths.set(code, Number(w[i + 2]))
      i += 3
    }
  }
  const usual = Number(get(cid, 'DW')?.mask.trim() ?? 1000)
  return (code) => widths.get(code) ?? usual
}

const nameOf = (v: Text | undefined) => (v?.mask.trim() ?? '').replace(/^\//, '')
const isEmbedded = (p: Parsed, font: Text) => ['FontFile', 'FontFile2', 'FontFile3'].some((k) => get(p.resolve(get(font, 'FontDescriptor')) ?? plain('<<>>'), k))

/** The CID font under a composite one: a reference, or written out, in an array that can be an object of its own. */
function descendant(p: Parsed, font: Text): Text | undefined {
  const v = get(font, 'DescendantFonts')
  const list = (refOf(v) ? objectText(p, refOf(v)) : (v?.text ?? '')).replace(/^\s*\[\s*/, '')
  const num = Number(/^(\d+)\s+\d+\s+R/.exec(list)?.[1])
  if (num) return p.dictOf(num) ?? undefined
  const bytes = ascii(list)
  return list.startsWith('<<') ? (scanDict(bytes, 0, bytes.length) ?? undefined) : undefined
}

/** The fonts of a file PDFium saved that aren't in it and have letters of other scripts. */
export async function otherFonts(file: Uint8Array, inflate: Inflate): Promise<OtherFont[]> {
  const p = parse(file)
  const found: { d: Text; num: number; path: string[] }[] = []
  for (const o of p.objects) {
    const d = readDict(file, o.start, o.end)
    if (d?.mask.includes('/BaseFont')) eachDict(d, [], (font, path) => get(font, 'BaseFont') && found.push({ d: font, num: o.num, path }))
  }
  const out: OtherFont[] = []
  for (const { d, num, path } of found) {
    if (out.length >= MAX_FONTS) break
    const subtype = nameOf(get(d, 'Subtype'))
    const name = nameOf(get(d, 'BaseFont')).replace(/^[A-Z]{6}\+/, '')
    const cmap = refOf(get(d, 'ToUnicode'))
    let map: Map<number, string>
    let width: (code: number) => number
    if (subtype === 'Type0') {
      const cid = descendant(p, d)
      if (!cid || isEmbedded(p, cid) || !/^Identity/.test(nameOf(get(d, 'Encoding')))) continue
      map = cmap ? toUnicode(await unpacked(p, cmap, inflate)) : new Map()
      width = cidWidths(p, cid)
    } else if (['Type1', 'TrueType', 'MMType1'].includes(subtype)) {
      if (isEmbedded(p, d)) continue
      map = cmap ? toUnicode(await unpacked(p, cmap, inflate)) : new Map()
      const said = get(d, 'Encoding')
      const encoding = p.resolve(said)
      const list = encoding && get(encoding, 'Differences')
      let code = 0
      for (const m of (refOf(list) ? objectText(p, refOf(list)) : (list?.mask ?? '')).matchAll(/\/([^\s/<>[\](){}%]+)|\d+/g)) {
        if (m[1] === undefined) code = Number(m[0])
        else if (!map.has(code++)) map.set(code - 1, letterOf(m[1]))
      }
      // This font stands in for all of PDFium's, so it needs what the encoding has where /Differences says nothing.
      const base = encoding ? nameOf(get(encoding, 'BaseEncoding')) : nameOf(refOf(said) ? plain(objectText(p, refOf(said)).split(/\s/)[0]) : said)
      for (const [c, letter] of encodedLetters(base)) if (!map.has(c)) map.set(c, letter)
      const widths = get(d, 'Widths')
      const w = (refOf(widths) ? objectText(p, refOf(widths)) : (widths?.mask ?? '')).match(/-?\d*\.?\d+/g) ?? []
      const first = Number(get(d, 'FirstChar')?.mask.trim() ?? 0)
      width = (c) => Number(w[c - first] ?? 0)
    } else continue
    if (![...map.values()].some((s) => OTHER_SCRIPTS.test(s))) continue
    const codes = new Map<number, { text: string; width: number }>()
    // Shapes with a character of their own (ﺳ) stand for the plain letter: its place says which shape it is.
    for (const [code, s] of map) if (s) codes.set(code, { text: s.replace(/[\ufb50-\ufdff\ufe70-\ufefc]/g, (c) => c.normalize('NFKC')), width: width(code) })
    out.push({ num, path, wide: subtype === 'Type0', name, codes })
  }
  return out
}

// ── Which letters are joined

const JOINING = /[\p{Script=Arabic}\p{Script=Syriac}\p{Script=Mongolian}\p{Script=Nko}]/u
/** Letters that join only the one before them: alef, dal, reh, waw and theirs. */
const ENDS = /[\u0622-\u0625\u0627\u0629\u062f-\u0632\u0648\u0671-\u0673\u0675-\u0677\u0688-\u0699\u06c0\u06c3-\u06cb\u06cd\u06cf\u06d2\u06d3\u06d5\u06ee\u06ef]/
const ALONE = /[\u0600-\u0605\u060b-\u061f\u0621\u0640]|[^\p{L}]/u
const joinsNext = (c: string) => JOINING.test(c) && (c === '\u0640' || !(ENDS.test(c) || ALONE.test(c)))
const joinsBefore = (c: string) => JOINING.test(c) && (c === '\u0640' || !ALONE.test(c))

/** A character on a page: where it starts, which way its line runs, and the size of its em on the page. */
export interface Placed {
  char: string
  x: number
  y: number
  dx: number
  dy: number
  em: number
}

/** For the pages to be read by code: the file with each joining code standing for a private character, and which. */
export async function byCode(file: Uint8Array, fonts: OtherFont[], inflate: Inflate): Promise<{ file: Uint8Array; codes: Map<string, { font: number; code: number }> } | null> {
  const codes = new Map<string, { font: number; code: number }>()
  const p = parse(file)
  const changed = new Changes(p.objects.reduce((n, o) => Math.max(n, o.num + 1), 1))
  let next: number = PRIVATE[0]
  fonts.forEach((f, font) => {
    const pairs: string[] = []
    for (const [code, { text }] of f.codes) {
      let to = text
      if (JOINING.test(text) && next <= PRIVATE[1]) {
        to = String.fromCharCode(next++)
        codes.set(to, { font, code })
      }
      pairs.push(`<${hex(code, f.wide ? 4 : 2)}> <${hexText(to)}>`)
    }
    const blocks: string[] = []
    for (let i = 0; i < pairs.length; i += 100) blocks.push(`${Math.min(100, pairs.length - i)} beginbfchar\n${pairs.slice(i, i + 100).join('\n')}\nendbfchar`)
    const end = f.wide ? '<0000> <FFFF>' : '<00> <FF>'
    const cmap = changed.stream('<<>>', ascii(`/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CMapName /Codes def\n/CMapType 2 def\n1 begincodespacerange\n${end}\nendcodespacerange\n${blocks.join('\n')}\nendcmap\nend\nend`))
    changed.edit(p, f, (d) => put(d, 'ToUnicode', plain(`${cmap} 0 R`)))
  })
  if (!codes.size) return null
  // A label for some text (/ActualText) stands in for its characters when a page is read, so those go.
  const label = (s: string) => s.replaceAll('/ActualText', '/ActualNone')
  for (const o of p.objects) {
    const d = readDict(file, o.start, o.end)
    if (!d) continue
    if (d.mask.includes('/ActualText')) changed.edit(p, { num: o.num, path: [] }, (own) => ((own.text = label(own.text)), (own.mask = label(own.mask))))
    if (!d.stream || /\/(Image|XRef|ObjStm|Metadata|Length1|FunctionType|ShadingType)(?![^\s/<>[\](){}%])/.test(d.mask)) continue
    const content = await unpacked(p, o.num, inflate)
    if (content.includes('/ActualText')) changed.edit(p, { num: o.num, path: [] }, (own) => drop(own, 'Filter'), ascii(label(content)))
  }
  return { file: changed.append(file, p.trailer), codes }
}

/** Which sides each code of each font is joined on, by what's beside it on the pages: `[before, after]` in reading order. */
export function joinedSides(pages: Iterable<Placed[]>, fonts: OtherFont[], codes: Map<string, { font: number; code: number }>): Map<string, [boolean, boolean]> {
  const votes = new Map<string, [number, number]>()
  const about = (c: Placed) => {
    const at = codes.get(c.char)
    return at && { ...at, ...fonts[at.font].codes.get(at.code)! }
  }
  for (const page of pages) {
    // Lines: characters that run the same way at the same height, in the order they're in along it.
    const lines = new Map<string, { c: Placed; along: number }[]>()
    for (const c of page) {
      // A mark sits on its letter: the letters either side of it are neighbours.
      if (/^\p{M}+$/u.test(about(c)?.text ?? c.char)) continue
      const across = c.y * c.dx - c.x * c.dy
      const key = `${Math.round(Math.atan2(c.dy, c.dx) * 50)} ${Math.round(across / Math.max(1, c.em * 0.2))}`
      const line = lines.get(key)
      const entry = { c, along: c.x * c.dx + c.y * c.dy }
      if (line) line.push(entry)
      else lines.set(key, [entry])
    }
    for (const line of lines.values()) {
      line.sort((a, b) => a.along - b.along)
      line.forEach(({ c, along }, i) => {
        const me = about(c)
        if (!me) return
        const vote = votes.get(c.char) ?? [0, 0]
        votes.set(c.char, vote)
        // The letter before it, in reading order, is on its right.
        const right = line[i + 1]
        const before = right && about(right.c)
        const touching = (from: number, width: number, to: number) => to - from - (width / 1000) * c.em < c.em * 0.12
        vote[0] += before && joinsNext(before.text.at(-1)!) && joinsBefore(me.text[0]) && touching(along, me.width, right.along) ? 1 : -1
        const left = line[i - 1]
        const after = left && about(left.c)
        vote[1] += after && joinsBefore(after.text[0]) && joinsNext(me.text.at(-1)!) && touching(left.along, after.width, along) ? 1 : -1
      })
    }
  }
  return new Map([...votes].map(([char, [before, after]]) => [char, [before > 0, after > 0]]))
}

/** What to ask office-pdf's glyph_font for, for each font: a glyph for each of its codes, in order. */
export function glyphFonts(fonts: OtherFont[], codes?: Map<string, { font: number; code: number }>, sides?: Map<string, [boolean, boolean]>): GlyphsWanted[] {
  const joined = new Map([...(codes ?? [])].map(([char, { font, code }]) => [`${font} ${code}`, sides?.get(char)]))
  return fonts.map((f, i) => ({
    family: /times|serif|roman/i.test(f.name) ? 'Times New Roman' : 'Arial',
    symbol: !f.wide,
    glyphs: [...f.codes].map(([code, { text, width }]) => {
      const [before, after] = joined.get(`${i} ${code}`) ?? [false, false]
      return { text, width: width || undefined, code: f.wide ? undefined : code, before, after }
    }),
  }))
}

// ── Writing

/** Objects to add to a file, or to put in place of its own. */
class Changes {
  private readonly objects = new Map<number, { d: Text; data?: Uint8Array }>()
  private next: number
  constructor(next: number) {
    this.next = next
  }

  dict(d: Text): number {
    this.objects.set(this.next, { d })
    return this.next++
  }

  stream(dict: string, data: Uint8Array): number {
    const d = plain(dict)
    this.objects.set(this.next, { d, data })
    return this.next++
  }

  /** Changes the dictionary `f` leads to in its object, which `p` has as PDFium saved it, and with `data` the object's stream. */
  edit(p: Parsed, f: { num: number; path: string[] }, fn: (d: Text) => void, data?: Uint8Array) {
    let o = this.objects.get(f.num)
    if (!o) {
      const at = p.byNum.get(f.num)!
      const d = readDict(p.bytes, at.start, at.end)!
      o = { d: { text: d.text, mask: d.mask }, data: d.stream ? streamData(p, f.num)?.data : undefined }
      if (d.stream && !o.data) return
      this.objects.set(f.num, o)
    }
    if (data) o.data = data
    change(o.d, f.path, fn)
  }

  /**
   * `file` with these added after its end, as an update: nothing before that changes. `security`
   * encrypts them as an encrypted file's own. `trailer` stands in for one that can't be read.
   */
  append(file: Uint8Array, trailer: Text, security?: Security | null): Uint8Array<ArrayBuffer> {
    if (!security) return this.write(file, trailer, [...this.objects])
    return this.write(
      file,
      trailer,
      [...this.objects].map(([num, { d, data }]) => [num, { d: plain(latin1(mapStrings(ascii(d.text), (s) => security.encryptString(num, 0, s))!)), data: data && security.encryptStream(num, 0, data) }]),
    )
  }

  private write(file: Uint8Array, fallback: Text, objects: [number, { d: Text; data?: Uint8Array }][]): Uint8Array<ArrayBuffer> {
    const last = lastSection(file)
    const parts: Uint8Array[] = [file, ascii('\n')]
    let at = file.length + 1
    const places = new Map<number, number>()
    const add = (num: number, d: Text, data?: Uint8Array) => {
      if (data) put(d, 'Length', plain(String(data.length)))
      places.set(num, at)
      for (const part of [ascii(`${num} 0 obj\n${d.text}\n`), ...(data ? [ascii('stream\n'), data, ascii('\nendstream\n')] : []), ascii('endobj\n')]) {
        parts.push(part)
        at += part.length
      }
    }
    for (const [num, { d, data }] of objects) add(num, { ...d }, data)
    const own = this.next
    const trailer = plain('<<>>')
    for (const key of ['Root', 'Info', 'ID', 'Encrypt']) {
      const v = get(last?.trailer ?? fallback, key)
      if (v) put(trailer, key, v)
    }
    put(trailer, 'Size', plain(String(own + 1)))
    if (last) put(trailer, 'Prev', plain(String(last.at)))
    const nums = [...places.keys()].sort((a, b) => a - b)
    const start = at
    if (last?.stream) {
      // A file with cross-reference streams gets one: a table can't follow them.
      nums.push(own)
      places.set(own, start)
      const rows = new Uint8Array(7 * nums.length)
      nums.forEach((num, i) => {
        rows[7 * i] = 1
        new DataView(rows.buffer).setUint32(7 * i + 1, places.get(num)!)
      })
      put(trailer, 'Type', plain('/XRef'))
      put(trailer, 'W', plain('[1 4 2]'))
      put(trailer, 'Index', plain(`[${nums.map((n) => `${n} 1`).join(' ')}]`))
      add(own, trailer, rows)
    } else {
      parts.push(ascii(`xref\n${nums.map((n) => `${n} 1\n${String(places.get(n)).padStart(10, '0')} 00000 n \n`).join('')}trailer\n${trailer.text}\n`))
    }
    parts.push(ascii(`startxref\n${start}\n%%EOF\n`))
    const out = new Uint8Array(parts.reduce((n, part) => n + part.length, 0))
    let to = 0
    for (const part of parts) {
      out.set(part, to)
      to += part.length
    }
    return out
  }
}

/** The newest cross-reference section of a file: where it is, its trailer, and whether it's a stream. Null when it can't be read. */
export function lastSection(file: Uint8Array): { at: number; trailer: Text; stream: boolean } | null {
  // The last one, though some files have more after it.
  let found = -1
  for (let i = file.lastIndexOf(0x73 /* s */); i >= 0 && found < 0; i = i ? file.lastIndexOf(0x73, i - 1) : -1) if (latin1(file.subarray(i, i + 9)) === 'startxref') found = i
  const at = found < 0 ? 0 : Number(/^startxref\s+(\d+)\s/.exec(latin1(file.subarray(found, found + 64)))?.[1])
  if (!(at > 0 && at < file.length)) return null
  if (latin1(file.subarray(at, at + 4)) === 'xref') {
    for (let i = at; (i = file.indexOf(0x74 /* t */, i)) >= 0; i++) {
      if (latin1(file.subarray(i, i + 7)) !== 'trailer') continue
      const from = file.indexOf(0x3c, i)
      const trailer = from < 0 ? null : scanDict(file, from, file.length)
      return trailer && get(trailer, 'Root') ? { at, trailer, stream: false } : null
    }
    return null
  }
  const d = readDict(file, at, file.length)
  return d?.stream && nameOf(get(d, 'Type')) === 'XRef' && get(d, 'Root') ? { at, trailer: d, stream: true } : null
}

/** What a save puts back in an object, by its number and the keys that lead there: a key's old value, or null for none. */
export type Undo = { num: number; path: string[]; key: string; was: string | null }[]

/**
 * `original` with a font for each of `fonts`, made of `made[i]`. `file` is the same document as
 * PDFium saved it, unencrypted, and `security` encrypts what's added when the original is encrypted.
 */
export function withFonts(original: Uint8Array, file: Uint8Array, fonts: OtherFont[], made: Uint8Array[], security: Security | null | undefined): { file: Uint8Array<ArrayBuffer>; undo: Undo } {
  const p = parse(file)
  const last = lastSection(original)
  const size = Number(last && get(last.trailer, 'Size')?.mask.trim()) || 0
  const changes = new Changes(p.objects.reduce((n, o) => Math.max(n, o.num + 1), size))
  const undo: Undo = []
  const set = (num: number, path: string[], d: Text, key: string, v: string | null) => {
    undo.push({ num, path, key, was: get(d, key)?.text ?? null })
    if (v === null) drop(d, key)
    else put(d, key, plain(v))
  }
  /** Gives the font `d`, at `num` and `path`, a copy of its /FontDescriptor with `font` in it. */
  const describe = (at: number, path: string[], d: Text, font: number, flags?: string) => {
    const own = p.resolve(get(d, 'FontDescriptor'))
    const copy = own ? { text: own.text, mask: own.mask } : plain('<</Type/FontDescriptor/Flags 4/FontBBox[-500 -300 1500 1100]/ItalicAngle 0/Ascent 1000/Descent -300/CapHeight 700/StemV 80>>')
    const num = changes.dict(copy)
    set(num, [], copy, 'FontFile2', `${font} 0 R`)
    if (flags) set(num, [], copy, 'Flags', flags)
    // One without any goes back to that. Otherwise the copy stays, as it was.
    if (own) put(d, 'FontDescriptor', plain(`${num} 0 R`))
    else set(at, path, d, 'FontDescriptor', `${num} 0 R`)
  }
  fonts.forEach((f, i) => {
    const font = changes.stream(`<</Length1 ${made[i].length}>>`, made[i])
    changes.edit(p, f, (d) => {
      if (!f.wide) {
        // As a symbol font, its codes lead to its glyphs, whatever the encoding calls them.
        describe(f.num, f.path, d, font, '4')
        if (nameOf(get(d, 'Subtype')) !== 'TrueType') set(f.num, f.path, d, 'Subtype', '/TrueType')
        return
      }
      const own = descendant(p, d)!
      const copy = { text: own.text, mask: own.mask }
      const num = changes.dict(copy)
      const glyphs = new Uint8Array(2 * (Math.max(...f.codes.keys()) + 1))
      ;[...f.codes.keys()].forEach((code, k) => new DataView(glyphs.buffer).setUint16(2 * code, k + 1))
      describe(num, [], copy, font)
      set(num, [], copy, 'CIDToGIDMap', `${changes.stream('<<>>', glyphs)} 0 R`)
      put(d, 'DescendantFonts', plain(`[${num} 0 R]`))
    })
  })
  return { file: changes.append(original, p.trailer, security), undo }
}

/** A file PDFium saved without the fonts `withFonts` put in. The font files, which nothing uses then, go with `compact`. */
export function withoutFonts(saved: Uint8Array, undo: Undo): Uint8Array {
  try {
    const p = parse(saved)
    const texts = new Map<number, Text>()
    for (const { num, path, key, was } of undo) {
      p.dictOf(num)
      const own = p.byNum.get(num)?.dict
      if (!own) continue
      const d = texts.get(num) ?? { text: own.text, mask: own.mask }
      texts.set(num, d)
      change(d, path, (font) => (was === null ? drop(font, key) : put(font, key, plain(was))))
    }
    return texts.size ? rewrite(saved, p, (o) => texts.get(o.num)?.text) : saved
  } catch {
    return saved
  }
}
