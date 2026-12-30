// Dark pages. In dark mode a document's pages are drawn dark (--page, which a theme can set) with
// light text (--page-ink), and the author's colors are mapped to read on them (pageColorMap.ts).
// Only the screen changes: the file, saving, printing, exporting and sharing keep the real colors,
// because they draw the document again without this. The footer's page button shows the real
// white page instead.
//
// Pages drawn here carry `data-page-colors`, which turns on the text colors the style sheet keeps
// for them (StyleSheet in paint.ts); their other colors are written into their HTML (`darkHtml`).

import { useSyncExternalStore } from 'react'
import type { DarkPage, PageRole, Rgb } from './pageColorMap'
import { mapCss, mapDots } from './pageColorMap'
import { parseColor } from '../lib/themeRuntime'

/** The colors pages are drawn with now, or null for their real colors. */
let current: (DarkPage & { key: string }) | null = null
const listeners = new Set<() => void>()
/** PDF views, which also hear when PDFs switch between dark and real pages. */
const pdfListeners = new Set<() => void>()

/** Mapped colors by role and color. Cleared when the page colors change. */
const mapped = new Map<string, string>()
const MAX_MAPPED = 4096

const rgbOf = (css: string): Rgb | null => {
  const c = parseColor(css)
  return c && c[3] === 1 ? [c[0], c[1], c[2]] : null
}

/** Sets the page and ink colors (CSS colors), or null to draw pages in their real colors. */
export function setPageColors(next: { page: string; ink: string } | null) {
  const page = next && rgbOf(next.page)
  const ink = next && rgbOf(next.ink)
  const key = page && ink ? `${page.join()}/${ink.join()}` : null
  if (key === (current?.key ?? null)) return
  current = page && ink && key ? { page, ink, key } : null
  mapped.clear()
  for (const fn of [...listeners, ...pdfListeners]) fn()
}

/** The dark page's colors, or null while pages show their real colors. */
export const darkPage = () => current

export function subscribePageColors(fn: () => void) {
  listeners.add(fn)
  return () => void listeners.delete(fn)
}

/** The dark page's colors for a component, which draws again when they change. */
export const useDarkPage = () => useSyncExternalStore(subscribePageColors, darkPage)

/** PDFs keep their real pages while other documents turn dark (a setting). */
let pdfReal = false

export function setPdfRealPages(real: boolean) {
  if (real === pdfReal) return
  pdfReal = real
  for (const fn of pdfListeners) fn()
}

/** A PDF's dark page colors, or null while PDFs show their real colors. */
export const pdfDarkPage = () => (pdfReal ? null : current)

/** Hears when the colors PDFs or other documents show change. */
export function subscribePdfPageColors(fn: () => void) {
  pdfListeners.add(fn)
  return () => void pdfListeners.delete(fn)
}

/** A PDF's dark page colors for a component, which draws again when they change. */
export const usePdfDarkPage = () => useSyncExternalStore(subscribePdfPageColors, pdfDarkPage)

/** One CSS color as the dark page shows it. For a pattern's dots, `behind` is the color behind them. */
export function pageColor(css: string, role: PageRole, dark = current, behind?: string): string {
  if (!dark) return css
  const key = behind === undefined ? `${role}${css}` : `${role}${css}/${behind}`
  let out = mapped.get(key)
  if (out === undefined) {
    if (mapped.size >= MAX_MAPPED) mapped.clear()
    out = behind === undefined ? mapCss(css, role, dark) : mapDots(css, behind, role, dark)
    mapped.set(key, out)
  }
  return out
}

