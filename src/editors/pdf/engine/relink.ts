// PDFium's page import (FPDF_ImportPagesByIndex) copies everything a page points to except the
// /Parent of a form field or popup: the copy keeps pointing into the source document. Once the
// source closes, saving reads freed memory and fails ("Out of bounds memory access"); while it is
// open, the saved fields point at objects that aren't in the file. So before importing, the
// source's /Parent links are renamed to ALIAS, which the import does follow, and afterwards the
// worker turns them back into /Parent (worker.ts, restoreParents).
//
// Pages inserted into a document also join its form. Fields with the same full name are one
// field in a PDF, so an inserted top field whose name the document already uses gets a new one
// (prepareImport), and the form's font settings come along on the field, marked with JOIN.
// PDFium can't edit the document's /AcroForm, so each save adds the marked fields to it
// (joinFields).

/** The key a field's /Parent travels under during an import. It's as long as that, so it fits in its place. */
export const ALIAS = 'WrtPar'
/** The key that marks an inserted top field until a save adds it to the form. Its value is the
 *  source form's /DR, for the save to merge, or true. */
export const JOIN = 'WritanJoin'
const EMPTY: Text = { text: '<<>>', mask: '<<>>' }

const PAGE_NODE = /\/Type\s*\/Pages?(?![^\s/<>[\](){}%])/
const PAGES_NODE = /\/Type\s*\/Pages(?![^\s/<>[\](){}%])/
const WIDGET = /\/Subtype\s*\/Widget(?![^\s/<>[\](){}%])/
const PARENT_REF = /\/Parent(\s*)(\d+)(\s+\d+\s+R)/g
const REF = /(\d+)\s+(\d+)\s+R/g
const isSpace = (c: number) => c === 0x20 || c === 0x0a || c === 0x0d || c === 0x09 || c === 0x0c || c === 0x00
const DELIMITER = /[\s/<>[\](){}%]/

const latin1 = (bytes: Uint8Array) => {
  let s = ''
  for (let i = 0; i < bytes.length; i += 8192) s += String.fromCharCode(...bytes.subarray(i, i + 8192))
  return s
}
const ascii = (s: string) => {
  const out = new Uint8Array(s.length)
  for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i)
  return out
}
const startsWith = (bytes: Uint8Array, at: number, word: string) => {
  for (let i = 0; i < word.length; i++) if (bytes[at + i] !== word.charCodeAt(i)) return false
  return true
}
const refs = (text: string) => [...text.matchAll(REF)].map((m) => Number(m[1]))

/** Some PDF text, and the same with each string's content and each comment blanked out, so keys
 *  are found by pattern without matching what a field's value says. Strings keep their brackets
 *  in the mask as ( ), hex strings too. */
export interface Text {
  text: string
  mask: string
}

/** An object's dictionary, where it sits in the file. */
interface Dict extends Text {
  start: number
  end: number
  stream: boolean
}

/** The dictionary that opens at `start` (on its <<), up to its closing >>, or null. */
export function scanDict(bytes: Uint8Array, start: number, to: number): (Text & { end: number }) | null {
  let i = start
  let mask = ''
  let depth = 0
  while (i < to) {
    const c = bytes[i]
    if (c === 0x3c && bytes[i + 1] === 0x3c) {
      depth++
      mask += '<<'
      i += 2
    } else if (c === 0x3e && bytes[i + 1] === 0x3e) {
      mask += '>>'
      i += 2
      if (--depth === 0) break
    } else if (c === 0x28) {
      // A literal string, with nested parentheses and escapes.
      const begin = i
      let nest = 0
      for (; i < to; i++) {
        if (bytes[i] === 0x5c) i++
        else if (bytes[i] === 0x28) nest++
        else if (bytes[i] === 0x29 && --nest === 0) break
      }
      i++
      mask += '(' + ' '.repeat(Math.max(0, i - begin - 2)) + ')'
    } else if (c === 0x3c) {
      // A hex string.
      const begin = i
      while (i < to && bytes[i] !== 0x3e) i++
      i++
      mask += '(' + ' '.repeat(Math.max(0, i - begin - 2)) + ')'
    } else if (c === 0x25) {
      // A comment, to the end of the line.
      const begin = i
      while (i < to && bytes[i] !== 0x0a && bytes[i] !== 0x0d) i++
      mask += ' '.repeat(i - begin)
    } else {
      mask += String.fromCharCode(c)
      i++
    }
  }
  if (depth !== 0 || mask.length !== i - start) return null
  return { text: latin1(bytes.subarray(start, i)), mask, end: i }
}

/** The dictionary that opens the object at `from` (before `to`), or null when it isn't one. */
export function readDict(bytes: Uint8Array, from: number, to: number): Dict | null {
  let i = from
  while (i < to && !startsWith(bytes, i, 'obj')) i++
  i += 3
  while (i < to && isSpace(bytes[i])) i++
  if (!startsWith(bytes, i, '<<')) return null
  const d = scanDict(bytes, i, to)
  if (!d) return null
  let after = d.end
  while (after < to && isSpace(bytes[after])) after++
  return { ...d, start: i, stream: startsWith(bytes, after, 'stream') }
}

/** Where the value that starts at `i` in a mask ends. */
function valueEnd(m: string, i: number): number {
  if (m.startsWith('<<', i) || m[i] === '[') {
    let depth = 0
    while (i < m.length) {
      if (m.startsWith('<<', i)) {
        depth++
        i += 2
      } else if (m.startsWith('>>', i)) {
        i += 2
        if (--depth === 0) return i
      } else {
        if (m[i] === '[') depth++
        else if (m[i] === ']' && --depth === 0) return i + 1
        i++
      }
    }
    return i
  }
  if (m[i] === '(') return m.indexOf(')', i) + 1 || m.length
  const ref = /^\d+\s+\d+\s+R(?![^\s/<>[\](){}%])/.exec(m.slice(i, i + 32))
  if (ref) return i + ref[0].length
  i++
  while (i < m.length && !DELIMITER.test(m[i])) i++
  return i
}

