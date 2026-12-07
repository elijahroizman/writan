// Reading a TIFF's pixels with UTIF.js (MIT): uncompressed, LZW, Deflate, PackBits, JPEG and the
// CCITT fax codings scans use. Used on the main thread for small TIFFs and in the media worker for
// big ones (see tiff.ts). UTIF.js is a chunk of its own, loaded the first time a TIFF needs it.

/// <reference path="./utif.d.ts" />

type Utif = typeof import('utif').default
type LzwTables = [Uint32Array, Uint16Array, Uint8Array]
type StripImage = { width: number; height: number; t258?: number[]; t277?: number[]; t278?: number[]; t322?: number[] }
type Decompress = (img: StripImage, ifds: unknown, data: Uint8Array, off: number, len: number, cmpr: number, tgt: Uint8Array, toff: number, fo: number) => void
type UtifDecode = {
  _decodeLZW: (data: Uint8Array, off: number, tgt: Uint8Array, toff: number) => void
  _decompress: Decompress
  _lzwTab: LzwTables | null
}

/** UTIF.js's `UTIF.decode._copyData`. */
function copyData(src: Uint8Array, so: number, dst: Uint8Array, to: number, l: number) {
  for (let i = 0; i < l; i += 4) {
    dst[to + i] = src[so + i]
    dst[to + i + 1] = src[so + i + 1]
    dst[to + i + 2] = src[so + i + 2]
    dst[to + i + 3] = src[so + i + 3]
  }
}

/**
 * UTIF.js's LZW decoder with one change: it also stops at `end` (the strip's end, or the file's),
 * and at `outEnd`, when the strip's rows are full.
 * UTIF.js's own reads until an end-of-information code, so a strip without one (a TIFF cut short in
 * a download) runs into the strips after it and on forever. A valid strip ends with that code
 * inside it, so its pixels are the same. Otherwise UTIF.js 3.1.0's `UTIF.decode._decodeLZW`.
 */
function boundedLzw(decoder: UtifDecode) {
  return (data: Uint8Array, off: number, tgt: Uint8Array, toff: number, end: number, outEnd: number) => {
    if (decoder._lzwTab == null) {
      const tb = new Uint32Array(0xffff)
      const tn = new Uint16Array(0xffff)
      const chr = new Uint8Array(2e6)
      for (let i = 0; i < 256; i++) {
        chr[i << 2] = i
        tb[i] = i << 2
        tn[i] = 1
      }
      decoder._lzwTab = [tb, tn, chr]
    }
    const copy = copyData
    const [tab, tln, chr] = decoder._lzwTab
    const endBits = Math.min(end, data.length) * 8
    let totl = 258
    let chrl = 258 << 2
    let bits = 9
    let boff = off * 8
    let OldCode = 0
    let v = 0
    let Code = 0
    // Also stops once the strip's own rows are full: a crafted strip can expand thousands of times over.
    const endOut = Math.min(outEnd, tgt.length)
    while (boff < endBits && toff < endOut) {
      v = (data[boff >>> 3] << 16) | (data[(boff + 8) >>> 3] << 8) | data[(boff + 16) >>> 3]
      Code = (v >> (24 - (boff & 7) - bits)) & ((1 << bits) - 1)
      boff += bits
      if (Code === 257) break
      if (Code === 256) {
        bits = 9
        totl = 258
        chrl = 258 << 2
        v = (data[boff >>> 3] << 16) | (data[(boff + 8) >>> 3] << 8) | data[(boff + 16) >>> 3]
        Code = (v >> (24 - (boff & 7) - bits)) & ((1 << bits) - 1)
        boff += bits
        if (Code === 257) break
        tgt[toff] = Code
        toff++
      } else if (Code < totl) {
        const cd = tab[Code]
        const cl = tln[Code]
        copy(chr, cd, tgt, toff, cl)
        toff += cl
        if (OldCode >= totl) {
          tab[totl] = chrl
          // UTIF.js writes `cd[0]` here, and cd is a number, so that's 0.
          chr[tab[totl]] = 0
          tln[totl] = 1
          chrl = (chrl + 1 + 3) & ~0x03
          totl++
        } else {
          tab[totl] = chrl
          const nit = tab[OldCode]
          let nil = tln[OldCode]
          copy(chr, nit, chr, chrl, nil)
          chr[chrl + nil] = chr[cd]
          nil++
          tln[totl] = nil
          totl++
          chrl = (chrl + nil + 3) & ~0x03
        }
        if (totl + 1 === 1 << bits) bits++
      } else {
        if (OldCode >= totl) {
          tab[totl] = chrl
          tln[totl] = 0
          totl++
        } else {
          tab[totl] = chrl
          const nit = tab[OldCode]
          let nil = tln[OldCode]
          copy(chr, nit, chr, chrl, nil)
          chr[chrl + nil] = chr[chrl]
          nil++
          tln[totl] = nil
          totl++
          copy(chr, chrl, tgt, toff, nil)
          toff += nil
          chrl = (chrl + nil + 3) & ~0x03
        }
        if (totl + 1 === 1 << bits) bits++
      }
      OldCode = Code
    }
  }
}

