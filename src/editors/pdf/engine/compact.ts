// PDFium saves every object it has in memory, including deleted pages and replaced drawings that
// nothing refers to any more, and it stores a picture again for each stamp that shows it. compact
// takes both out of a file PDFium just wrote (whole objects and one classic cross-reference
// table). It moves the objects down within the same buffer, so it doesn't need a second copy.

import { entries, get, scanDict } from './relink.ts'

interface File {
  /** Where each object starts, by number; 0 for one that isn't in the file. */
  starts: Uint32Array
  /** The object numbers, in file order. */
  order: number[]
  /** 1 for each object the trailer leads to. */
  live: Uint8Array
  /** The live streams that may be pictures: they have the name /Image in them. */
  images: { num: number; dict: number; data: number; end: number }[]
  /** Where the first /ByteRange value of each signature starts. */
  ranges: number[]
  xrefAt: number
  trailer: Uint8Array
  /** Where the trailer's /Size is written in it. */
  size: [number, number]
  encrypted: boolean
}

const latin1 = (b: Uint8Array) => {
  let s = ''
  for (const c of b) s += String.fromCharCode(c)
  return s
}
const ascii = (s: string) => Uint8Array.from(s, (c) => c.charCodeAt(0))
const isDigit = (c: number) => c >= 0x30 && c <= 0x39
/** 1 for white space and delimiters, which end a name, number or keyword. */
const BREAK = new Uint8Array(256)
for (const c of '\0\t\n\f\r ()<>[]{}/%') BREAK[c.charCodeAt(0)] = 1
const startsWith = (b: Uint8Array, at: number, s: string) => {
  for (let i = 0; i < s.length; i++) if (b[at + i] !== s.charCodeAt(i)) return false
  return true
}

/**
 * Read an object's value from `i` up to its stream's data or `to`, calling `onRef` with each
 * reference's number and where it's written, and `onName` with where each name is. Returns where
 * the word "stream" is, or 0.
 */
function scan(b: Uint8Array, i: number, to: number, onRef: (num: number, at: number, end: number) => void, onName?: (at: number, end: number) => void): number {
  // The last two numbers read, and where they start.
  let n1 = -1, at1 = 0, n2 = -1, at2 = 0
  while (i < to) {
    const c = b[i]
    if (c === 0x28) {
      for (let depth = 0; i < to; i++) {
        if (b[i] === 0x5c) i++
        else if (b[i] === 0x28) depth++
        else if (b[i] === 0x29 && --depth === 0) break
      }
      i++
      n2 = -1
    } else if (c === 0x3c && b[i + 1] === 0x3c) {
      i += 2
      n2 = -1
    } else if (c === 0x3c) {
      while (i < to && b[i] !== 0x3e) i++
      i++
      n2 = -1
    } else if (c === 0x25) {
      while (i < to && b[i] !== 0x0a && b[i] !== 0x0d) i++
    } else if (c === 0x2f || !BREAK[c]) {
      const at = i++
      let num = isDigit(c) ? c - 0x30 : -1
      for (; i < to && !BREAK[b[i]]; i++) num = num >= 0 && isDigit(b[i]) ? num * 10 + b[i] - 0x30 : -1
      if (num >= 0) {
        n1 = n2
        at1 = at2
        n2 = num
        at2 = at
        continue
      }
      if (c === 0x52 && i === at + 1 && n1 >= 0 && n2 >= 0) onRef(n1, at1, at)
      else if (c === 0x2f) onName?.(at, i)
      else if (c === 0x73 && startsWith(b, at, 'stream')) return at
      n1 = n2 = -1
    } else {
      if (c > 0x20) n2 = -1
      i++
    }
  }
  return 0
}