/** A dictionary's entries by key: where the key starts, and where its value starts and ends. */
export function entries(d: Text): Map<string, [number, number, number]> {
  const m = d.mask
  const out = new Map<string, [number, number, number]>()
  const skip = (i: number) => {
    while (i < m.length && /\s/.test(m[i])) i++
    return i
  }
  for (let i = skip(2); i < m.length && m[i] === '/'; i = skip(i)) {
    const keyAt = i++
    while (i < m.length && !DELIMITER.test(m[i])) i++
    const key = m.slice(keyAt + 1, i)
    const at = skip(i)
    i = valueEnd(m, at)
    out.set(key, [keyAt, at, i])
  }
  return out
}

export function get(d: Text, key: string): Text | undefined {
  const e = entries(d).get(key)
  return e && { text: d.text.slice(e[1], e[2]), mask: d.mask.slice(e[1], e[2]) }
}

function splice(d: Text, start: number, end: number, v: Text) {
  d.text = d.text.slice(0, start) + v.text + d.text.slice(end)
  d.mask = d.mask.slice(0, start) + v.mask + d.mask.slice(end)
}

/** Set `key` to `v`, in place of its value or at the end. */
export function put(d: Text, key: string, v: Text) {
  const e = entries(d).get(key)
  // "/Key/Name" needs a space once the value isn't a name.
  const space = e && e[1] > 0 && !/\s/.test(d.mask[e[1] - 1]) && !/^[\s/<[(]/.test(v.mask) ? ' ' : ''
  if (e) splice(d, e[1], e[2], { text: space + v.text, mask: space + v.mask })
  else splice(d, d.mask.length - 2, d.mask.length - 2, { text: `/${key} ${v.text}`, mask: `/${key} ${v.mask}` })
}

export function drop(d: Text, key: string) {
  const e = entries(d).get(key)
  if (e) splice(d, e[0], e[2], { text: '', mask: '' })
}

/** The object number a value refers to, or 0. */
export const refOf = (v: Text | undefined) => Number(/^\s*(\d+)\s+\d+\s+R\s*$/.exec(v?.mask ?? '')?.[1] ?? 0)

/** Replace what `re` (global) finds in the dictionary, outside its strings. */
function edit(d: Text, re: RegExp, fn: (m: RegExpMatchArray) => string) {
  let text = ''
  let mask = ''
  let last = 0
  for (const m of d.mask.matchAll(re)) {
    const out = fn(m)
    text += d.text.slice(last, m.index) + out
    mask += d.mask.slice(last, m.index) + out
    last = m.index! + m[0].length
  }
  d.text = text + d.text.slice(last)
  d.mask = mask + d.mask.slice(last)
}

/** A PDF string's bytes (literal or hex), or null when `text` isn't one. */
export function stringBytes(text: string): Uint8Array<ArrayBuffer> | null {
  const bytes: number[] = []
  if (text.startsWith('(') && text.endsWith(')')) {
    const escapes: Record<string, number> = { n: 10, r: 13, t: 9, b: 8, f: 12 }
    for (let i = 1; i < text.length - 1; i++) {
      const c = text[i]
      if (c !== '\\') {
        bytes.push(c.charCodeAt(0))
        continue
      }
      const e = text[++i]
      if (e in escapes) bytes.push(escapes[e])
      else if (/[0-7]/.test(e)) {
        const oct = /^[0-7]{1,3}/.exec(text.slice(i))![0]
        bytes.push(parseInt(oct, 8) & 0xff)
        i += oct.length - 1
      } else if (e === '\r') {
        if (text[i + 1] === '\n') i++
      } else if (e !== '\n') bytes.push(e.charCodeAt(0))
    }
  } else if (text.startsWith('<') && text.endsWith('>')) {
    const hex = text.slice(1, -1).replace(/\s/g, '')
    if (/[^0-9a-f]/i.test(hex)) return null
    for (let i = 0; i < hex.length; i += 2) bytes.push(parseInt(hex.slice(i, i + 2).padEnd(2, '0'), 16))
  } else return null
  return Uint8Array.from(bytes)
}

/** A PDF string (literal or hex) as text, or null when `text` isn't one. */
export function decodeString(text: string): string | null {
  const bytes = stringBytes(text)
  if (!bytes) return null
  if (bytes[0] === 0xfe && bytes[1] === 0xff) {
    let s = ''
    for (let i = 2; i + 1 < bytes.length; i += 2) s += String.fromCharCode((bytes[i] << 8) | bytes[i + 1])
    return s
  }
  if (bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf) return new TextDecoder().decode(bytes.subarray(3))
  return Array.from(bytes, (b) => PDF_DOC[b] ?? String.fromCharCode(b)).join('')
}

const HEX = '0123456789ABCDEF'

/**
 * An object's value with each string in it changed by `change` (as when it's decrypted) and
 * written in hex, or null when one can't be. Comments and names stay as they are; a string is a
 * literal in parentheses or hex in angle brackets, not a dictionary's double ones.
 */
export function mapStrings(body: Uint8Array, change: (data: Uint8Array) => Uint8Array | null): Uint8Array | null {
  const parts: Uint8Array[] = []
  let last = 0
  let length = 0
  const emit = (to: number, decrypted?: Uint8Array) => {
    parts.push(body.subarray(last, to))
    length += to - last
    if (decrypted) {
      const hex = new Uint8Array(decrypted.length * 2 + 2)
      hex[0] = 0x3c
      decrypted.forEach((v, i) => {
        hex[1 + 2 * i] = HEX.charCodeAt(v >> 4)
        hex[2 + 2 * i] = HEX.charCodeAt(v & 15)
      })
      hex[hex.length - 1] = 0x3e
      parts.push(hex)
      length += hex.length
    }
  }
  for (let i = 0; i < body.length; ) {
    const c = body[i]
    if (c === 0x25) {
      while (i < body.length && body[i] !== 0x0a && body[i] !== 0x0d) i++
    } else if (c === 0x28 || (c === 0x3c && body[i + 1] !== 0x3c)) {
      const start = i
      if (c === 0x28) {
        for (let depth = 0; i < body.length; i++) {
          if (body[i] === 0x5c) i++
          else if (body[i] === 0x28) depth++
          else if (body[i] === 0x29 && --depth === 0) break
        }
      } else while (i < body.length && body[i] !== 0x3e) i++
      if (i >= body.length) return null
      i++
      let text = ''
      for (let k = start; k < i; k++) text += String.fromCharCode(body[k])
      const data = stringBytes(text)
      const plain = data && change(data)
      if (!plain) return null
      emit(start, plain)
      last = i
    } else i += c === 0x3c ? 2 : 1
  }
  if (!last) return body
  emit(body.length)
  const out = new Uint8Array(length)
  let at = 0
  for (const part of parts) {
    out.set(part, at)
    at += part.length
  }
  return out
}

/** PDFDocEncoding, where it differs from Latin-1. */
const PDF_DOC: Record<number, string> = Object.fromEntries(
  [
    [0x18, 0x2d8], [0x19, 0x2c7], [0x1a, 0x2c6], [0x1b, 0x2d9], [0x1c, 0x2dd], [0x1d, 0x2db], [0x1e, 0x2da], [0x1f, 0x2dc],
    [0x80, 0x2022], [0x81, 0x2020], [0x82, 0x2021], [0x83, 0x2026], [0x84, 0x2014], [0x85, 0x2013], [0x86, 0x192], [0x87, 0x2044],
    [0x88, 0x2039], [0x89, 0x203a], [0x8a, 0x2212], [0x8b, 0x2030], [0x8c, 0x201e], [0x8d, 0x201c], [0x8e, 0x201d], [0x8f, 0x2018],
    [0x90, 0x2019], [0x91, 0x201a], [0x92, 0x2122], [0x93, 0xfb01], [0x94, 0xfb02], [0x95, 0x141], [0x96, 0x152], [0x97, 0x160],
    [0x98, 0x178], [0x99, 0x17d], [0x9a, 0x131], [0x9b, 0x142], [0x9c, 0x153], [0x9d, 0x161], [0x9e, 0x17e], [0xa0, 0x20ac],
  ].map(([b, c]) => [b, String.fromCharCode(c)]),
)

/** Text as a PDF string: literal when it's plain ASCII, else UTF-16 in hex. */
export function encodeString(s: string): Text {
  const text = /^[\x20-\x7e]*$/.test(s)
    ? `(${s.replace(/[\\()]/g, '\\$&')})`
    : `<FEFF${s.split('').map((c) => c.charCodeAt(0).toString(16).padStart(4, '0')).join('')}>`
  return { text, mask: '(' + ' '.repeat(text.length - 2) + ')' }
}

/** Where `word` (ASCII) next is in a file, from `from`, or -1. */
export function find(file: Uint8Array, word: string, from = 0): number {
  const second = word.charCodeAt(1)
  // By its second letter: the first is often a slash, which PDFs are full of.
  for (let i = file.indexOf(second, from + 1); i !== -1; i = file.indexOf(second, i + 1)) {
    let k = 0
    while (k < word.length && file[i - 1 + k] === word.charCodeAt(k)) k++
    if (k === word.length) return i - 1
  }
  return -1
}

/**
 * Finds the objects of a file PDFium saved one at a time, by its table: reading the whole table
 * (parse) takes longer than changing the few that are asked for. Null when there's no such table.
 */
export function objectsOf(b: Uint8Array) {
  const text = (from: number, to: number) => String.fromCharCode(...b.subarray(Math.max(0, from), to))
  const xrefAt = Number(/startxref\s+(\d+)\s+%%EOF\s*$/.exec(text(b.length - 64, b.length))?.[1])
  if (!(xrefAt > 0 && xrefAt < b.length) || text(xrefAt, xrefAt + 4) !== 'xref') return null
  const sections: { first: number; count: number; rows: number }[] = []
  for (let at = xrefAt + 4; ; ) {
    const head = /^\s*(\d+) (\d+)\s+/.exec(text(at, at + 32))
    if (!head) break
    const [first, count] = [Number(head[1]), Number(head[2])]
    sections.push({ first, count, rows: at + head[0].length })
    at += head[0].length + count * 20
  }
  /** Where an object starts, or -1. */
  const start = (num: number): number => {
    const s = sections.find((s) => num >= s.first && num < s.first + s.count)
    const row = s && /^(\d{10}) \d{5} n/.exec(text(s.rows + (num - s.first) * 20, s.rows + (num - s.first) * 20 + 18))
    const at = row ? Number(row[1]) : -1
    return text(at, at + 24).startsWith(`${num} 0 obj`) ? at : -1
  }
  /** The object that has the byte at `at` in it, or 0. */
  const holder = (at: number): number => {
    for (let i = b.lastIndexOf(0x6f, at); i > 0; i = b.lastIndexOf(0x6f, i - 1)) {
      const num = b[i + 1] === 0x62 && b[i + 2] === 0x6a ? /(\d+) 0 $/.exec(text(i - 14, i)) : null
      // A string can say that too, but the table doesn't lead there.
      if (num && start(Number(num[1])) === i - num[0].length) return Number(num[1])
    }
    return 0
  }
  return { start, holder }
}

/**
 * The rows of a classic cross-reference table for objects that are there, and where the trailer
 * after it starts, or null when it isn't one. Rows take 20 bytes, and each number is read in one go:
 * a save reads them more than once, with code that hasn't run before, and byte by byte that adds up.
 */
export function tableRows(bytes: Uint8Array, xrefAt: number): { rows: { num: number; start: number; gen: number }[]; trailerAt: number } | null {
  if (!startsWith(bytes, xrefAt, 'xref')) return null
  const table = new TextDecoder('latin1').decode(bytes.subarray(xrefAt))
  const rows: { num: number; start: number; gen: number }[] = []
  const section = /\s*(\d+)[ \t]+(\d+)\s+/y
  let at = 4
  for (section.lastIndex = at; ; section.lastIndex = at) {
    const head = section.exec(table)
    if (!head) break
    at = section.lastIndex
    const first = Number(head[1])
    const count = Number(head[2])
    if (at + count * 20 > table.length) return null
    for (let k = 0; k < count; k++, at += 20) {
      const type = table.charCodeAt(at + 17)
      const start = Number(table.slice(at, at + 10))
      if ((type !== 0x6e && type !== 0x66) || table.charCodeAt(at + 10) !== 0x20 || table.charCodeAt(at + 16) !== 0x20 || !(start >= 0)) return null
      if (type === 0x6e) rows.push({ num: first + k, start, gen: Number(table.slice(at + 11, at + 16)) })
    }
  }
  while (isSpace(table.charCodeAt(at))) at++
  return table.startsWith('trailer', at) ? { rows, trailerAt: xrefAt + at } : null
}

/** A file PDFium saved (whole objects and one classic cross-reference table), read for editing. */
export function parse(bytes: Uint8Array) {
  const unreadable = () => new Error('Couldn’t copy the form fields of that PDF.')
  const tail = latin1(bytes.subarray(Math.max(0, bytes.length - 64)))
  const xrefAt = Number(/startxref\s+(\d+)\s+%%EOF\s*$/.exec(tail)?.[1])
  if (!Number.isInteger(xrefAt) || xrefAt <= 0 || xrefAt >= bytes.length) throw unreadable()
  const table = tableRows(bytes, xrefAt)
  if (!table) throw unreadable()
  const objects: { num: number; gen: number; start: number; end: number; dict?: Dict | null }[] = table.rows.map(({ num, gen, start }) => ({ num, gen, start, end: 0 }))
  const trailerAt = table.trailerAt - xrefAt
  let tableText: string | undefined
  if (!objects.length) throw unreadable()
  objects.sort((a, b) => a.start - b.start)
  objects.forEach((o, i) => (o.end = objects[i + 1]?.start ?? xrefAt))
  if (objects.some((o) => !(o.start > 0 && o.start < o.end))) throw unreadable()
  let dictAt = xrefAt + trailerAt + 7
  while (dictAt < bytes.length && isSpace(bytes[dictAt])) dictAt++
  const trailer = scanDict(bytes, dictAt, bytes.length)
  if (!trailer) throw unreadable()

  const byNum = new Map(objects.map((o) => [o.num, o]))
  /** An object's dictionary, unless it belongs to a stream (fields and popups never do). */
  const dictOf = (num: number) => {
    const o = byNum.get(num)
    if (!o) return null
    if (o.dict === undefined) o.dict = readDict(bytes, o.start, o.end)
    return o.dict?.stream ? null : o.dict
  }
  /** A value, or the dictionary it refers to. */
  const resolve = (v: Text | undefined): Text | undefined => (refOf(v) ? (dictOf(refOf(v)) ?? undefined) : v?.mask.startsWith('<<') ? v : undefined)
  /** The references in an array, kept in the value or in an object of its own (which has no strings). */
  const listOf = (v: Text | undefined) => {
    const own = refOf(v) ? byNum.get(refOf(v)) : undefined
    return refs(own ? latin1(bytes.subarray(own.start, own.end)).replace(/^\s*\d+\s+\d+\s+obj/, '') : (v?.mask.startsWith('[') ? v.mask : ''))
  }
  const root = refOf(get(trailer, 'Root'))
  const catalog = dictOf(root)
  /** The page objects, in order, by the page tree. `nodes` gets the ones above them. */
  const pages = (nodes: number[] = []) => {
    const out: number[] = []
    const seen = new Set<number>()
    const walk = (num: number) => {
      const d = dictOf(num)
      if (!d || seen.has(num)) return
      seen.add(num)
      if (PAGES_NODE.test(d.mask)) {
        nodes.push(num, refOf(get(d, 'Kids')))
        for (const kid of listOf(get(d, 'Kids'))) walk(kid)
      } else out.push(num)
    }
    if (catalog) walk(refOf(get(catalog, 'Pages')))
    return out
  }
  const tree = () => {
    const nodes: number[] = []
    return [...pages(nodes), ...nodes]
  }
  /** The objects some pages use, but not what's on other pages. A field comes with the ones above it, but not everything under those. */
  const used = (pageNums: Iterable<number>) => {
    const seen = new Set(pageNums)
    // What isn't a dictionary is an array or a plain value.
    const maskOf = (o: (typeof objects)[number]) => {
      if (o.dict === undefined) o.dict = readDict(bytes, o.start, o.end)
      return o.dict?.mask ?? latin1(bytes.subarray(o.start, o.end)).replace(/^\s*\d+\s+\d+\s+obj/, '')
    }
    const follow = (o: (typeof objects)[number]) => {
      let mask = maskOf(o)
      const kids = o.dict ? entries(o.dict).get('Kids') : undefined
      if (kids) mask = mask.slice(0, kids[0]) + mask.slice(kids[2])
      for (const ref of refs(mask)) {
        const to = byNum.get(ref)
        if (to && !seen.has(ref) && !PAGE_NODE.test(maskOf(to))) seen.add(ref)
      }
    }
    // Pages inherit resources from the nodes above them.
    const nodes: number[] = []
    pages(nodes)
    for (const num of nodes) if (PAGES_NODE.test(dictOf(num)?.mask ?? '')) follow(byNum.get(num)!)
    // A Set visits what's added while it's iterated.
    for (const num of seen) {
      const o = byNum.get(num)
      if (o) follow(o)
    }
    return [...seen].flatMap((num) => byNum.get(num) ?? [])
  }
  /** The top fields of the widgets on `pageNums`, in order. With `named`, the highest that have a name: a field's full name starts there. */
  const topFields = (pageNums: number[], named = false) => {
    const tops = new Set<number>()
    for (const num of pageNums) {
      for (const annot of listOf(get(dictOf(num) ?? { text: '', mask: '' }, 'Annots'))) {
        if (!WIDGET.test(dictOf(annot)?.mask ?? '')) continue
        let top = annot
        let first = 0
        for (let depth = 0, up = annot; depth < 64 && up && dictOf(up); depth++, up = refOf(get(dictOf(top)!, 'Parent'))) {
          top = up
          if (named && nameOf(up) !== null) first = up
        }
        tops.add(first || top)
      }
    }
    return [...tops]
  }
  /** A value, or the object it refers to, as text. */
  const direct = (v: Text | undefined) => {
    const o = refOf(v) ? byNum.get(refOf(v)) : undefined
    return o ? latin1(bytes.subarray(o.start, o.end)).replace(/^\s*\d+\s+\d+\s+obj\s*/, '').replace(/\s*endobj[\s\S]*$/, '') : v?.text
  }
  /** A field's partial name, or null when it has none. */
  const nameOf = (num: number) => decodeString(direct(get(dictOf(num) ?? EMPTY, 'T')) ?? '')
  /** The /BaseFont of a font in a /DR, or '' when it has none. */
  const baseFont = (v: Text) => (get(resolve(v) ?? EMPTY, 'BaseFont')?.mask ?? '').trim()
  return {
    bytes,
    objects,
    byNum,
    xrefAt,
    /** The table and trailer as text, read only when asked for. */
    get table() {
      return (tableText ??= latin1(bytes.subarray(xrefAt)))
    },
    trailerAt,
    trailer,
    dictOf,
    resolve,
    listOf,
    /** The catalog, read again after `forget`. */
    get catalog() {
      return dictOf(root)
    },
    /** Read an object's dictionary again: it changed in place since (as dropXfa changes it). */
    forget(num: number) {
      const o = byNum.get(num)
      if (o) o.dict = undefined
    },
    pages,
    topFields,
    nameOf,
    baseFont,
    used,
    tree,
    encrypted: !!get(trailer, 'Encrypt'),
  }
}

/**
 * Get a file PDFium saved ready for its pages to be imported: rename every /Parent link outside
 * the page tree to ALIAS, and mark each parent that has no /Type as an annotation, so the worker
 * can reach it through the annotation API. With `pages` (the object numbers of the pages being
 * copied), a parent field keeps only the kids on those pages, so the copy doesn't bring the rest
 * of the form along. With `join`, the pages' fields join the form of the document they go into:
 * a top field whose name the document uses gets a new one, and it carries the source form's /DA
 * and /DR, with a font that has another font's name in the document renamed. `join` gives the
 * document as PDFium saves it, without its encryption. `names` are new names to give, by the old
 * ones, and the names given come back. Returns null
 * when there is nothing to change, and throws when the file isn't laid out that way, since
 * copying its pages would break their fields. `joined` says whether any fields came along to
 * join the form.
 */
export function prepareImport(
  bytes: Uint8Array,
  pages?: ReadonlySet<number>,
  join?: () => Uint8Array,
  names: Readonly<Record<string, string>> = {},
): { bytes: Uint8Array; joined: boolean; names: Record<string, string> } | null {
  const p = parse(bytes)
  const { objects, dictOf, listOf } = p

  // The annotations on the pages being copied, and the fields above them.
  const wanted = pages ? new Set<number>() : undefined
  if (pages && wanted) {
    for (const num of pages) for (const ref of listOf(get(dictOf(num) ?? { text: '', mask: '' }, 'Annots'))) wanted.add(ref)
    // A Set visits what's added while it's iterated, so this climbs to the top fields.
    for (const num of wanted) for (const m of (dictOf(num)?.mask ?? '').matchAll(PARENT_REF)) wanted.add(Number(m[2]))
  }

  /** The objects that come along: with `pages`, only what those use, which in a big form is a small part. */
  const near = pages ? p.used(pages) : objects
  let changed = false
  let joined = false
  // A field that came in with earlier inserted pages may still be marked, with its form's fonts.
  const marks = new Map<number, Text>()
  const newNames = new Map<string, string>()
  for (const o of near) {
    const d = dictOf(o.num)
    if (d?.mask.includes(`/${JOIN}`)) {
      const mark = get(d, JOIN)
      if (mark && (refOf(mark) || mark.mask.startsWith('<<'))) marks.set(o.num, mark)
      drop(d, JOIN)
      changed = true
    }
  }
  if (join) {
    const tops = p.topFields(pages ? p.pages().filter((n) => pages.has(n)) : p.pages())
    joined = tops.length > 0
    // A string can't be moved into another object of an encrypted file; the worker decrypts first.
    if (joined && !p.encrypted) {
      // The document's top field names, on its pages and in its /AcroForm (a deleted page's field
      // stays there), and the fonts its form has or will have once a save merges what earlier
      // inserts carry.
      const listed = new Set<string>()
      const fonts = new Map<string, string>()
      let known = true
      try {
        const q = parse(join())
        if (q.encrypted) throw new Error('The strings can’t be read.')
        const addFonts = (dr: Text | undefined) => {
          const font = q.resolve(get(q.resolve(dr) ?? EMPTY, 'Font'))
          if (!font) return
          for (const [name, [, at, end]] of entries(font)) {
            if (!fonts.has(name)) fonts.set(name, q.baseFont({ text: font.text.slice(at, end), mask: font.mask.slice(at, end) }))
          }
        }
        const form = q.resolve(q.catalog ? get(q.catalog, 'AcroForm') : undefined)
        addFonts(form && get(form, 'DR'))
        for (const num of [...q.listOf(form && get(form, 'Fields')), ...q.topFields(q.pages(), true)]) {
          const name = q.nameOf(num)
          if (name !== null) listed.add(name)
          addFonts(get(q.dictOf(num) ?? EMPTY, JOIN))
        }
      } catch {
        known = false
      }
      // A document that can't be read might use any name. A name with a dot in it is a full name
      // that can clash with fields under another top field.
      const taken = (name: string) => !known || listed.has(name) || [...listed].some((n) => n.startsWith(name + '.') || name.startsWith(n + '.'))
      // Top fields of one name in the source are one field there, so they get one new name.
      const named = p.topFields(pages ? p.pages().filter((n) => pages.has(n)) : p.pages(), true)
      const own = new Set(named.map(p.nameOf))
      for (const num of named) {
        const name = p.nameOf(num)
        if (name === null || !taken(name)) continue
        let to = newNames.get(name) ?? (Object.hasOwn(names, name) ? names[name] : undefined)
        if (to === undefined) {
          let k = 2
          while (taken(`${name}_${k}`) || own.has(`${name}_${k}`)) k++
          to = `${name}_${k}`
          own.add(to)
        }
        newNames.set(name, to)
        put(dictOf(num)!, 'T', encodeString(to))
      }

      // The /DR the fields carry. A font whose name the document gives another font gets a new
      // name, in the /DR and in every /DA that uses it.
      const form = p.resolve(p.catalog ? get(p.catalog, 'AcroForm') : undefined)
      const dr = p.resolve(form && get(form, 'DR'))
      const renamed = new Map<string, string>()
      let carried: Text | undefined
      if (dr) {
        carried = { ...EMPTY }
        for (const [kind, [, at, end]] of entries(dr)) {
          const v = { text: dr.text.slice(at, end), mask: dr.mask.slice(at, end) }
          const font = kind === 'Font' ? p.resolve(v) : undefined
          if (!font) {
            put(carried, kind, v)
            continue
          }
          const names = entries(font)
          const out = { ...EMPTY }
          for (const [name, [, fAt, fEnd]] of names) {
            const f = { text: font.text.slice(fAt, fEnd), mask: font.mask.slice(fAt, fEnd) }
            const base = p.baseFont(f)
            let to = name
            if (fonts.has(name) && !(base && fonts.get(name) === base)) {
              let k = 2
              while (fonts.has(`${name}_${k}`) || names.has(`${name}_${k}`)) k++
              to = `${name}_${k}`
              renamed.set(name, to)
            }
            put(out, to, f)
          }
          put(carried, kind, out)
        }
      }
      const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
      const fontName = new RegExp(`/(${[...renamed.keys()].map(escape).join('|')})(?=[\\s/()<>[\\]{}%]|$)`, 'g')
      /** A /DA with the renamed fonts' new names, in one pass, so a new name isn't renamed again. */
      const fixDa = (v: Text): Text => {
        if (!renamed.size || !v.text.startsWith('(')) return v
        const text = v.text.replace(fontName, (_, from: string) => `/${renamed.get(from)}`)
        return { text, mask: '(' + ' '.repeat(text.length - 2) + ')' }
      }
      // Before the form's own /DA changes below.
      const da = form && get(form, 'DA')
      if (renamed.size) {
        for (const o of near) {
          const d = dictOf(o.num)
          const v = d?.mask.includes('/DA') ? get(d, 'DA') : undefined
          if (d && v) put(d, 'DA', fixDa(v))
        }
      }
      for (const num of tops) {
        const d = dictOf(num)!
        // Both are inherited, so on the top field they reach every field below it.
        if (da && !get(d, 'DA')) put(d, 'DA', fixDa(da))
        put(d, JOIN, marks.get(num) ?? carried ?? { text: 'true', mask: 'true' })
      }
      changed = true
    }
  }

  const parents = new Set<number>()
  // Popups and fields a page keeps in its list itself, which PDFium doesn't always make objects.
  for (const num of pages ?? p.pages()) {
    const page = dictOf(num)
    const list = page ? get(page, 'Annots') : undefined
    const own = p.byNum.get(refOf(list))
    if (own) {
      for (let i = own.start; i < own.end; i++) {
        if (bytes[i] !== 0x3c || bytes[i + 1] !== 0x3c) continue
        const d = scanDict(bytes, i, own.end)
        if (!d) break
        for (const m of d.mask.matchAll(PARENT_REF)) {
          bytes.set(ascii(ALIAS), i + m.index + 1)
          parents.add(Number(m[2]))
        }
        i = d.end - 1
      }
    } else if (list?.mask.includes('/Parent')) {
      edit(list, PARENT_REF, (m) => {
        parents.add(Number(m[2]))
        return `/${ALIAS}${m[1]}${m[2]}${m[3]}`
      })
      put(page!, 'Annots', list)
    }
  }
  for (const o of near) {
    const d = dictOf(o.num)
    if (!d || PAGE_NODE.test(d.mask) || !d.mask.includes('/Parent')) continue
    edit(d, PARENT_REF, (m) => {
      parents.add(Number(m[2]))
      return `/${ALIAS}${m[1]}${m[2]}${m[3]}`
    })
  }
  if (!parents.size && !changed) return null
  for (const num of parents) {
    const d = dictOf(num)
    if (!d) continue
    if (!/\/Type[\s/]/.test(d.mask)) edit(d, /^<</g, () => '<</Type/Annot')
    // The list can be an object of its own.
    if (wanted && get(d, 'Kids')) {
      const kids = `[${listOf(get(d, 'Kids')).filter((n) => wanted.has(n)).map((n) => `${n} ${p.byNum.get(n)?.gen ?? 0} R`).join(' ')}]`
      put(d, 'Kids', { text: kids, mask: kids })
    }
  }

  // For a copy, only the page tree and what comes along, so PDFium has little to open. It's never encrypted (see `join`).
  const kept = pages && join && !p.encrypted && new Set([...near.map((o) => o.num), refOf(get(p.trailer, 'Root')), ...p.tree()])
  return { bytes: rewrite(bytes, p, (o) => (o.dict && !o.dict.stream ? o.dict.text : undefined), kept || undefined), joined, names: Object.fromEntries(newNames) }
}

/** A file PDFium saved, with the resources these pages have from the page tree on the pages themselves. */
export function ownResources(bytes: Uint8Array, pages: number[]): Uint8Array {
  const p = parse(bytes)
  const changed = new Set<number>()
  // Those written out in the tree become an object, or each page would have its own copy.
  const shared = new Map<number, string>()
  const shares = new Map<Text, Text>()
  let next = 0
  for (const num of p.byNum.keys()) next = Math.max(next, num + 1)
  for (const num of pages) {
    const page = p.dictOf(num)
    let from: Text | null | undefined = page
    for (let up = 0; from && !get(from, 'Resources') && up < 64; up++) from = p.dictOf(refOf(get(from, 'Parent')))
    if (!page || !from || from === page) continue
    let resources = shares.get(from)
    if (!resources) {
      resources = get(from, 'Resources')!
      if (!refOf(resources)) {
        shared.set(next, resources.text)
        resources = { text: `${next} 0 R`, mask: `${next} 0 R` }
        next++
      }
      shares.set(from, resources)
    }
    put(page, 'Resources', resources)
    changed.add(num)
  }
  return changed.size ? rewrite(bytes, p, (o) => (changed.has(o.num) ? o.dict!.text : undefined), undefined, shared) : bytes
}

/** The file again, each object (or `only` some) in its place with `textOf` its new dictionary, then the `added` ones, and a new cross-reference table. */
export function rewrite(bytes: Uint8Array, p: ReturnType<typeof parse>, textOf: (o: ReturnType<typeof parse>['objects'][number]) => string | undefined, only?: ReadonlySet<number>, added?: ReadonlyMap<number, string>) {
  const parts: Uint8Array[] = [bytes.subarray(0, p.objects[0].start)]
  const objects = only ? p.objects.filter((o) => only.has(o.num)) : p.objects
  let length = parts[0].length
  const offsets = new Map<number, [number, number]>()
  for (const o of objects) {
    offsets.set(o.num, [length, o.gen])
    const text = textOf(o)
    const d = text === undefined ? null : o.dict!
    for (const part of d ? [bytes.subarray(o.start, d.start), ascii(text!), bytes.subarray(d.end, o.end)] : [bytes.subarray(o.start, o.end)]) {
      parts.push(part)
      length += part.length
    }
  }
  for (const [num, text] of added ?? []) {
    offsets.set(num, [length, 0])
    const part = ascii(`${num} 0 obj\r\n${text}\r\nendobj\r\n`)
    parts.push(part)
    length += part.length
  }
  let size = 0
  for (const n of offsets.keys()) size = Math.max(size, n + 1)
  let xref = `xref\r\n0 ${size}\r\n`
  for (let n = 0; n < size; n++) {
    const at = offsets.get(n)
    xref += at ? `${String(at[0]).padStart(10, '0')} ${String(at[1]).padStart(5, '0')} n\r\n` : `0000000000 ${n ? '00000' : '65535'} f\r\n`
  }
  let trailer = p.table.slice(p.trailerAt, p.table.lastIndexOf('startxref')).replace(/\/Prev\s+\d+/, '')
  if (added?.size) trailer = trailer.replace(/\/Size\s+\d+/, `/Size ${size}`)
  parts.push(ascii(`${xref}${trailer}startxref\r\n${length}\r\n%%EOF\r\n`))
  return concat(parts)
}

function concat(parts: Uint8Array[]) {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0))
  let at = 0
  for (const p of parts) {
    out.set(p, at)
    at += p.length
  }
  return out
}