let utif: Promise<Utif> | null = null

/** UTIF.js, with its LZW decoder bounded by the strip's end. */
export function loadUtif(): Promise<Utif> {
  utif ??= import('utif').then(({ default: UTIF }) => {
    const decoder = (UTIF as unknown as { decode: UtifDecode }).decode
    const lzw = boundedLzw(decoder)
    const decompress = decoder._decompress
    // UTIF.js's _decompress gives _decodeLZW no length, so the strip's end is passed beside it.
    // Decoding is synchronous, so no other strip can start in between.
    let stripEnd = Infinity
    let stripOut = Infinity
    decoder._decodeLZW = (data, off, tgt, toff) => lzw(data, off, tgt, toff, stripEnd, stripOut)
    decoder._decompress = (img, ifds, data, off, len, cmpr, tgt, toff, fo) => {
      stripEnd = off + len
      // A strip's output is its rows: RowsPerStrip lines of the picture's width, as UTIF.js lays
      // them out. A tile goes into a buffer of its own size, which bounds it already.
      if (!img.t322) {
        const bits = Math.min(32, img.t258?.[0] ?? 1) * (img.t277?.[0] ?? 1)
        const rows = Math.min(img.t278?.[0] ?? img.height, img.height)
        stripOut = toff + rows * Math.ceil((bits * img.width) / 8)
      }
      try {
        decompress(img, ifds, data, off, len, cmpr, tgt, toff, fo)
      } finally {
        stripEnd = Infinity
        stripOut = Infinity
      }
    }
    return UTIF
  })
  return utif
}

/** The first page of a TIFF, as RGBA pixels. `buffer` must hold only the TIFF. */
export async function decodeTiffPixels(buffer: ArrayBuffer): Promise<{ data: Uint8ClampedArray<ArrayBuffer>; width: number; height: number }> {
  const UTIF = await loadUtif()
  const pages = UTIF.decode(buffer)
  for (const page of pages) {
    UTIF.decodeImage(buffer, page, pages)
    // A page without a size is a thumbnail's or EXIF data's directory, not a picture.
    if (!page.width || !page.height) continue
    const rgba = UTIF.toRGBA8(page)
    return { data: new Uint8ClampedArray(rgba.buffer as ArrayBuffer, rgba.byteOffset, page.width * page.height * 4), width: page.width, height: page.height }
  }
  throw new Error('This TIFF file has no picture in it.')
}

/** More directories than this is a damaged file, not a document with that many pages. */
const MAX_DIRECTORIES = 65_536

/** The tags tiff.ts checks: width, height, compression, tile width and tile height. */
const TAGS = [256, 257, 259, 322, 323]

/** A directory entry's values (SHORT or LONG), held in the entry or where it points. Null when they don't fit. */
function entryValues(bytes: Uint8Array, view: DataView, le: boolean, entry: number): number[] | null {
  const type = view.getUint16(entry + 2, le)
  const count = view.getUint32(entry + 4, le)
  const size = type === 3 ? 2 : type === 4 ? 4 : 0
  if (!size || count > 1 << 20) return null
  const at = count * size <= 4 ? entry + 8 : view.getUint32(entry + 8, le)
  if (at + count * size > bytes.length) return null
  const out = new Array<number>(count)
  for (let i = 0; i < count; i++) out[i] = size === 2 ? view.getUint16(at + i * 2, le) : view.getUint32(at + i * 4, le)
  return out
}