// The colors in a page's HTML, as paint.ts and crates/office-engine/src/html.rs write them: a
// rectangle's background, a line's border or stroke, and a path's fill and stroke. Text colors
// are classes (the style sheet's). Characters in text and links are escaped, so `"` only ever
// closes an attribute and `<` only ever opens an element.
// A path marked `ik` is an equation's glyphs, so its fill is text; a rectangle marked `ik` is what a
// line is filled with; a path marked `sh` is all shadow, its stroke too. Text says its
// color itself only in a shadow, which text is drawn over, and so does a box
// that's all shadow. A shadow that's a picture has its color in its
// SVG or, for one made here (shadows.ts), after its URL; `media` gives the URL of another. Text filled
// with a gradient has that behind it, or for a pattern, an SVG of its two colors. A rectangle followed by one that shows through a repeated tile is a
// pattern, whose colors are told apart.
const COLORS = /(url\(')blob:[^'#]*#(shadow:)([0-9a-f]{6})([^']*)('\))|(<div class="rc" style="[^"]* color=%22%23)([0-9a-f]{6})(%22)|(<span class="[^"]*" style="[^"]*;color:)([^";]*)(;background:none")|(;color:transparent;background:url\('[^']*? fill=%22)([^%]*|%23[^%]*)(%22[^']*? fill=%22)([^%]*|%23[^%]*)(%22)|(<span class="[^"]*" style="[^"]*;color:transparent;background:)(?!url)([^"]*?\))( -?[\d.]+px [^"]*;-webkit-background-clip:text")|(<path class="sh" fill=")([^"<>]*)(" d="[^"]*" stroke=")([^"<>]*)(")|(<div class="rc" style="[^"]*;(?:background|color):)([^"<>]*)(")(?:(><\/div><div class="gr" style="[^"]*\) 0 0\/[\d.]+px [\d.]+px"><div class="rc" style="[^"]*;background:)([^"<>]*)("))?|(<div class="rc ik" style="[^"]*;background:)([^"<>]*)(")(?:(><\/div><div class="gr" style="[^"]*\) 0 0\/[\d.]+px [\d.]+px"><div class="rc ik" style="[^"]*;background:)([^"<>]*)("))?|(<div class="ln-[hv]" style="[^"]*;border-(?:top|left):[\d.]+px [a-z]+ )([^"<>]*)(")|(<path class="ik" fill=")([^"<>]*)(")|( fill=")([^"<>]*)(")|( stroke=")([^"<>]*)(")/g

function mapAll(html: string, dark: DarkPage, lines: PageRole, media?: (id: string) => string | undefined): string {
  return html.replace(COLORS, (all, madeA, kind, made, look, madeZ, drawnA, drawn, drawnZ, castA, cast, castZ, underA, under, underZ, over, overZ, textA, text, textZ, shA, sh, shB, edge, shZ, bgA, bg, bgZ, dotsA, dots, dotsZ, barA, bar, barZ, specksA, specks, specksZ, lineA, line, lineZ, inkA, ink, inkZ, fillA, fill, fillZ, strokeA, stroke, strokeZ) => {
    if (madeA) {
      const id = kind + pageColor(`#${made}`, 'fill', dark as typeof current).slice(1) + look
      const url = media?.(id)
      return url ? `${madeA}${url}#${id}${madeZ}` : all
    }
    if (drawnA) return drawnA + pageColor(`#${drawn}`, 'fill', dark as typeof current).slice(1) + drawnZ
    if (castA) return castA + pageColor(cast, 'fill', dark as typeof current) + castZ
    if (underA) {
      const [back, front] = [under, over].map((c) => c.replace('%23', '#'))
      const drawn = [pageColor(back, 'ink', dark as typeof current), pageColor(front, 'ink', dark as typeof current, back)]
      const [a, b] = drawn.map((c) => c.replace('#', '%23'))
      return underA + a + underZ + b + overZ
    }
    if (textA) return textA + pageColor(text, 'ink', dark as typeof current) + textZ
    if (shA) return shA + pageColor(sh, 'fill', dark as typeof current) + shB + pageColor(edge, 'fill', dark as typeof current) + shZ
    if (bgA) return bgA + pageColor(bg, 'fill', dark as typeof current) + bgZ + (dotsA ? dotsA + pageColor(dots, 'fill', dark as typeof current, bg) + dotsZ : '')
    if (barA) return barA + pageColor(bar, 'ink', dark as typeof current) + barZ + (specksA ? specksA + pageColor(specks, 'ink', dark as typeof current, bar) + specksZ : '')
    if (lineA) return lineA + pageColor(line, lines, dark as typeof current) + lineZ
    if (inkA) return inkA + pageColor(ink, 'ink', dark as typeof current) + inkZ
    if (fillA) return fillA + pageColor(fill, 'fill', dark as typeof current) + fillZ
    if (strokeA) return strokeA + pageColor(stroke, 'ink', dark as typeof current) + strokeZ
    return all
  })
}

/** Where a chart starts: the group it's drawn in (crates/office-slides/src/view/chart.rs). */
const CHART = '<div class="gr clip" style="'
const CHART_ID = ' data-id="chart">'

/**
 * A page's HTML with its colors mapped for the dark page. Charts keep their real colors. `lines` is
 * what straight lines are: borders in Word and Excel, but on a slide a white one may be drawn over
 * a dark shape, so there they're ink.
 */
export function darkHtml(html: string, dark = current, lines: 'border' | 'ink' = 'border', media?: (id: string) => string | undefined): string {
  if (!dark) return html
  if (!html.includes(CHART_ID)) return mapAll(html, dark, lines, media)
  let out = ''
  let at = 0
  for (;;) {
    const id = html.indexOf(CHART_ID, at)
    if (id === -1) break
    const start = html.lastIndexOf(CHART, id)
    // The chart's group ends where its <div>s close.
    let depth = 0
    let end = start
    const tags = /<div\b|<\/div>/g
    tags.lastIndex = start
    for (let m = tags.exec(html); m; m = tags.exec(html)) {
      depth += m[0] === '</div>' ? -1 : 1
      if (depth === 0) {
        end = m.index + m[0].length
        break
      }
    }
    if (start < at || end <= start) break
    out += mapAll(html.slice(at, start), dark, lines, media) + html.slice(start, end)
    at = end
  }
  return out + mapAll(html.slice(at), dark, lines, media)
}

/**
 * The background a slide drawn dark had, or null for a slide that stays as it is: one on white or
 * a light fill is drawn dark; a dark or picture one isn't. A chart keeps it behind it.
 */
export function slidePaper(html: string): string | null {
  const bg = /^<div class="rc" style="[^"]*;width:([\d.]+)px;height:([\d.]+)px;background:([^"<>]*)"><\/div>/.exec(html)
  if (!bg || onPicture(html, Number(bg[1]) * Number(bg[2]))) return null
  const c = parseColor(bg[3])
  // Light enough that black text was meant to read on it.
  return c && c[3] === 1 && 0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2]) > 0.4 ? bg[3] : null
}

/**
 * Whether a slide of this area has a picture over most of it, under its text. It can be the
 * background, or a picture that fills the slide, its layout or its master.
 */
function onPicture(html: string, area: number): boolean {
  const text = html.indexOf('<span')
  const pictures = /<div class="im" style="[^"]*;width:([\d.]+)px;height:([\d.]+)px/g
  for (let m = pictures.exec(html); m && (text === -1 || m.index < text); m = pictures.exec(html)) {
    if (Number(m[1]) * Number(m[2]) >= area * 0.8) return true
  }
  return false
}

const lin = (v: number) => {
  const s = v / 255
  return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4
}
