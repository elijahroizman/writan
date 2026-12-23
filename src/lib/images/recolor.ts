// Pictures in the colors a slide shows them in: gray, black and white, two colors, lighter or with more
// contrast (`a:grayscl`, `a:biLevel`, `a:duotone`, `a:lum`). The engine asks for one by an id with what's
// done to it, in order (`recoloring` in crates/office-slides/src/view/blip.rs, `pictureOf` in
// src/engine/media.ts).
//
// The arithmetic is PowerPoint's as https://github.com/yukiyokotani/office-open-xml-viewer measured it in
// its PDFs, on the colors as stored: how light a pixel is, by Rec. 709's weights and rounded down for
// gray, and brightness half before contrast and half after. Two colors weren't measured.

/** The most pixels one has. A bigger picture is made smaller first, as it all has to be in memory. */
export const MAX_PIXELS = 1 << 22

/** How many pixels are changed at a time. */
const AT_ONCE = 1 << 20

type Ctx = CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D

/** Recolors pixels in place, each four bytes, as `how` says. */
export function recolorPixels(px: Uint8ClampedArray, how: string) {
  for (const step of how.split(';')) {
    const [kind, ...values] = step.split(',')
    if (kind === 'lum') {
      const [bright, contrast] = values.map((v) => Number(v) / 100)
      const k = contrast <= 0 ? 1 + contrast : 1 / Math.max(1e-6, 1 - contrast)
      const to = Uint8ClampedArray.from({ length: 256 }, (_, v) => 255 * (k * (v / 255 + bright / 2 - 0.5) + 0.5 + bright / 2))
      for (let i = 0; i < px.length; i += 4) for (let c = i; c < i + 3; c++) px[c] = to[px[c]]
      continue
    }
    if (kind !== 'gray' && kind !== 'bi' && kind !== 'duo') continue
    // What each level of light becomes, in 40ths of a level: fine enough for black and white, and quicker
    // than working it out for each pixel.
    const levels = new Uint8ClampedArray(3 * (255 * FINE + 1))
    const [dark, bright] = kind === 'duo' ? values.map((v) => parseInt(v, 16)) : [0, 0xffffff]
    for (let c = 0; c < 3; c++) {
      const [from, to] = [(dark >> (16 - 8 * c)) & 255, (bright >> (16 - 8 * c)) & 255]
      for (let at = 0; at <= 255 * FINE; at++) {
        const level = at / FINE
        levels[at * 3 + c] = kind === 'gray' ? Math.floor(level) : kind === 'bi' ? (level >= Number(values[0]) * 2.55 - 1e-6 ? 255 : 0) : from + ((to - from) * level) / 255
      }
    }
    for (let i = 0; i < px.length; i += 4) {
      const at = 3 * Math.floor((2126 * px[i] + 7152 * px[i + 1] + 722 * px[i + 2]) / (10000 / FINE))
      px[i] = levels[at]
      px[i + 1] = levels[at + 1]
      px[i + 2] = levels[at + 2]
    }
  }
}

/** How many steps of light there are to one of a pixel's levels. */
const FINE = 40

/** How big a picture is recolored at. */
export function recoloredSize(width: number, height: number): { width: number; height: number } {
  const k = Math.min(1, Math.sqrt(MAX_PIXELS / (width * height)))
  return { width: Math.max(1, Math.round(width * k)), height: Math.max(1, Math.round(height * k)) }
}

/** Recolors what's on a canvas, some rows at a time. */
export function recolorCanvas(ctx: Ctx, width: number, height: number, how: string) {
  const rows = Math.max(1, Math.floor(AT_ONCE / width))
  for (let y = 0; y < height; y += rows) {
    const part = ctx.getImageData(0, y, width, Math.min(rows, height - y))
    recolorPixels(part.data, how)
    ctx.putImageData(part, 0, y)
  }
}

/**
 * An opaque canvas's pixels as a PDF takes them without unpacking them (WDF1 in crates/office-pdf/src/image_pdf.rs):
 * a size, how many channels there are (one for gray), and those compressed. Nothing for one with clear parts.
 */
export async function deflatedPixels(ctx: Ctx, width: number, height: number): Promise<Uint8Array | undefined> {
  if (typeof CompressionStream === 'undefined') return undefined
  const rows = Math.max(1, Math.floor(AT_ONCE / width))
  const bands = Array.from({ length: Math.ceil(height / rows) }, (_, i) => () => ctx.getImageData(0, i * rows, width, Math.min(rows, height - i * rows)).data)
  let gray = true
  for (const band of bands) {
    const px = band()
    for (let i = 0; i < px.length; i += 4) {
      if (px[i + 3] !== 255) return undefined
      if (gray && (px[i] !== px[i + 1] || px[i] !== px[i + 2])) gray = false
    }
  }
  const channels = gray ? 1 : 3
  const stream = new CompressionStream('deflate')
  const writer = stream.writable.getWriter()
  const packed = new Response(stream.readable).arrayBuffer()
  for (const band of bands) {
    const px = band()
    const out = new Uint8Array((px.length / 4) * channels)
    for (let i = 0, o = 0; i < px.length; i += 4) for (let c = 0; c < channels; c++) out[o++] = px[i + c]
    await writer.write(out)
  }
  await writer.close()
  const data = new Uint8Array(await packed)
  const strip = new Uint8Array(13 + data.length)
  strip.set([0x57, 0x44, 0x46, 0x31])
  const header = new DataView(strip.buffer)
  header.setUint32(4, width, true)
  header.setUint32(8, height, true)
  strip[12] = channels
  strip.set(data, 13)
  return strip
}