/** Bytes per value of each TIFF field type, by type number. */
const TYPE_SIZES = [0, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8, 4, 8, 4]
/** Width, height, compression, photometric, samples, rows per strip, planar config, tile size. */
const SINGLE_TAGS = new Set([256, 257, 259, 262, 277, 278, 284, 322, 323])
/** Tags UTIF.js follows to more directories: SubIFDs, EXIF, GPS, maker notes and DNG private data. */
const NESTED_TAGS = new Set([330, 34665, 34853, 37500, 50740])

/**
 * Whether UTIF.js's work on this TIFF is bounded by the picture itself, so it's safe to run on the
 * main thread. It has one directory and nothing nested; its tags are in order and their values
 * lie inside the file (UTIF.js allocates what a tag's count says); it's a plain grayscale, RGB or
 * palette picture; every strip lies inside the file; RowsPerStrip is no more
 * than the height (UTIF.js loops over it for predictors and 16-bit byte swaps); there are as many
 * strips as the rows need and they add up to no more than the file; all tags' values together fit
 * in the file; and there are 1 to 4 samples of at most 8 bits each.
 */
export function tiffInlineSafe(bytes: Uint8Array): boolean {
  const head = header(bytes)
  if (!head) return false
  const { view, le } = head
  const ifd = view.getUint32(4, le)
  if (ifd + 2 > bytes.length) return false
  const count = view.getUint16(ifd, le)
  if (ifd + 2 + count * 12 + 4 > bytes.length || view.getUint32(ifd + 2 + count * 12, le) !== 0) return false
  // First every entry, before any values are read: tags in ascending order (as the TIFF spec says,
  // so none repeats), each tag's values inside the file, and all of them together no more bytes than
  // the file, as UTIF.js reads every tag's values into an array of its own.
  let valueBytes = 0
  let lastTag = -1
  for (let i = 0; i < count; i++) {
    const entry = ifd + 2 + i * 12
    const tag = view.getUint16(entry, le)
    const size = TYPE_SIZES[view.getUint16(entry + 2, le)] ?? 0
    const values = view.getUint32(entry + 4, le)
    const bytesOf = size * values
    if (tag <= lastTag || !size || NESTED_TAGS.has(tag) || bytesOf > bytes.length || (bytesOf > 4 && view.getUint32(entry + 8, le) + bytesOf > bytes.length)) return false
    // Fields UTIF.js reads as one number must hold one.
    if (SINGLE_TAGS.has(tag) && values !== 1) return false
    lastTag = tag
    valueBytes += bytesOf
  }
  if (valueBytes > bytes.length) return false
  let offsets: number[] | null = null
  let lengths: number[] | null = null
  let height = 0
  let rowsPerStrip: number[] | null = null
  let bits: number[] | null = [1]
  let samples = 1
  let photometric = -1
  let planar = 1
  for (let i = 0; i < count; i++) {
    const entry = ifd + 2 + i * 12
    const tag = view.getUint16(entry, le)
    if (tag === 273) offsets = entryValues(bytes, view, le, entry)
    else if (tag === 279) lengths = entryValues(bytes, view, le, entry)
    else if (tag === 257) height = entryValues(bytes, view, le, entry)?.[0] ?? 0
    else if (tag === 278) rowsPerStrip = entryValues(bytes, view, le, entry) ?? [Infinity]
    else if (tag === 258) bits = entryValues(bytes, view, le, entry)
    else if (tag === 277) samples = entryValues(bytes, view, le, entry)?.[0] ?? 0
    else if (tag === 262) photometric = entryValues(bytes, view, le, entry)?.[0] ?? -1
    else if (tag === 284) planar = entryValues(bytes, view, le, entry)?.[0] ?? 0
  }
  // Only plain pictures: white- or black-is-zero, RGB or palette, with samples side by side. UTIF.js
  // lays out others (CFA, YCbCr, separate planes) from other fields.
  if (!(photometric >= 0 && photometric <= 3) || planar !== 1) return false
  if (!offsets || !lengths || offsets.length !== lengths.length || !offsets.length) return false
  const rows = rowsPerStrip ? rowsPerStrip[0] : height
  if (!(rows >= 1 && rows <= height)) return false
  // UTIF.js sizes its predictor loop by SamplesPerPixel, and copies every strip listed.
  if (!(samples >= 1 && samples <= 4) || !bits?.length || (bits.length !== 1 && bits.length !== samples) || bits.some((b) => b > 8)) return false
  if (offsets.length !== Math.ceil(height / rows)) return false
  let total = 0
  for (let i = 0; i < offsets.length; i++) {
    if (offsets[i] + lengths[i] > bytes.length) return false
    total += lengths[i]
  }
  return total <= bytes.length
}

