// PDFium's page import (FPDF_ImportPagesByIndex) copies everything a page points to except the
// /Parent of a form field or popup: the copy keeps pointing into the source document. Once the
// source closes, saving reads freed memory and fails ("Out of bounds memory access"); while it is
// open, the saved fields point at objects that aren't in the file. So before importing, the
// source's /Parent links are renamed to ALIAS, which the import does follow, and afterwards the
// worker turns them back into /Parent (worker.ts, restoreParents).

/** The key a field's /Parent travels under during an import. */
export const ALIAS = 'WritanParent'

const PAGE_NODE = /\/Type\s*\/Pages?(?![^\s/<>[\](){}%])/
const PARENT_REF = /\/Parent(\s*)(\d+)(\s+\d+\s+R)/g
const KIDS = /\/Kids\s*\[([^\]]*)\]/g
const REF = /(\d+)\s+(\d+)\s+R/g
const SPACE = new Set([0x00, 0x09, 0x0a, 0x0c, 0x0d, 0x20])

const latin1 = (bytes: Uint8Array) => {
  let s = ''
  for (let i = 0; i < bytes.length; i += 8192) s += String.fromCharCode(...bytes.subarray(i, i + 8192))
  return s
}
const ascii = (s: string) => Uint8Array.from(s, (c) => c.charCodeAt(0))
const startsWith = (bytes: Uint8Array, at: number, word: string) => [...word].every((c, i) => bytes[at + i] === c.charCodeAt(0))

/** An object's dictionary: its text, and the same with strings and comments blanked out, so keys
 *  are found by pattern without matching what a field's value says. */
interface Dict {
  start: number
  end: number
  text: string
  mask: string
  stream: boolean
}

/** The dictionary that opens the object at `from` (before `to`), or null when it isn't one. */
function readDict(bytes: Uint8Array, from: number, to: number): Dict | null {
  let i = from
  while (i < to && !startsWith(bytes, i, 'obj')) i++
  i += 3
  while (i < to && SPACE.has(bytes[i])) i++
  if (!startsWith(bytes, i, '<<')) return null
  const start = i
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
    } else if (c === 0x3c || c === 0x25) {
      // A hex string up to '>', or a comment to the end of the line.
      const begin = i
      while (i < to && !(c === 0x3c ? bytes[i] === 0x3e : bytes[i] === 0x0a || bytes[i] === 0x0d)) i++
      if (c === 0x3c) i++
      mask += ' '.repeat(i - begin)
    } else {
      mask += String.fromCharCode(c)
      i++
    }
  }
  if (depth !== 0 || mask.length !== i - start) return null
  const end = i
  while (i < to && SPACE.has(bytes[i])) i++
  return { start, end, text: latin1(bytes.subarray(start, end)), mask, stream: startsWith(bytes, i, 'stream') }
}

/** Replace what `re` (global) finds in the dictionary, outside its strings. */
function edit(d: Dict, re: RegExp, fn: (m: RegExpMatchArray) => string) {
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

/**
 * In a file PDFium saved (whole objects and one classic cross-reference table), rename every
 * /Parent link outside the page tree to ALIAS, and mark each parent that has no /Type as an
 * annotation, so the worker can reach it through the annotation API. With `pages` (the object
 * numbers of the pages being copied), a parent field keeps only the kids on those pages, so the
 * copy doesn't bring the rest of the form along. Returns null when there is nothing to rename, and
 * throws when the file isn't laid out that way, since copying its pages would break their fields.
 */
export function relinkParents(bytes: Uint8Array, pages?: ReadonlySet<number>): Uint8Array | null {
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

  const byNum = new Map(objects.map((o) => [o.num, o]))
  /** An object's dictionary, unless it belongs to a stream (fields and popups never do). */
  const dictOf = (num: number) => {
    const o = byNum.get(num)
    if (!o) return null
    if (o.dict === undefined) o.dict = readDict(bytes, o.start, o.end)
    return o.dict?.stream ? null : o.dict
  }
  const refs = (text: string) => [...text.matchAll(REF)].map((m) => Number(m[1]))

  // The annotations on the pages being copied, and the fields above them.
  const wanted = pages ? new Set<number>() : undefined
  if (pages && wanted) {
    for (const num of pages) {
      const annots = /\/Annots\s*(\[[^\]]*\]|\d+\s+\d+\s+R)/.exec(dictOf(num)?.mask ?? '')?.[1] ?? ''
      // An /Annots kept as an object of its own is an array of references, with no strings.
      const own = annots.startsWith('[') ? undefined : byNum.get(refs(annots)[0])
      for (const ref of refs(own ? latin1(bytes.subarray(own.start, own.end)) : annots)) wanted.add(ref)
    }
    // A Set visits what's added while it's iterated, so this climbs to the top fields.
    for (const num of wanted) for (const m of (dictOf(num)?.mask ?? '').matchAll(PARENT_REF)) wanted.add(Number(m[2]))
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
  if (!parents.size) return null
  for (const num of parents) {
    const d = dictOf(num)
    if (!d) continue
    if (!/\/Type[\s/]/.test(d.mask)) edit(d, /^<</g, () => '<</Type/Annot')
    if (wanted) edit(d, KIDS, (m) => `/Kids[${[...m[1].matchAll(REF)].filter((r) => wanted.has(Number(r[1]))).map((r) => `${r[1]} ${r[2]} R`).join(' ')}]`)
  }

  // Write the objects back in their order, with a new cross-reference table.
  const parts: Uint8Array[] = [bytes.subarray(0, objects[0].start)]
  let length = parts[0].length
  const offsets = new Map<number, [number, number]>()
  for (const o of objects) {
    offsets.set(o.num, [length, o.gen])
    const d = o.dict && !o.dict.stream ? o.dict : null
    for (const part of d ? [bytes.subarray(o.start, d.start), ascii(d.text), bytes.subarray(d.end, o.end)] : [bytes.subarray(o.start, o.end)]) {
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
  const trailer = table.slice(trailerAt, table.lastIndexOf('startxref')).replace(/\/Prev\s+\d+/, '')
  parts.push(ascii(`${xref}${trailer}startxref\r\n${length}\r\n%%EOF\r\n`))
  const out = new Uint8Array(length + parts.at(-1)!.length)
  let at = 0
  for (const p of parts) {
    out.set(p, at)
    at += p.length
  }
  return out
}
