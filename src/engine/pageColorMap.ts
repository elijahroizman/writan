// Dark pages: how a document's colors are drawn on a dark page (see pageColors.ts). Lightness is
// turned over and the hue kept, so white paper becomes the dark page, black text becomes the light
// ink and a dark-blue heading becomes a light-blue one. Then each color moves to the nearest shade
// that reads as well as it did on white paper (at most 4.5:1, WCAG's ratio for text). Pictures
// aren't colors, so they're never mapped.
//
// No DOM here: the PDF worker uses it too.

import { contrast, hsl, parseColor, toHsl } from '../lib/themeRuntime'

export type Rgb = [number, number, number]

/**
 * What a color paints. `ink` is text, lines and outlines, which go light; `fill` is what they sit
 * on (shading, highlights, shapes), which goes dark. A `border` is a cell's or paragraph's edge: ink,
 * but one drawn white or nearly so, to hide on paper, hides on the dark page too. A `mark` is a
 * chart's bar, line or slice, which keeps its color unless it would be lost on the page.
 */
export type PageRole = 'ink' | 'fill' | 'border' | 'mark'

export interface DarkPage {
  /** The page. */
  page: Rgb
  /** Text in the document's automatic color, black on paper. */
  ink: Rgb
}

const WHITE: Rgb = [255, 255, 255]
const BLACK: Rgb = [0, 0, 0]
/** A color this close to white is light text or a line drawn for a dark fill: it stays. */
const PALE = 1.15
/** Text reads at 4.5:1; colors that read better than that on paper keep that much on the page. */
const READS = 4.5
/** A bar or line stands out from the page at this ratio, and a pattern's dots from what's behind them. */
const SHOWS = 2

const hexOf = (c: Rgb) => `#${c.map((v) => Math.round(Math.min(255, Math.max(0, v))).toString(16).padStart(2, '0')).join('')}`

/** The color with its lightness turned over: white is the page, black the ink. */
export function turn(c: Rgb, { page, ink }: DarkPage): Rgb {
  // Adding the same amount to each channel keeps the hue and saturation; this amount turns the
  // HSL lightness over.
  const k = 255 - Math.max(c[0], c[1], c[2]) - Math.min(c[0], c[1], c[2])
  return [0, 1, 2].map((i) => page[i] + ((ink[i] - page[i]) * (c[i] + k)) / 255) as Rgb
}

/** The nearest shade of `c`, same hue and saturation, that passes `ok`: lighter when `up`. */
function shade(c: Rgb, ok: (c: Rgb) => boolean, up: boolean): Rgb {
  const exact = parseColor(hexOf(c))!.slice(0, 3) as Rgb
  if (ok(exact)) return exact
  const [h, s, l] = toHsl(hexOf(exact))
  for (let step = 1; step <= 50; step++) {
    const next = parseColor(hsl(h, s, up ? l + ((1 - l) * step) / 50 : l - (l * step) / 50))!.slice(0, 3) as Rgb
    if (ok(next)) return next
  }
  return up ? WHITE : BLACK
}

/** One color as the dark page shows it. */
export function mapRgb(c: Rgb, role: PageRole, dark: DarkPage): Rgb {
  if (role === 'mark') return contrast(c, dark.page) >= SHOWS ? c : shade(c, (x) => contrast(x, dark.page) >= SHOWS, true)
  if (role !== 'fill') {
    const onPaper = contrast(c, WHITE)
    if (onPaper < PALE) return role === 'border' ? turn(c, dark) : c
    const need = Math.min(onPaper, READS)
    return shade(turn(c, dark), (x) => contrast(x, dark.page) >= need, true)
  }
  // Dark enough that the ink reads on it: it stays, and so does white text on it.
  if (contrast(c, dark.ink) >= READS) return c
  const need = Math.min(contrast(c, BLACK), READS)
  return shade(turn(c, dark), (x) => contrast(x, dark.ink) >= need, false)
}

/** The colors in a CSS gradient. */
const STOPS = /#[0-9a-f]{3,8}\b|rgba?\([^)]*\)/gi

/**
 * A CSS color, or each color of a gradient, as the dark page shows it; anything that isn't a color
 * it can read stays as it is.
 */
export function mapCss(css: string, role: PageRole, dark: DarkPage): string {
  if (css.includes('gradient(')) return css.replace(STOPS, (stop) => mapCss(stop, role, dark))
  const c = parseColor(css)
  if (!c || c[3] === 0) return css
  const out = mapRgb([c[0], c[1], c[2]], role, dark)
  return c[3] >= 1 ? hexOf(out) : `rgba(${out.map(Math.round).join(', ')}, ${c[3]})`
}

/**
 * The color of a pattern's dots over `back`, both as on paper. Black dots and white paper would both be
 * dark as fills, and both light as `ink` (what fills a line or letters): the dots move to a shade that shows.
 * That's a lighter one, unless in a fill light text wouldn't read on it and a darker one shows too, or in ink
 * even white wouldn't show.
 */
export function mapDots(dots: string, back: string, role: 'ink' | 'fill', dark: DarkPage): string {
  const out = mapCss(dots, role, dark)
  const [a, b, front, behind] = [dots, back, out, mapCss(back, role, dark)].map((css) => parseColor(css))
  if (!a || !b || !front || !behind || front[3] === 0) return out
  const rgb = (c: number[]) => [c[0], c[1], c[2]] as Rgb
  const under = rgb(behind)
  const need = Math.min(contrast(rgb(a), rgb(b)), SHOWS)
  const up = role === 'ink' ? contrast(under, WHITE) >= need : contrast(under, dark.ink) >= READS * need || contrast(under, BLACK) < need
  const shown = shade(rgb(front), (c) => contrast(c, under) >= need, up)
  return front[3] >= 1 ? hexOf(shown) : `rgba(${shown.map(Math.round).join(', ')}, ${front[3]})`
}

/**
 * A table for a picture's pixels (a PDF page, where nothing says what's text and what's a fill):
 * every color turned over, and lightened where it's colored and reads less well on the page than
 * it did on paper.
 * Indexed by 5-6-5 bits of red, green and blue; built as it's used.
 */
export class PixelMap {
  private table = new Uint32Array(1 << 16)
  private dark: DarkPage
  constructor(dark: DarkPage) {
    this.dark = dark
  }

  /** Maps RGBA bytes in place. */
  apply(px: Uint8ClampedArray | Uint8Array, from = 0, to = px.length) {
    const table = this.table
    for (let i = from; i < to; i += 4) {
      const r = px[i]
      const g = px[i + 1]
      const b = px[i + 2]
      const key = ((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3)
      let v = table[key]
      if (v === 0) v = table[key] = this.build(r, g, b)
      px[i] = v & 255
      px[i + 1] = (v >> 8) & 255
      px[i + 2] = (v >> 16) & 255
    }
  }

  private build(r: number, g: number, b: number): number {
    let c = turn([r, g, b], this.dark)
    // Colored text (a pure blue link) can turn over to a shade too dark to read; grays can't. Pale
    // colors are fills, which stay dark under the text on them.
    const onPaper = contrast([r, g, b], WHITE)
    if (Math.max(r, g, b) - Math.min(r, g, b) > 24 && onPaper >= 3) c = shade(c, (x) => contrast(x, this.dark.page) >= Math.min(onPaper, READS), true)
    const [x, y, z] = c.map((v) => Math.round(Math.min(255, Math.max(0, v))))
    // The top bit marks the entry as built (alpha isn't stored).
    return (x | (y << 8) | (z << 16) | (1 << 24)) >>> 0
  }
}