/** The file's objects and which of them are used, or null when it isn't laid out as PDFium does. */
function read(b: Uint8Array): File | null {
  const xrefAt = Number(/startxref\s+(\d+)\s+%%EOF\s*$/.exec(latin1(b.subarray(Math.max(0, b.length - 64))))?.[1])
  if (!(xrefAt > 0 && xrefAt < b.length) || !startsWith(b, xrefAt, 'xref')) return null
  let i = xrefAt + 4
  const space = () => {
    while (i < b.length && b[i] <= 0x20) i++
  }
  const int = () => {
    space()
    if (!isDigit(b[i])) return -1
    let n = 0
    while (isDigit(b[i])) n = n * 10 + b[i++] - 0x30
    return n
  }
  const rows: [number, number][] = []
  let size = 0
  for (space(); isDigit(b[i]); space()) {
    const first = int()
    const count = int()
    if (count < 0) return null
    for (let k = 0; k < count; k++) {
      const start = int()
      const gen = int()
      space()
      const type = b[i++]
      if (type === 0x66) continue
      if (type !== 0x6e || gen !== 0 || !(start > 0 && start < xrefAt)) return null
      rows.push([first + k, start])
      size = Math.max(size, first + k + 1)
    }
  }
  if (!startsWith(b, i, 'trailer') || !rows.length || size > 1 << 24) return null
  const trailerAt = i
  rows.sort((x, y) => x[1] - y[1])
  const order = rows.map((e) => e[0])
  const starts = new Uint32Array(size)
  const ends = new Uint32Array(size)
  for (let k = 0; k < rows.length; k++) {
    const [num, start] = rows[k]
    if (starts[num] || !startsWith(b, start, `${num} 0 obj`)) return null
    starts[num] = start
    ends[num] = rows[k + 1]?.[1] ?? xrefAt
  }

  const live = new Uint8Array(size)
  const next: number[] = []
  const images: File['images'] = []
  const ranges: number[] = []
  let picture = false
  let encrypted = false
  let updated = false
  const onRef = (num: number) => {
    if (num < size && starts[num] && !live[num]) {
      live[num] = 1
      next.push(num)
    }
  }
  scan(b, trailerAt + 7, b.length, onRef, (at, end) => {
    if (end - at === 8 && startsWith(b, at, '/Encrypt')) encrypted = true
    if (startsWith(b, at, '/Prev') || startsWith(b, at, '/XRefStm')) updated = true
  })
  if (updated || !next.length) return null
  const onName = (at: number, end: number) => {
    if (end - at === 6 && startsWith(b, at, '/Image')) picture = true
    else if (end - at === 10 && startsWith(b, at, '/ByteRange')) ranges.push(end)
  }
  while (next.length) {
    const num = next.pop()!
    const dict = starts[num] + `${num} 0 obj`.length
    picture = false
    const stream = scan(b, dict, ends[num], onRef, onName)
    if (picture && stream) images.push({ num, dict, data: stream, end: ends[num] })
  }
  const trailer = b.slice(trailerAt)
  let dict = 'trailer'.length
  while (trailer[dict] <= 0x20) dict++
  const d = scanDict(trailer, dict, trailer.length)
  const at = d && entries(d).get('Size')
  if (!at) return null
  return { starts, order, live, images, ranges, xrefAt, trailer, size: [dict + at[1], dict + at[2]], encrypted }
}

/** Whether a signature's /ByteRange still fits around its /Contents, so it may be valid. */
function signed(b: Uint8Array, f: File): boolean {
  return f.ranges.some((at) => {
    const m = /^\s*\[\s*0\s+(\d+)\s+(\d+)\s+(\d+)\s*\]/.exec(latin1(b.subarray(at, at + 80)))
    if (!m) return false
    const [before, after, length] = m.slice(1).map(Number)
    return b[before] === 0x3c && b[after - 1] === 0x3e && after + length <= b.length
  })
}

type Picture = File['images'][number]

const sameData = (b: Uint8Array, x: Picture, y: Picture) => {
  if (x.end - x.data !== y.end - y.data) return false
  for (let i = x.data, j = y.data; i < x.end; i++, j++) if (b[i] !== b[j]) return false
  return true
}

/** A picture's dictionary, with `ref` in place of each reference, and its size. */
function shape(b: Uint8Array, image: Picture, ref: (num: number) => number | string): string {
  let key = ''
  let last = image.dict
  scan(b, image.dict, image.data, (num, at, end) => {
    key += `${latin1(b.subarray(last, at))}${ref(num)} 0 `
    last = end
  })
  return `${key}${latin1(b.subarray(last, image.data))} ${image.end - image.data}`
}

/** Whether a stream's own /Subtype is /Image. Other streams can have the name in them too. */
function isPicture(b: Uint8Array, { dict, data }: Picture): boolean {
  while (b[dict] <= 0x20) dict++
  const d = scanDict(b, dict, data)
  return !!d && get(d, 'Subtype')?.mask === '/Image'
}

/** The pictures that could repeat another one, going by their dictionaries and sizes. */
function candidates(b: Uint8Array, f: File): Picture[] {
  const groups = new Map<string, Picture[]>()
  for (const image of f.images) {
    const key = shape(b, image, () => '')
    const group = groups.get(key)
    if (group) group.push(image)
    else groups.set(key, [image])
  }
  return [...groups.values()].filter((g) => g.length > 1).flat().filter((image) => isPicture(b, image))
}