/** The TAGS a directory has, when it fits in the file. Null when it doesn't. */
function readDirectory(bytes: Uint8Array, view: DataView, le: boolean, ifd: number): Map<number, number> | null {
  if (ifd + 2 > bytes.length) return null
  const count = view.getUint16(ifd, le)
  if (ifd + 2 + count * 12 + 4 > bytes.length) return null
  const values = new Map<number, number>()
  for (let i = 0; i < count; i++) {
    const entry = ifd + 2 + i * 12
    const tag = view.getUint16(entry, le)
    if (!TAGS.includes(tag)) continue
    // One SHORT (3) or LONG (4), held in the entry itself. Anything else counts as 0: not a size.
    const type = view.getUint16(entry + 2, le)
    const one = view.getUint32(entry + 4, le) === 1
    values.set(tag, !one ? 0 : type === 3 ? view.getUint16(entry + 8, le) : type === 4 ? view.getUint32(entry + 8, le) : 0)
  }
  return values
}

/** The byte order, from "II" or "MM" exactly, as UTIF.js reads it. */
function header(bytes: Uint8Array): { view: DataView; le: boolean } | null {
  if (bytes.length < 8 || bytes[0] !== bytes[1]) return null
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const le = bytes[0] === 0x49 ? true : bytes[0] === 0x4d ? false : null
  return le === null || view.getUint16(2, le) !== 42 ? null : { view, le }
}

/**
 * Whether UTIF.js would run forever or fill memory on this TIFF: its chain of directories loops or
 * points past the end, or a directory has tiles with no size. UTIF.js trusts both, in a worker as
 * on the main thread.
 */
export function tiffDamaged(bytes: Uint8Array): boolean {
  const head = header(bytes)
  if (!head) return true
  const seen = new Set<number>()
  // Directories that don't overlap hold no more entries than the file has room for, so more means
  // damage, and the walk stays in proportion to the file.
  let entries = 0
  let ifd = head.view.getUint32(4, head.le)
  while (ifd !== 0) {
    if (seen.has(ifd) || seen.size >= MAX_DIRECTORIES) return true
    seen.add(ifd)
    if (ifd + 2 > bytes.length) return true
    entries += head.view.getUint16(ifd, head.le)
    if (entries * 12 > bytes.length) return true
    const tags = readDirectory(bytes, head.view, head.le, ifd)
    if (!tags) return true
    if ((tags.has(322) || tags.has(323)) && !((tags.get(322) ?? 0) > 0 && (tags.get(323) ?? 0) > 0)) return true
    ifd = head.view.getUint32(ifd + 2 + head.view.getUint16(ifd, head.le) * 12, head.le)
  }
  return false
}

/**
 * What the first directory says, without decoding anything: the size, whether it's in tiles, and
 * the compression (1, none, when it doesn't say). Null when it has no size (a thumbnail's
 * directory, say) or can't be read.
 */
export function tiffSize(bytes: Uint8Array): { width: number; height: number; tiled: boolean; compression: number } | null {
  const head = header(bytes)
  if (!head) return null
  const tags = readDirectory(bytes, head.view, head.le, head.view.getUint32(4, head.le))
  const width = tags?.get(256) ?? 0
  const height = tags?.get(257) ?? 0
  if (!tags || !(width > 0 && height > 0)) return null
  return { width, height, tiled: tags.has(322) || tags.has(323), compression: tags.get(259) ?? 1 }
}
