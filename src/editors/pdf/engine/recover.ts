// A PDF cut off before its end has lost its cross-reference table or stream, and the trailer that
// says which object is the catalog and how the file is encrypted. PDFium finds plain objects again
// by reading the file through, but not those packed in object streams, and without a trailer it
// gives up. recoverFile does what other readers do, and a little more: it finds every object that
// is still whole, also inside object streams (decrypted with the password), and adds a cross-
// reference stream that leads to them. When pages were lost, or the catalog was, it adds a page
// tree of the pages that are still whole, in their order, so the file opens with those.

import { security, type Security } from './crypt.ts'
import { entries, get, refOf, scanDict, type Text } from './relink.ts'

type Bytes = Uint8Array<ArrayBuffer>

/** What recoverFile made of a damaged file. */
export interface Recovered {
  bytes: Bytes
  /** The whole pages it opens with, and how many others it found that weren't. */
  pages: number
  lost: number
  /** Whether the file ends before its "%%EOF", as one cut off does; else it was damaged some other way. */
  cut: boolean
}

/** Why a file can't be recovered: no whole page in it, encrypted and missing the /ID its key is
 *  made from (revisions 2 to 4), encrypted with another password than the one given, or nothing
 *  this can help with (no objects at all, as in a file that isn't a PDF, or another security
 *  handler than the password one), where the reader's own error says more. */
export type Unrecoverable = 'no-pages' | 'locked' | 'password' | 'not-mine'

const isSpace = (c: number) => c === 0x20 || c === 0x0a || c === 0x0d || c === 0x09 || c === 0x0c || c === 0x00
const isDigit = (c: number) => c >= 0x30 && c <= 0x39
const startsWith = (b: Uint8Array, at: number, s: string) => {
  for (let i = 0; i < s.length; i++) if (b[at + i] !== s.charCodeAt(i)) return false
  return true
}
const ascii = (s: string) => {
  const out = new Uint8Array(s.length)
  for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i)
  return out
}
/** Text is made of an object's bytes at most, never the whole file: one string can't hold a file
 *  of half a gigabyte, and one that big here would only be a damaged stream. */
const MAX_TEXT = 16 << 20
const latin1 = (b: Uint8Array) => {
  if (b.length > MAX_TEXT) return ''
  let s = ''
  for (let i = 0; i < b.length; i += 8192) s += String.fromCharCode(...b.subarray(i, i + 8192))
  return s
}
/** Where `word` is next in `b`, from `from`, or -1. Found by its bytes: a damaged file can be too big for one string. */
function find(b: Uint8Array, word: string, from = 0): number {
  const first = word.charCodeAt(0)
  for (let at = b.indexOf(first, from); at >= 0; at = b.indexOf(first, at + 1)) if (startsWith(b, at, word)) return at
  return -1
}

interface Plain {
  num: number
  gen: number
  /** Where "N G obj" starts, where its value starts, and where the object ends (its "endobj", or the next object). */
  at: number
  body: number
  end: number
  whole: boolean
}

/** Every "N G obj" in the file; for a number found twice, the later one, as an update would. */
function plainObjects(b: Uint8Array): Map<number, Plain> {
  const heads: Omit<Plain, 'end' | 'whole'>[] = []
  for (let at = find(b, 'obj'); at >= 0; at = find(b, 'obj', at + 3)) {
    if (!isSpace(b[at - 1]) || (at + 3 < b.length && !isSpace(b[at + 3]) && b[at + 3] !== 0x3c && b[at + 3] !== 0x5b && b[at + 3] !== 0x28 && b[at + 3] !== 0x2f)) continue
    // Back over "N G" before the keyword.
    let i = at - 1
    const number = () => {
      while (i > 0 && isSpace(b[i])) i--
      let n = 0
      let digits = 0
      for (let scale = 1; i >= 0 && isDigit(b[i]) && digits < 8; i--, digits++, scale *= 10) n += (b[i] - 0x30) * scale
      return digits ? n : -1
    }
    const gen = number()
    if (gen < 0 || !isSpace(b[i])) continue
    const num = number()
    // Before the number: the start of the file, white space, or the end of something else.
    if (num < 1 || gen > 65535 || (i >= 0 && !isSpace(b[i]) && b[i] !== 0x3e && b[i] !== 0x29 && b[i] !== 0x5d)) continue
    heads.push({ num, gen, at: i + 1, body: at + 3 })
  }
  const out = new Map<number, Plain>()
  heads.forEach((h, k) => {
    const next = heads[k + 1]?.at ?? b.length
    const endobj = lastIndex(b, 'endobj', h.body, next)
    // A later copy that's cut off doesn't hide an earlier one that's whole, as from an update cut short.
    const earlier = out.get(h.num)
    if (endobj < 0 && earlier?.whole) return
    out.set(h.num, { ...h, end: endobj >= 0 ? endobj : next, whole: endobj >= 0 })
  })
  return out
}

