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
