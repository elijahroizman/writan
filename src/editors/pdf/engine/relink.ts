// PDFium's page import (FPDF_ImportPagesByIndex) copies everything a page points to except the
// /Parent of a form field or popup: the copy keeps pointing into the source document. Once the
// source closes, saving reads freed memory and fails ("Out of bounds memory access"); while it is
// open, the saved fields point at objects that aren't in the file. So before importing, the
// source's /Parent links are renamed to ALIAS, which the import does follow, and afterwards the
// worker turns them back into /Parent (worker.ts, restoreParents).
//
// Pages inserted into a document also join its form. Fields with the same full name are one
// field in a PDF, so an inserted top field whose name the document already uses gets a new one
// (prepareImport), and the form's font settings come along on the field. PDFium can't edit the
// document's /AcroForm, so each save adds the inserted fields to it (joinFields).

/** The key a field's /Parent travels under during an import. */
export const ALIAS = 'WritanParent'
/** The key the source form's /DR travels under on an inserted top field, until a save merges it. */
const CARRY = 'WritanDR'

const PAGE_NODE = /\/Type\s*\/Pages?(?![^\s/<>[\](){}%])/
const PAGES_NODE = /\/Type\s*\/Pages(?![^\s/<>[\](){}%])/
const WIDGET = /\/Subtype\s*\/Widget(?![^\s/<>[\](){}%])/
const PARENT_REF = /\/Parent(\s*)(\d+)(\s+\d+\s+R)/g
const KIDS = /\/Kids\s*\[([^\]]*)\]/g
const REF = /(\d+)\s+(\d+)\s+R/g
const SPACE = new Set([0x00, 0x09, 0x0a, 0x0c, 0x0d, 0x20])
const DELIMITER = /[\s/<>[\](){}%]/

const latin1 = (bytes: Uint8Array) => {
  let s = ''
  for (let i = 0; i < bytes.length; i += 8192) s += String.fromCharCode(...bytes.subarray(i, i + 8192))
  return s
}
const ascii = (s: string) => Uint8Array.from(s, (c) => c.charCodeAt(0))
const startsWith = (bytes: Uint8Array, at: number, word: string) => [...word].every((c, i) => bytes[at + i] === c.charCodeAt(0))
const refs = (text: string) => [...text.matchAll(REF)].map((m) => Number(m[1]))

/** Some PDF text, and the same with each string's content and each comment blanked out, so keys
 *  are found by pattern without matching what a field's value says. Strings keep their brackets
 *  in the mask as ( ), hex strings too. */