/** The last place `word` is in `b` between `from` and `to`, or -1. */
function lastIndex(b: Uint8Array, word: string, from: number, to: number): number {
  for (let at = to - word.length; at >= from; at--) if (b[at] === word.charCodeAt(0) && startsWith(b, at, word)) return at
  return -1
}

async function inflate(data: Uint8Array<ArrayBuffer>): Promise<Bytes | null> {
  try {
    return new Uint8Array(await new Response(new Blob([data]).stream().pipeThrough(new DecompressionStream('deflate'))).arrayBuffer())
  } catch {
    return null
  }
}

/** An object's value, as relink.ts reads dictionaries: text, and a mask without strings' contents. */
interface Value {
  dict: (Text & { end: number }) | null
  /** Where its stream's data starts, and the data, when it's whole. */
  stream?: Bytes
}

/**
 * Make a file that was cut off before its end, or lost its table some other way, open: every
 * whole object it still has, a cross-reference stream that finds them, and if some pages aren't
 * whole or the catalog is gone, a page tree of the whole pages. `password` opens an encrypted one.
 */
export async function recoverFile(bytes: Uint8Array, password = ''): Promise<Recovered | Unrecoverable> {
  const b = bytes
  const plain = plainObjects(b)
  if (!plain.size) return 'not-mine'
  const values = new Map<number, Value>()
  const read = (o: Plain): Value => {
    let v = values.get(o.num)
    if (v) return v
    let i = o.body
    while (i < o.end && isSpace(b[i])) i++
    const dict = b[i] === 0x3c && b[i + 1] === 0x3c ? scanDict(b, i, o.end) : null
    v = { dict }
    if (dict) {
      let s = dict.end
      while (s < o.end && isSpace(b[s])) s++
      if (startsWith(b, s, 'stream')) {
        s += 6
        if (b[s] === 0x0d) s++
        if (b[s] === 0x0a) s++
        const end = lastIndex(b, 'endstream', s, o.end)
        const length = lengthOf(dict)
        if (end >= 0) {
          // The length the dictionary gives, unless it's wrong; else up to "endstream", without its line break.
          let to = Number.isInteger(length) && length >= 0 && s + length <= end ? s + length : end
          if (to === end) while (to > s && (b[to - 1] === 0x0a || b[to - 1] === 0x0d)) to--
          v.stream = b.slice(s, to)
        }
      }
    }
    // An object cut off just before its "endobj" is whole all the same, when its value is.
    if (!o.whole && dict) {
      let s = dict.end
      while (s < o.end && isSpace(b[s])) s++
      o.whole = !startsWith(b, s, 'stream') || v.stream !== undefined
    }
    values.set(o.num, v)
    return v
  }
  /** Whether an object is whole: it ends with "endobj", or its value does, as when only that was cut off. */
  const isWhole = (o: Plain | undefined): o is Plain => {
    if (!o) return false
    if (!o.whole) read(o)
    return o.whole
  }
  /** A /Length that's a number, or a reference to a plain object that holds one. */
  const lengthOf = (dict: Text): number => {
    const v = get(dict, 'Length')
    const ref = refOf(v)
    if (!ref) return Number(v?.mask.trim())
    const o = plain.get(ref)
    return isWhole(o) ? Number(latin1(b.subarray(o.body, o.end)).trim()) : NaN
  }

  // What the trailers and cross-reference streams that survived say: the last one that says it.
  const said = new Map<string, Text>()
  const take = (d: Text | null | undefined) => {
    if (!d) return
    for (const key of ['ID', 'Encrypt', 'Info', 'Root']) {
      const v = get(d, key)
      if (v) said.set(key, v)
    }
  }
  for (let at = find(b, 'trailer'); at >= 0; at = find(b, 'trailer', at + 7)) {
    let i = at + 7
    while (i < b.length && isSpace(b[i])) i++
    take(scanDict(b, i, Math.min(b.length, i + 65536)))
  }
  for (const o of plain.values()) {
    const d = isWhole(o) ? read(o).dict : null
    if (d && get(d, 'Type')?.mask.trim() === '/XRef') take(d)
  }

  // Encryption: its dictionary, and the /ID a key of revision 2 to 4 is made from.
  let sec: Security | null = null
  let encryptNum = refOf(said.get('Encrypt'))
  if (!encryptNum) {
    for (const o of plain.values()) {
      const d = isWhole(o) ? read(o).dict : null
      // An encryption dictionary: the password handler's, or another one (certificates).
      if (d && get(d, 'Filter') && ((get(d, 'O') && get(d, 'U')) || get(d, 'Recipients') || get(d, 'SubFilter')) && (get(d, 'V') || get(d, 'R'))) encryptNum = o.num
    }
  }
  if (encryptNum) {
    const d = plain.get(encryptNum) && read(plain.get(encryptNum)!).dict
    if (!d) return 'locked'
    // Certificates and other handlers aren't a password's to open.
    if (get(d, 'Filter')?.mask.trim() !== '/Standard') return 'not-mine'
    const trailer = { text: `<</ID ${said.get('ID')?.text ?? '[]'}>>`, mask: `<</ID ${said.get('ID')?.mask ?? '[]'}>>` }
    // Revisions 2 to 4 make the key from the /ID, which is only in the trailer.
    if (Number(get(d, 'R')?.mask.trim()) < 5 && !said.get('ID')) return 'locked'
    sec = await security(trailer, d, password).catch(() => null)
    if (!sec) return 'password'
  }

  // Objects in object streams, decrypted and decompressed. A later definition of a number wins.
  const members = new Map<number, { stream: number; index: number; text: Text; at: number }>()
  for (const o of plain.values()) {
    if (!isWhole(o)) continue
    const v = read(o)
    if (!v.dict || get(v.dict, 'Type')?.mask.trim() !== '/ObjStm' || !v.stream) continue
    let data: Bytes | null = v.stream
    if (sec && data) data = sec.decryptStream(o.num, o.gen, data)
    const filter = get(v.dict, 'Filter')?.mask.trim()
    if (data && (filter === '/FlateDecode' || filter === '[/FlateDecode]' || filter === '[ /FlateDecode ]')) data = await inflate(data)
    else if (filter) data = null
    const first = Number(get(v.dict, 'First')?.mask.trim())
    const n = Number(get(v.dict, 'N')?.mask.trim())
    if (!data || !Number.isInteger(first) || !Number.isInteger(n) || first > data.length) continue
    const head = latin1(data.subarray(0, first)).trim().split(/\s+/).map(Number)
    for (let k = 0; k < n && 2 * k + 1 < head.length; k++) {
      const [num, off] = [head[2 * k], head[2 * k + 1]]
      const from = first + off
      const to = 2 * k + 3 < head.length ? first + head[2 * k + 3] : data.length
      if (!Number.isInteger(num) || !Number.isInteger(off) || from > data.length) continue
      const later = plain.get(num)
      if (later && later.at > o.at && isWhole(later)) continue
      const prior = members.get(num)
      if (prior && prior.at > o.at) continue
      const t = latin1(data.subarray(from, Math.min(to, data.length)))
      members.set(num, { stream: o.num, index: k, text: { text: t, mask: t }, at: o.at })
    }
  }

  /** An object's dictionary, wherever it is: a plain object's, or one in an object stream. */
  const dictOf = (num: number): Text | null => {
    const m = members.get(num)
    const p = plain.get(num)
    if (m && (!p || p.at < m.at || !isWhole(p))) {
      const at = m.text.mask.indexOf('<<')
      return at < 0 ? null : (scanDict(ascii(m.text.text), at, m.text.text.length) ?? null)
    }
    return isWhole(p) ? read(p).dict : null
  }
  const exists = (num: number) => members.has(num) || isWhole(plain.get(num))
  const typeOf = (num: number) => {
    const d = dictOf(num)
    return d ? (get(d, 'Type')?.mask.trim() ?? '') : ''
  }
  const refs = (v: Text | undefined) => [...(v?.mask.matchAll(/(\d+)\s+\d+\s+R/g) ?? [])].map((m) => Number(m[1]))

  // The catalog: the trailer's, or the last one in the file.
  let catalog = refOf(said.get('Root'))
  if (!catalog || typeOf(catalog) !== '/Catalog') {
    catalog = 0
    let at = -1
    for (const num of new Set([...plain.keys(), ...members.keys()])) {
      if (typeOf(num) !== '/Catalog') continue
      const where = isWhole(plain.get(num)) ? plain.get(num)!.at : members.get(num)!.at
      if (where > at) [catalog, at] = [num, where]
    }
  }

  // The pages, in the order the page trees still give, then any the trees don't reach.
  const pages: number[] = []
  const seen = new Set<number>()
  const walk = (num: number, depth: number) => {
    if (seen.has(num) || depth > 64) return
    seen.add(num)
    const d = dictOf(num)
    const type = d ? (get(d, 'Type')?.mask.trim() ?? '') : ''
    if (type === '/Page') pages.push(num)
    else if (d && type === '/Pages') {
      const kids = get(d, 'Kids')
      const list = refOf(kids) ? dictless(refOf(kids)) : kids
      for (const kid of refs(list)) walk(kid, depth + 1)
    }
  }
  /** An array that's an object of its own, as text. */
  const dictless = (num: number): Text | undefined => {
    const m = members.get(num)
    if (m) return m.text
    const p = plain.get(num)
    if (!isWhole(p)) return undefined
    const t = latin1(b.subarray(p.body, p.end))
    return { text: t, mask: t }
  }
  const rootPages = catalog ? refOf(get(dictOf(catalog)!, 'Pages')) : 0
  if (rootPages) walk(rootPages, 0)
  const all = [...new Set([...plain.keys(), ...members.keys()])].sort((x, y) => x - y)
  // Trees whose root is gone: their top nodes are the ones without a parent that exists.
  for (const num of all) if (typeOf(num) === '/Pages' && !exists(refOf(get(dictOf(num)!, 'Parent')))) walk(num, 0)
  for (const num of all) if (!seen.has(num) && typeOf(num) === '/Page') pages.push(num)

  // A page is whole when its dictionary is, and so is each of its content streams.
  const contentsOf = (d: Text): number[] => {
    const v = get(d, 'Contents')
    const r = refOf(v)
    if (!r) return refs(v)
    const p = plain.get(r)
    if (isWhole(p) && read(p).stream !== undefined) return [r]
    // An array of streams that's an object of its own.
    const list = dictless(r)
    return list?.mask.trimStart().startsWith('[') ? refs(list) : [r]
  }
  const whole = pages.filter((num) => {
    const d = dictOf(num)
    return !!d && contentsOf(d).every((c) => isWhole(plain.get(c)) && read(plain.get(c)!).stream !== undefined)
  })
  if (!whole.length) return 'no-pages'

  // The file again, as it was, with what makes it open added at its end.
  const max = all.at(-1) ?? 0
  let next = max + 1
  const added: [number, string][] = []
  const treeWhole = !!catalog && !!rootPages && pages.length === whole.length && whole.every((n) => seen.has(n))
  if (!treeWhole) {
    const tree = next++
    added.push([tree, `<</Type/Pages/Count ${whole.length}/Kids[${whole.map((n) => `${n} 0 R`).join(' ')}]>>`])
    // The catalog keeps its number, so its strings stay readable in an encrypted file.
    const old = catalog ? dictOf(catalog) : null
    let text = `<</Type/Catalog/Pages ${tree} 0 R>>`
    if (old) {
      const e = entries(old).get('Pages')
      text = e ? old.text.slice(0, e[1]) + `${tree} 0 R` + old.text.slice(e[2]) : old.text.slice(0, -2) + `/Pages ${tree} 0 R>>`
    }
    if (!catalog) catalog = next++
    added.push([catalog, text])
  }

  const rows = new Map<number, [number, number, number]>()
  for (const [num, p] of plain) if (isWhole(p) && !(members.has(num) && members.get(num)!.at > p.at)) rows.set(num, [1, p.at, p.gen])
  for (const [num, m] of members) if (!rows.has(num)) rows.set(num, [2, m.stream, m.index])
  const parts: Uint8Array[] = [b, ascii('\n')]
  let length = b.length + 1
  for (const [num, text] of added) {
    rows.set(num, [1, length, 0])
    const obj = ascii(`${num} 0 obj\n${text}\nendobj\n`)
    parts.push(obj)
    length += obj.length
  }
  const xrefNum = next++
  rows.set(xrefNum, [1, length, 0])
  const w = Math.max(4, Math.ceil(Math.log2(length + 1) / 8))
  const table = new Uint8Array((xrefNum + 1) * (1 + w + 2))
  for (let num = 0; num <= xrefNum; num++) {
    const [type, field, last] = rows.get(num) ?? [0, 0, num ? 0 : 65535]
    const row = num * (1 + w + 2)
    table[row] = type
    for (let k = 0; k < w; k++) table[row + 1 + k] = Math.floor(field / 2 ** (8 * (w - 1 - k))) & 0xff
    table[row + 1 + w] = last >> 8
    table[row + 2 + w] = last & 0xff
  }
  let trailer = `/Root ${catalog} 0 R`
  if (encryptNum) trailer += `/Encrypt ${encryptNum} 0 R`
  for (const key of ['ID', 'Info']) if (said.get(key) && (key !== 'Info' || exists(refOf(said.get(key))))) trailer += `/${key} ${said.get(key)!.text}`
  const head = ascii(`${xrefNum} 0 obj\n<</Type/XRef/Size ${xrefNum + 1}/W[1 ${w} 2]${trailer}/Length ${table.length}>>stream\n`)
  const tail = ascii(`\nendstream\nendobj\nstartxref\n${length}\n%%EOF\n`)
  parts.push(head, table, tail)
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0))
  let at = 0
  for (const part of parts) {
    out.set(part, at)
    at += part.length
  }
  let end = ''
  for (let i = Math.max(0, b.length - 32); i < b.length; i++) end += String.fromCharCode(b[i])
  return { bytes: out, pages: whole.length, lost: pages.length - whole.length, cut: !/%%EOF\s*$/.test(end) }
}