/** Pictures that repeat another one exactly, by object number, each with the copy that stays, which has a lower number. */
function repeats(b: Uint8Array, f: File): Map<number, number> {
  const to = new Map<number, number>()
  /** The copy that stays. A picture others were matched with can itself turn out to be a repeat. */
  const kept = (num: number) => {
    for (let next = to.get(num); next !== undefined; next = to.get(num)) num = next
    return num
  }
  const images = candidates(b, f)
    .sort((x, y) => x.num - y.num)
    .map((image) => {
      let hash = 0x811c9dc5
      for (let i = image.data; i < image.end; i++) hash = Math.imul(hash ^ b[i], 0x01000193)
      return { image, hash }
    })
  // A picture repeats another only once their masks are known to be the same, so go again.
  for (let found = true; found; ) {
    found = false
    const seen = new Map<string, Picture[]>()
    for (const { image, hash } of images) {
      if (to.has(image.num)) continue
      const key = `${shape(b, image, kept)} ${hash}`
      const same = seen.get(key)
      const first = same?.find((s) => sameData(b, s, image))
      if (first) {
        to.set(image.num, first.num)
        found = true
      } else if (same) same.push(image)
      else seen.set(key, [image])
    }
  }
  for (const num of to.keys()) to.set(num, kept(num))
  return to
}

/**
 * Take the unused objects and repeated pictures out of a file PDFium saved, in place, and return
 * its new length. A file with nothing to take out, one that isn't laid out that way, and one with
 * a signature that may be valid stay as they are. Equal pictures differ once encrypted, so for an
 * encrypted file they're compared in what `plain` makes of it: the same file without its encryption.
 */
export function compact(b: Uint8Array, plain?: (bytes: Uint8Array) => Uint8Array): number {
  const f = read(b)
  if (!f || signed(b, f)) return b.length
  const { starts, order, live } = f
  let to = new Map<number, number>()
  if (!f.encrypted) to = repeats(b, f)
  else if (plain && candidates(b, f).length) {
    const pictures = new Set(f.images.map((i) => i.num))
    try {
      const p = plain(b)
      const q = read(p)
      if (q) for (const [from, num] of repeats(p, q)) if (pictures.has(from) && pictures.has(num)) to.set(from, num)
    } catch {
      // Without the copy, the repeats stay in.
    }
  }
  for (const num of to.keys()) live[num] = 0
  if (order.every((num) => live[num])) return b.length

  const endOf = (k: number) => (k + 1 < order.length ? starts[order[k + 1]] : f.xrefAt)
  // Point references at the copy that stays. Its number is never longer, so it fits.
  if (to.size) {
    const point = (bytes: Uint8Array, from: number, end: number) =>
      scan(bytes, from, end, (num, at, end) => {
        const kept = to.get(num)
        if (kept !== undefined) bytes.set(ascii(`${kept} 0`.padEnd(end - at)), at)
      })
    point(f.trailer, 'trailer'.length, f.trailer.length)
    for (let k = 0; k < order.length; k++) {
      if (live[order[k]]) point(b, starts[order[k]] + `${order[k]} 0 obj`.length, endOf(k))
    }
  }
  let length = starts[order[0]]
  const moved = new Uint32Array(starts.length)
  for (let k = 0; k < order.length; k++) {
    const num = order[k]
    if (!live[num]) continue
    const end = endOf(k)
    b.copyWithin(length, starts[num], end)
    moved[num] = length
    length += end - starts[num]
  }
  // Each part of the table that's left out is at least as long as the heading it takes to skip it.
  const xref = ['xref\r\n']
  for (let n = 0; n < moved.length; ) {
    let end = n
    while (end < moved.length && (end === 0 || moved[end])) end++
    if (end > n) xref.push(`${n} ${end - n}\r\n`)
    for (; n < end; n++) xref.push(n ? `${String(moved[n]).padStart(10, '0')} 00000 n\r\n` : '0000000000 65535 f\r\n')
    while (n < moved.length && !moved[n]) n++
  }
  // The size is one more than the highest number still in the file.
  let size = moved.length
  while (!moved[size - 1]) size--
  const text = latin1(f.trailer)
  const [from, end] = f.size
  const tail = ascii(`${xref.join('')}${text.slice(0, from)}${size}${text.slice(end, text.lastIndexOf('startxref'))}startxref\r\n${length}\r\n%%EOF\r\n`)
  b.set(tail, length)
  return length + tail.length
}