interface Text {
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
function scanDict(bytes: Uint8Array, start: number, to: number): (Text & { end: number }) | null {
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
function readDict(bytes: Uint8Array, from: number, to: number): Dict | null {
  let i = from
  while (i < to && !startsWith(bytes, i, 'obj')) i++
  i += 3
  while (i < to && SPACE.has(bytes[i])) i++
  if (!startsWith(bytes, i, '<<')) return null
  const d = scanDict(bytes, i, to)
  if (!d) return null
  let after = d.end
  while (after < to && SPACE.has(bytes[after])) after++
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
function entries(d: Text): Map<string, [number, number, number]> {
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

function get(d: Text, key: string): Text | undefined {
  const e = entries(d).get(key)
  return e && { text: d.text.slice(e[1], e[2]), mask: d.mask.slice(e[1], e[2]) }
}

function splice(d: Text, start: number, end: number, v: Text) {
  d.text = d.text.slice(0, start) + v.text + d.text.slice(end)
  d.mask = d.mask.slice(0, start) + v.mask + d.mask.slice(end)
}

/** Set `key` to `v`, in place of its value or at the end. */
function put(d: Text, key: string, v: Text) {
  const e = entries(d).get(key)
  if (e) splice(d, e[1], e[2], v)
  else splice(d, d.mask.length - 2, d.mask.length - 2, { text: `/${key} ${v.text}`, mask: `/${key} ${v.mask}` })
}

function drop(d: Text, key: string) {
  const e = entries(d).get(key)
  if (e) splice(d, e[0], e[2], { text: '', mask: '' })
}

/** The object number a value refers to, or 0. */
const refOf = (v: Text | undefined) => Number(/^\s*(\d+)\s+\d+\s+R\s*$/.exec(v?.mask ?? '')?.[1] ?? 0)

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

/** A PDF string (literal or hex) as text, or null when `text` isn't one. */
export function decodeString(text: string): string | null {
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
  if (bytes[0] === 0xfe && bytes[1] === 0xff) {
    let s = ''
    for (let i = 2; i + 1 < bytes.length; i += 2) s += String.fromCharCode((bytes[i] << 8) | bytes[i + 1])
    return s
  }
  if (bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf) return new TextDecoder().decode(new Uint8Array(bytes.slice(3)))
  return String.fromCharCode(...bytes)
}

/** Text as a PDF string: literal when it's plain ASCII, else UTF-16 in hex. */
export function encodeString(s: string): Text {
  const text = /^[\x20-\x7e]*$/.test(s)
    ? `(${s.replace(/[\\()]/g, '\\$&')})`
    : `<FEFF${s.split('').map((c) => c.charCodeAt(0).toString(16).padStart(4, '0')).join('')}>`
  return { text, mask: '(' + ' '.repeat(text.length - 2) + ')' }
}

/** A file PDFium saved (whole objects and one classic cross-reference table), read for editing. */
function parse(bytes: Uint8Array) {
  const unreadable = () => new Error('Couldn’t copy the form fields of that PDF.')
  const tail = latin1(bytes.subarray(Math.max(0, bytes.length - 64)))
  const xrefAt = Number(/startxref\s+(\d+)\s+%%EOF\s*$/.exec(tail)?.[1])
  if (!Number.isInteger(xrefAt) || xrefAt <= 0 || xrefAt >= bytes.length) throw unreadable()
  const table = latin1(bytes.subarray(xrefAt))
  const trailerAt = table.indexOf('trailer')
  if (!table.startsWith('xref') || trailerAt < 0) throw unreadable()
  const objects: { num: number; gen: number; start: number; end: number; dict?: Dict | null }[] = []
  const rows = table.slice(4, trailerAt).trim().split(/\r?\n|\r/)
  for (let i = 0; i < rows.length; ) {
    const [first, count] = rows[i++].trim().split(/\s+/).map(Number)
    if (!Number.isInteger(first) || !Number.isInteger(count)) throw unreadable()
    for (let k = 0; k < count; k++, i++) {
      const [offset, gen, type] = (rows[i] ?? '').trim().split(/\s+/)
      if (type === 'n') objects.push({ num: first + k, gen: Number(gen), start: Number(offset), end: 0 })
    }
  }
  if (!objects.length) throw unreadable()
  objects.sort((a, b) => a.start - b.start)
  objects.forEach((o, i) => (o.end = objects[i + 1]?.start ?? xrefAt))
  if (objects.some((o) => !(o.start > 0 && o.start < o.end))) throw unreadable()
  let dictAt = xrefAt + trailerAt + 7
  while (dictAt < bytes.length && SPACE.has(bytes[dictAt])) dictAt++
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
  const catalog = dictOf(refOf(get(trailer, 'Root')))
  /** The page objects, in order, by the page tree. */
  const pages = () => {
    const out: number[] = []
    const seen = new Set<number>()
    const walk = (num: number) => {
      const d = dictOf(num)
      if (!d || seen.has(num)) return
      seen.add(num)
      if (PAGES_NODE.test(d.mask)) for (const kid of listOf(get(d, 'Kids'))) walk(kid)
      else out.push(num)
    }
    if (catalog) walk(refOf(get(catalog, 'Pages')))
    return out
  }
  /** The top fields of the widgets on `pageNums`, in order. */
  const topFields = (pageNums: number[]) => {
    const tops = new Set<number>()
    for (const num of pageNums) {
      for (const annot of listOf(get(dictOf(num) ?? { text: '', mask: '' }, 'Annots'))) {
        if (!WIDGET.test(dictOf(annot)?.mask ?? '')) continue
        let top = annot
        for (let depth = 0, up = 0; depth < 64 && (up = refOf(get(dictOf(top)!, 'Parent'))) && dictOf(up); depth++) top = up
        tops.add(top)
      }
    }
    return [...tops]
  }
  return { objects, byNum, xrefAt, table, trailerAt, trailer, dictOf, resolve, listOf, catalog, pages, topFields, encrypted: !!get(trailer, 'Encrypt') }
}

/**
 * Get a file PDFium saved ready for its pages to be imported: rename every /Parent link outside
 * the page tree to ALIAS, and mark each parent that has no /Type as an annotation, so the worker
 * can reach it through the annotation API. With `pages` (the object numbers of the pages being
 * copied), a parent field keeps only the kids on those pages, so the copy doesn't bring the rest
 * of the form along. With `names` (the full names of the fields already in the document the pages
 * go into), the pages' fields join that document's form: a top field whose name is taken gets a
 * new one, and it carries the source form's /DA and /DR. Returns null when there is nothing to
 * change, and throws when the file isn't laid out that way, since copying its pages would break
 * their fields. `joined` says whether any fields came along to join the form.
 */
export function prepareImport(bytes: Uint8Array, pages?: ReadonlySet<number>, names?: () => string[]): { bytes: Uint8Array; joined: boolean } | null {
  const p = parse(bytes)
  const { objects, dictOf, listOf } = p

  // The annotations on the pages being copied, and the fields above them.
  const wanted = pages ? new Set<number>() : undefined
  if (pages && wanted) {
    for (const num of pages) for (const ref of listOf(get(dictOf(num) ?? { text: '', mask: '' }, 'Annots'))) wanted.add(ref)
    // A Set visits what's added while it's iterated, so this climbs to the top fields.
    for (const num of wanted) for (const m of (dictOf(num)?.mask ?? '').matchAll(PARENT_REF)) wanted.add(Number(m[2]))
  }

  let changed = false
  let joined = false
  // A field that came in with earlier inserted pages may still carry a form's /DR.
  for (const o of objects) {
    const d = dictOf(o.num)
    if (d?.mask.includes(`/${CARRY}`)) {
      drop(d, CARRY)
      changed = true
    }
  }
  if (names) {
    const tops = p.topFields(p.pages())
    joined = tops.length > 0
    // A string can't be moved into another object of an encrypted file; the worker decrypts first.
    if (joined && !p.encrypted) {
      const form = p.resolve(p.catalog ? get(p.catalog, 'AcroForm') : undefined)
      const da = form && get(form, 'DA')
      const dr = form && get(form, 'DR')
      const existing = names()
      const taken = (name: string) => existing.some((n) => n === name || n.startsWith(name + '.'))
      const own = new Set(tops.map((num) => decodeString(get(dictOf(num)!, 'T')?.text ?? '')))
      for (const num of tops) {
        const d = dictOf(num)!
        const name = decodeString(get(d, 'T')?.text ?? '')
        if (name !== null && taken(name)) {
          let k = 2
          while (taken(`${name}_${k}`) || own.has(`${name}_${k}`)) k++
          own.add(`${name}_${k}`)
          put(d, 'T', encodeString(`${name}_${k}`))
        }
        // Both are inherited, so on the top field they reach every field below it.
        if (da && !get(d, 'DA')) put(d, 'DA', da)
        if (dr) put(d, CARRY, dr)
      }
      changed = true
    }
  }

  const parents = new Set<number>()
  for (const o of objects) {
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
    if (wanted) edit(d, KIDS, (m) => `/Kids[${[...m[1].matchAll(REF)].filter((r) => wanted.has(Number(r[1]))).map((r) => `${r[1]} ${r[2]} R`).join(' ')}]`)
  }

  return { bytes: rewrite(bytes, p, (o) => (o.dict && !o.dict.stream ? o.dict.text : undefined)), joined }
}

/** The file again, each object in its place with `textOf` its new dictionary, and a new cross-reference table. */
function rewrite(bytes: Uint8Array, p: ReturnType<typeof parse>, textOf: (o: ReturnType<typeof parse>['objects'][number]) => string | undefined) {
  const { objects } = p
  const parts: Uint8Array[] = [bytes.subarray(0, objects[0].start)]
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
  const size = Math.max(...offsets.keys()) + 1
  let xref = `xref\r\n0 ${size}\r\n`
  for (let n = 0; n < size; n++) {
    const at = offsets.get(n)
    xref += at ? `${String(at[0]).padStart(10, '0')} ${String(at[1]).padStart(5, '0')} n\r\n` : `0000000000 ${n ? '00000' : '65535'} f\r\n`
  }
  const trailer = p.table.slice(p.trailerAt, p.table.lastIndexOf('startxref')).replace(/\/Prev\s+\d+/, '')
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
 * In a file PDFium saved, add the top field of every widget on the pages to the /AcroForm's
 * /Fields (making the /AcroForm when there is none), merge the /DR each inserted field carries
 * into the form's, and drop the form's /XFA, which doesn't describe the inserted fields. Returns
 * the file unchanged when there's nothing to add or it can't be read.
 */
export function joinFields(bytes: Uint8Array): Uint8Array {
  let p: ReturnType<typeof parse>
  try {
    p = parse(bytes)
  } catch {
    return bytes
  }
  const { dictOf, resolve, listOf, catalog } = p
  if (!catalog) return bytes
  const root = refOf(get(p.trailer, 'Root'))
  const tops = p.topFields(p.pages())
  const formValue = get(catalog, 'AcroForm')
  const formNum = refOf(formValue)
  const form: Text | undefined = formNum ? dictOf(formNum) ?? undefined : formValue?.mask.startsWith('<<') ? formValue : undefined
  if (formNum && !form) return bytes
  const listed = new Set(form ? listOf(get(form, 'Fields')) : [])
  const added = tops.filter((num) => !listed.has(num))
  const carriers = tops.filter((num) => get(dictOf(num)!, CARRY))
  if (!added.length && !carriers.length) return bytes

  /** The dictionaries that change, by object number. Each keeps its number, so the strings of an
   *  encrypted file stay readable. */
  const updates = new Map<number, Text>()
  const copy = (t: Text): Text => ({ text: t.text, mask: t.mask })
  const newForm = copy(form ?? { text: '<<>>', mask: '<<>>' })
  if (added.length) {
    const fields = [...listed, ...added].map((n) => `${n} 0 R`).join(' ')
    put(newForm, 'Fields', { text: `[${fields}]`, mask: `[${fields}]` })
    drop(newForm, 'XFA')
  }

  // Merge each carried /DR into the form's, without replacing a resource the form already has.
  for (const num of carriers) {
    const field = copy(dictOf(num)!)
    const carried = resolve(get(field, CARRY))
    drop(field, CARRY)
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
