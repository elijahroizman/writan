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

const light = (px: Uint8ClampedArray, i: number) => 0.2126 * px[i] + 0.7152 * px[i + 1] + 0.0722 * px[i + 2]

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
    let shade: (level: number) => [number, number, number]
    if (kind === 'gray') shade = (v) => [Math.floor(v), Math.floor(v), Math.floor(v)]
    else if (kind === 'bi') shade = (v) => (v >= Number(values[0]) * 2.55 ? [255, 255, 255] : [0, 0, 0])
    else if (kind === 'duo') {
      const [dark, bright] = values.map((v) => [0, 2, 4].map((at) => parseInt(v.slice(at, at + 2), 16)))
      shade = (v) => [0, 1, 2].map((c) => dark[c] + ((bright[c] - dark[c]) * v) / 255) as [number, number, number]
    } else continue
    // Worked out for each quarter level, not for each pixel. Black and white is by the level itself.
    const levels = kind === 'bi' ? null : Uint8ClampedArray.from({ length: 256 * 4 * 3 }, (_, i) => shade(Math.floor(i / 3) / 4)[i % 3])
    for (let i = 0; i < px.length; i += 4) {
      const v = light(px, i) + 1e-6
      const at = Math.floor(v * 4) * 3
      px[i] = levels ? levels[at] : shade(v)[0]
      px[i + 1] = levels ? levels[at + 1] : px[i]
      px[i + 2] = levels ? levels[at + 2] : px[i]
    }
  }
}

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