/**
 * In a file PDFium saved, have each field on a page listed by the field above it. Undo brings a
 * deleted page back with new objects for its fields, and only the old ones are listed. Those go with
 * pagesRemoved, and a top field joins the form with joinFields.
 */
export function adoptFields(bytes: Uint8Array): Uint8Array {
  try {
    const p = parse(bytes)
    const added = new Map<number, number[]>()
    for (const page of p.pages()) {
      for (let num of p.listOf(get(p.dictOf(page) ?? EMPTY, 'Annots'))) {
        if (!WIDGET.test(p.dictOf(num)?.mask ?? '')) continue
        for (let depth = 0, up = 0; depth < 64 && (up = refOf(get(p.dictOf(num) ?? EMPTY, 'Parent'))) && p.dictOf(up); depth++, num = up) {
          const kids = added.get(up) ?? p.listOf(get(p.dictOf(up)!, 'Kids'))
          if (!kids.includes(num)) added.set(up, [...kids, num])
        }
      }
    }
    if (!added.size) return bytes
    for (const [num, kids] of added) {
      const list = `[${kids.map((n) => `${n} ${p.byNum.get(n)?.gen ?? 0} R`).join(' ')}]`
      put(p.dictOf(num)!, 'Kids', { text: list, mask: list })
    }
    return rewrite(bytes, p, (o) => (added.has(o.num) ? o.dict!.text : undefined))
  } catch {
    return bytes
  }
}

