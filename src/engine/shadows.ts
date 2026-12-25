// Small pictures of boxes' shadows, for WebKit. Without a graphics card it's slow at CSS shadows and
// blurs, and at SVG ones, but quick at pictures. `cast` in crates/office-engine/src/html.rs asks for one by
// what it looks like, as it asks for a document's pictures, and MediaCache (paint.ts) keeps them alike.
// An exported PDF's are worked out here too.

import { blurAlpha } from './blur'

export const isShadow = (id: string) => id.startsWith('shadow:')

/** The most pixels one has. A bigger one is drawn as SVG. */
const MAX_PIXELS = 1 << 16

/**
 * Makes `shadow:color,alpha,w,h,inset,rx,ry,blur`: a picture `w` by `h` of a box `inset` from its edges, with
 * corners rounded by `rx` and `ry`, blurred by that deviation. Null for one that's too big.
 */
export function shadowPicture(id: string): { bytes: Uint8Array<ArrayBuffer>; type: string } | null {
  const [color, ...numbers] = id.slice('shadow:'.length).split(',')
  const [alpha, w, h, inset, rx, ry, blur] = numbers.map(Number)
  // Fewer pixels than the page's do for something blurred.
  const scale = Math.min(1.5, 1.2 / blur)
  if (!/^[0-9a-f]{6}$/i.test(color) || !(w * scale * h * scale <= MAX_PIXELS)) return null
  const made = boxCoverage(w, h, [inset, rx, ry], blur, scale)
  return { bytes: png(made.alpha, made.width, made.height, parseInt(color, 16), alpha), type: 'image/png' }
}

/**
 * How solid the blurred shadow of a box is, row by row, in a picture `w` by `h` at `scale`. The box is
 * `inset` from its edges, with corners rounded by `rx` and `ry`.
 */
export function boxCoverage(w: number, h: number, [inset, rx, ry]: [number, number, number], blur: number, scale: number): { alpha: Uint8Array<ArrayBuffer>; width: number; height: number } {
  const [width, height] = [Math.max(1, Math.ceil(w * scale)), Math.max(1, Math.ceil(h * scale))]
  const [sx, sy] = [width / w, height / h]
  const deviation = blur * scale
  // Between the corners each pixel is like the one before, so only a box with none of that is worked
  // out, and it's pulled apart. Browsers copy many times faster than they run a page's code at first.
  const [cx, cy] = [(inset + rx) * sx, (inset + ry) * sy].map((v) => Math.ceil(v + 3 * deviation) + 4)
  const [cw, ch] = [Math.min(width, 2 * cx + 1), Math.min(height, 2 * cy + 1)]
  const small = blurredBox(cw, ch, [inset * sx, inset * sy, rx * sx, ry * sy], deviation)
  if (cw === width && ch === height) return { alpha: small, width, height }
  const alpha = new Uint8Array(width * height)
  const stretch = (from: number, to: number) => {
    if (cw === width) return alpha.set(small.subarray(from * cw, (from + 1) * cw), to * width)
    alpha.set(small.subarray(from * cw, from * cw + cx), to * width)
    alpha.fill(small[from * cw + cx], to * width + cx, (to + 1) * width - cx)
    alpha.set(small.subarray((from + 1) * cw - cx, (from + 1) * cw), (to + 1) * width - cx)
  }
  const more = height - ch
  for (let y = 0; y < ch; y++) stretch(y, more && y > cy ? y + more : y)
  for (let y = cy + 1; y <= cy + more; y++) alpha.copyWithin(y * width, cy * width, (cy + 1) * width)
  return { alpha, width, height }
}

function blurredBox(width: number, height: number, [ix, iy, rx, ry]: number[], deviation: number): Uint8Array<ArrayBuffer> {
  const [left, top, right, bottom] = [ix, iy, width - ix, height - iy]
  const px = new Uint8ClampedArray(width * 4)
  const row = (y: number) => {
    // How far a corner cuts into this row, and how much of the row the box covers.
    const from = Math.min(y + 0.5 - top, bottom - y - 0.5)
    const up = ry > 0 ? Math.max(0, 1 - from / ry) : 0
    const cut = up < 1 ? rx * (1 - Math.sqrt(1 - up * up)) : rx
    const covered = Math.min(1, Math.max(0, Math.min(y + 1, bottom) - Math.max(y, top)))
    for (let x = 0; x < width; x++) px[x * 4 + 3] = 255 * covered * Math.min(1, Math.max(0, Math.min(x + 1, right - cut) - Math.max(x, left + cut)))
    return px
  }
  return blurAlpha(row, width, height, deviation, 1)
}

/** A PNG in one color, `alpha` as solid as `coverage` says. It's made here because a canvas makes them only later. */
export function png(coverage: Uint8Array, width: number, height: number, color: number, alpha: number): Uint8Array<ArrayBuffer> {
  const rows = new Uint8Array((width + 1) * height)
  for (let y = 0; y < height; y++) rows.set(coverage.subarray(y * width, (y + 1) * width), y * (width + 1) + 1)
  const header = new Uint8Array(13)
  const view = new DataView(header.buffer)
  view.setUint32(0, width)
  view.setUint32(4, height)
  // Eight bits a pixel, each a number in the palette: how solid it is.
  header.set([8, 3], 8)
  const palette = Uint8Array.from({ length: 768 }, (_, i) => (color >> (16 - (i % 3) * 8)) & 255)
  const clear = Uint8Array.from({ length: 256 }, (_, i) => Math.round(i * alpha))
  const parts = [Uint8Array.of(137, 80, 78, 71, 13, 10, 26, 10), chunk('IHDR', header), chunk('PLTE', palette), chunk('tRNS', clear), chunk('IDAT', stored(rows)), chunk('IEND', new Uint8Array(0))]
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0))
  let at = 0
  for (const part of parts) {
    out.set(part, at)
    at += part.length
  }
  return out
}

function chunk(name: string, data: Uint8Array): Uint8Array {
  const out = new Uint8Array(data.length + 12)
  const view = new DataView(out.buffer)
  view.setUint32(0, data.length)
  for (let i = 0; i < 4; i++) out[4 + i] = name.charCodeAt(i)
  out.set(data, 8)
  view.setUint32(data.length + 8, crc(out.subarray(4, data.length + 8)))
  return out
}

/** The bytes as a zlib stream that isn't compressed, in blocks of at most 65535. */
function stored(data: Uint8Array): Uint8Array {
  const MOST = 65535
  const blocks = Math.max(1, Math.ceil(data.length / MOST))
  const out = new Uint8Array(data.length + blocks * 5 + 6)
  const view = new DataView(out.buffer)
  out.set([0x78, 0x01])
  let at = 2
  for (let i = 0; i < blocks; i++) {
    const block = data.subarray(i * MOST, (i + 1) * MOST)
    out[at] = i === blocks - 1 ? 1 : 0
    view.setUint16(at + 1, block.length, true)
    view.setUint16(at + 3, ~block.length & 0xffff, true)
    out.set(block, at + 5)
    at += 5 + block.length
  }
  let [a, b] = [1, 0]
  for (const v of data) {
    a = (a + v) % 65521
    b = (b + a) % 65521
  }
  view.setUint32(at, b * 65536 + a)
  return out
}

let table: Uint32Array | undefined

function crc(data: Uint8Array): number {
  table ??= Uint32Array.from({ length: 256 }, (_, n) => {
    for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1
    return n
  })
  let c = 0xffffffff
  for (const v of data) c = table[(c ^ v) & 255] ^ (c >>> 8)
  return ~c >>> 0
}