/**
 * In a file PDFium saved, add the inserted top fields on the pages (the ones marked with JOIN) to
 * the /AcroForm's /Fields, making the /AcroForm when there is none, merge the /DR each carries
 * into the form's, and drop the form's /XFA, which doesn't describe them. Returns the file itself
 * when there's nothing to add or it can't be read.
 */
export function joinFields(bytes: Uint8Array): Uint8Array {
  try {
    return joinParsed(bytes, parse(bytes))
  } catch {
    return bytes
  }
}

/**
 * In a file PDFium saved, take the /XFA out of the form, in place: spaces where it was, so nothing
 * moves. It holds the form a second time, with its own copy of the answers, which PDFium doesn't
 * update, and a reader that uses it would show the old ones. /NeedsRendering goes too: it tells
 * readers to draw the pages from the XFA. A form with no fields of its own is only XFA and keeps
 * it, and a file that can't be read stays as it is.
 */
export function dropXfa(bytes: Uint8Array, parsed?: ReturnType<typeof parse>): void {
  try {
    const p = parsed ?? parse(bytes)
    const { catalog, dictOf, listOf } = p
    const at = catalog && entries(catalog).get('AcroForm')
    if (!at) return
    const value = get(catalog, 'AcroForm')!
    const form = refOf(value) ? dictOf(refOf(value)) : { ...value, start: catalog.start + at[1] }
    const xfa = form && entries(form).get('XFA')
    if (!xfa || !listOf(get(form, 'Fields')).length) return
    bytes.fill(0x20, form.start + xfa[0], form.start + xfa[2])
    const rendering = entries(catalog).get('NeedsRendering')
    if (rendering) bytes.fill(0x20, catalog.start + rendering[0], catalog.start + rendering[2])
    // Whoever reads the file next with the same parse reads these two again.
    if (refOf(value)) p.forget(refOf(value))
    p.forget(refOf(get(p.trailer, 'Root')))
  } catch {
    // Left as PDFium wrote it.
  }
}

function joinParsed(bytes: Uint8Array, p: ReturnType<typeof parse>): Uint8Array {
  const { dictOf, resolve, listOf, catalog } = p
  if (!catalog) return bytes
  const root = refOf(get(p.trailer, 'Root'))
  const tops = p.topFields(p.pages())
  const formValue = get(catalog, 'AcroForm')
  const formNum = refOf(formValue)
  const form: Text | undefined = formNum ? dictOf(formNum) ?? undefined : formValue?.mask.startsWith('<<') ? formValue : undefined
  if (formNum && !form) return bytes
  const listed = new Set(form ? listOf(get(form, 'Fields')) : [])
  const carriers = tops.filter((num) => get(dictOf(num)!, JOIN))
  const added = carriers.filter((num) => !listed.has(num))
  if (!carriers.length) return bytes

  /** The dictionaries that change, by object number. Each keeps its number, so the strings of an
   *  encrypted file stay readable. */
  const updates = new Map<number, Text>()
  const copy = (t: Text): Text => ({ text: t.text, mask: t.mask })
  const newForm = copy(form ?? { text: '<<>>', mask: '<<>>' })
  if (added.length) {
    const fields = [...listed, ...added].map((n) => `${n} ${p.byNum.get(n)?.gen ?? 0} R`).join(' ')
    put(newForm, 'Fields', { text: `[${fields}]`, mask: `[${fields}]` })
    drop(newForm, 'XFA')
  }

  // Merge each carried /DR into the form's, without replacing a resource the form already has.
  for (const num of carriers) {
    const field = copy(dictOf(num)!)
    const carried = resolve(get(field, JOIN))
    drop(field, JOIN)
    updates.set(num, field)
    if (!carried) continue
    /** A dictionary entry of `parent` to edit, and how to write it back. */
    const open = (parent: Text, key: string) => {
      const v = get(parent, key)
      const num = refOf(v)
      if (num) {
        const d = updates.get(num) ?? (dictOf(num) ? copy(dictOf(num)!) : undefined)
        return d && { d, done: () => updates.set(num, d) }
      }
      if (v && !v.mask.startsWith('<<')) return undefined
      const d = copy(v ?? { text: '<<>>', mask: '<<>>' })
      return { d, done: () => put(parent, key, d) }
    }
    const dr = open(newForm, 'DR')
    if (!dr) continue
    for (const [kind, [, at, end]] of entries(carried)) {
      const from = resolve({ text: carried.text.slice(at, end), mask: carried.mask.slice(at, end) })
      const to = from && open(dr.d, kind)
      if (!from || !to) continue
      const have = entries(to.d)
      for (const [name, [, vAt, vEnd]] of entries(from)) {
        const value = { text: from.text.slice(vAt, vEnd), mask: from.mask.slice(vAt, vEnd) }
        if (have.has(name) || (p.encrypted && value.mask.includes('('))) continue
        put(to.d, name, value)
      }
      to.done()
    }
    dr.done()
  }

  if (formNum) updates.set(formNum, newForm)
  const newCatalog = copy(updates.get(root) ?? catalog)
  if (!formNum) put(newCatalog, 'AcroForm', newForm)
  // Only an XFA form needs rendering, and the form no longer has one.
  if (added.length) drop(newCatalog, 'NeedsRendering')
  if (newCatalog.text !== catalog.text) updates.set(root, newCatalog)

  return rewrite(bytes, p, (o) => updates.get(o.num)?.text)
}
