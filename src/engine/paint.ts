// Paints the engine's display lists: pages, slides and grids arrive as items in pixels (text on
// a baseline in a numbered style, rectangles, lines, pictures, SVG paths, groups) and become
// absolutely placed DOM. Built as one HTML string per page, which is the quickest way to make
// a few thousand elements.

import { dashes } from './dashes'
import { host } from './host'
import { mediaOf, pictureOf } from './media'
import { darkPage, pageColor, subscribePageColors } from './pageColors'
import { needsWebPicture, pictureFormat, rasterDimensions } from '../lib/images/formats'
import { isShadow, shadowPicture } from './shadows'
import type { TextShadow } from './textShadows'

export interface PaintStyle {
  font: string
  color: string
  decoration?: string
  smallCaps?: boolean
  /** Baseline shift in pixels, up positive. */
  shift?: number
  /** Extra space after each character, in pixels. */
  letterSpacing?: number
  /** How wide the letters are drawn, as a share of their own width. */
  scale?: number
  /** For letters drawn as outlines, the width of the line, in pixels. */
  outline?: number
  /** What's drawn under the letters: a shadow or a glow. */
  shadows?: TextShadow[]
}

export type PaintItem =
  | { t: 'text'; x: number; y: number; w: number; s: number; text: string; ws?: number; link?: string; rtl?: boolean }
  | { t: 'rect'; x: number; y: number; w: number; h: number; fill?: string }
  | { t: 'line'; x1: number; y1: number; x2: number; y2: number; color: string; w: number; dash?: string }
  | { t: 'image'; x: number; y: number; w: number; h: number; media: string; crop?: [number, number, number, number]; id?: string }
  | { t: 'tile'; x: number; y: number; w: number; h: number; media: string; tx?: number; ty?: number; tw: number; th: number }
  | { t: 'path'; x: number; y: number; d: string; fill?: string; stroke?: string; sw?: number; dash?: string; ink?: boolean }
  | ({ t: 'group'; x: number; y: number; w: number; h: number; rot?: number; fh?: boolean; fv?: boolean; clip?: boolean; id?: string; items: PaintItem[] } & LayerLook)

/** What a group that's one of the engine's layers (`Layer` in crates/office-engine/src/display.rs) does to its items. */
export interface LayerLook {
  /** They show only inside this path. */
  path?: string
  /** They show only on a line this wide along `path` instead. */
  sw?: number
  dash?: string
  /** They show inside `path` over and over instead, in squares this big. */
  tile?: number
  /** It's (part of) a line, not a shape's fill. */
  line?: boolean
  /** How solid they are together. */
  alpha?: number
  /** They're drawn in this color, whatever theirs are: a shadow or a glow. */
  tint?: string
  /** They're blurred, by this standard deviation. */
  blur?: number
  /** Together they fill a box this far in from the group's edges, with corners rounded this much across and down. */
  round?: [inset: number, rx: number, ry: number]
  /** Text in them is filled with this CSS gradient, which covers the group. Its line is this far in from the group's edges. */
  ink?: [css: string, past: number]
  /** Text in them is filled with a pattern instead: this color, and `path` over it in `ink`'s, over and over in squares as big as `tile`. The first starts where `ink`'s line does. */
  behind?: string
  /** The edges of `path` fade out over this far inside it. */
  soft?: number
  /** They fade in one direction (a CSS gradient's angle): how far across and how solid that starts, and ends. */
  fade?: [angle: number, from: number, solid: number, to: number, clear: number]
  /** They're laid over the page by this matrix, about the layer's top left corner. */
  m?: [number, number, number, number, number, number]
}

export interface Painted {
  width: number
  height: number
  items: PaintItem[]
  styles: PaintStyle[]
}

/**
 * A document's paint styles, numbered as the engine sent them, as CSS classes in one style sheet.
 * Each style's line box is exactly the font's ascent plus descent, so a span placed at
 * `baseline - ascent` draws its text on the engine's baseline.
 */
export class StyleSheet {
  private ascents: number[] = []
  private shifts: number[] = []
  private sent: PaintStyle[] = []
  private sheet: HTMLStyleElement
  /** The text colors on a dark page (pageColors.ts), for the styles up to `darkCount`. */
  private darkSheet: HTMLStyleElement
  private darkCount = 0
  private stopDark: () => void
  /** The same rules in other windows of the page (the slideshow's, on a second screen). */
  private copies = new Set<HTMLStyleElement>()
  /** Styles that draw lowercase letters as small capitals. */
  readonly smallCaps = new Set<number>()
  readonly prefix: string

  constructor(prefix: string) {
    this.prefix = prefix
    this.sheet = document.createElement('style')
    this.darkSheet = document.createElement('style')
    document.head.append(this.sheet, this.darkSheet)
    this.stopDark = subscribePageColors(() => {
      this.darkCount = 0
      this.darkSheet.textContent = ''
      this.addDark()
    })
  }

  /**
   * Rules for the styles that don't have one yet, while pages are dark: in a page marked
   * `data-page-colors`, outside a chart, which keeps its real colors.
   */
  private addDark() {
    const dark = darkPage()
    if (!dark) return
    const sheet = this.darkSheet.sheet
    let css = ''
    for (; this.darkCount < this.sent.length; this.darkCount++) {
      const s = this.sent[this.darkCount]
      const ink = pageColor(s.color, 'ink', dark)
      const color = s.outline ? `-webkit-text-stroke-color:${ink};text-decoration-color:${ink}` : `color:${ink}`
      const rule = `[data-page-colors] .${this.prefix}${this.darkCount}:not([data-id="chart"] *){${color}}`
      if (sheet) {
        try {
          sheet.insertRule(rule, sheet.cssRules.length)
          continue
        } catch {
          // Added as text below.
        }
      }
      css += rule + '\n'
    }
    if (css) this.darkSheet.textContent += css
  }

  get size() {
    return this.ascents.length
  }

  add(styles: PaintStyle[]) {
    if (!styles.length) return
    // Compute all font metrics before inserting any CSS rules so DOM layout reads aren't
    // interleaved with CSSOM style invalidations.
    const rules: string[] = []
    for (const s of styles) {
      this.sent.push(s)
      const id = this.ascents.length
      const [ascent, descent] = host.metrics(s.font)
      this.ascents.push(ascent)
      this.shifts.push(s.shift ?? 0)
      rules.push(this.rule(s, id, ascent + descent))
    }
    for (const copy of this.copies) copy.append(rules.join('\n') + '\n')
    const sheet = this.sheet.sheet
    let css = ''
    for (const rule of rules) {
      if (sheet) {
        try {
          sheet.insertRule(rule, sheet.cssRules.length)
          continue
        } catch {
          // Fall back to textContent concatenation below.
        }
      }
      css += rule + '\n'
    }
    if (css) this.sheet.textContent += css
    this.addDark()
  }

  private rule(s: PaintStyle, id: number, height: number): string {
    const h = height.toFixed(2)
    let rule = `.${this.prefix}${id}{font:${s.font};color:${s.color};line-height:${h}px;height:${h}px`
    if (s.decoration) rule += `;text-decoration:${s.decoration};text-decoration-skip-ink:auto`
    if (s.smallCaps) this.smallCaps.add(id)
    // The space between letters isn't stretched with them.
    if (s.letterSpacing) rule += `;letter-spacing:${s.letterSpacing / (s.scale ?? 1)}px`
    if (s.scale && s.scale !== 1) rule += `;transform:scaleX(${s.scale});transform-origin:0 0`
    if (s.outline) rule += `;color:transparent;-webkit-text-stroke:${s.outline}px ${s.color};text-decoration-color:${s.color}`
    if (s.shadows) rule += `;text-shadow:${s.shadows.map(([x, y, blur, color]) => `${x}px ${y}px ${blur}px ${color}`).join()}`
    return rule + '}'
  }

  /** Puts the styles in another window's document and keeps them the same there, until the returned function runs. */
  copyTo(doc: Document): () => void {
    const copy = doc.createElement('style')
    copy.textContent = this.sent.map((s, id) => this.rule(s, id, host.metrics(s.font)[0] + host.metrics(s.font)[1])).join('\n') + '\n'
    doc.head.append(copy)
    this.copies.add(copy)
    return () => {
      this.copies.delete(copy)
      copy.remove()
    }
  }

  /** Starts over: the engine numbers its styles from 0 again. */
  reset() {
    for (const copy of this.copies) copy.textContent = ''
    this.ascents = []
    this.shifts = []
    this.sent = []
    this.sheet.textContent = ''
    this.darkCount = 0
    this.darkSheet.textContent = ''
  }

  /** Keep style ids stable while replacing fallback font metrics with the loaded font's. */
  remeasure() {
    const styles = this.sent
    this.reset()
    this.add(styles)
  }

  /** A style as the engine sent it, and its ascent and descent, for drawing it on a canvas. */
  style(style: number): { style: PaintStyle; ascent: number; descent: number } | undefined {
    const s = this.sent[style]
    if (!s) return undefined
    const [ascent, descent] = host.metrics(s.font)
    return { style: s, ascent, descent }
  }

  /** How wide a style's letters are drawn, as a share of their own width. */
  scale(style: number) {
    return this.sent[style]?.scale ?? 1
  }

  top(style: number, baseline: number) {
    return baseline - (this.ascents[style] ?? 0) - (this.shifts[style] ?? 0)
  }

  dispose() {
    this.stopDark()
    this.copies.clear()
    this.sheet.remove()
    this.darkSheet.remove()
  }
}

const ESC: Record<string, string> = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }
const esc = (s: string) => s.replace(/[&<>"]/g, (c) => ESC[c])
const n = (v: number) => (Math.round(v * 100) / 100).toString()

/** Pictures' URLs by media id. */
export type MediaUrl = (id: string) => string | undefined

/** A line's dashes, as an attribute in quotes `q`. SVG draws a line with no width given 1 wide. */
const dashAttr = (dash: string | undefined, width: number | undefined, q: string) => {
  const lengths = dashes(dash, width || 1)
  return lengths.length ? ` stroke-dasharray=${q}${lengths.map(n).join(' ')}${q}` : ''
}

/** A mask over a layer, drawn as SVG. */
const mask = (it: { w: number; h: number }, svg: string) =>
  `;-webkit-mask:url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%22${n(it.w)}%22 height=%22${n(it.h)}%22%3E${svg}%3C/svg%3E') 0 0/${n(it.w)}px ${n(it.h)}px no-repeat`

const SVG = "url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22"

/** The pattern a layer fills text with, as a background whose first square is at (`x`, `y`). */
function patternCss(it: LayerLook, x: number, y: number): string {
  const [size, behind, front] = [n(it.tile!), esc(it.behind!).replace('#', '%23'), esc(it.ink![0]).replace('#', '%23')]
  return `${SVG} width=%22${size}%22 height=%22${size}%22%3E%3Cpath fill=%22${behind}%22 d=%22M0 0H${size}V${size}H0Z%22/%3E%3Cpath fill=%22${front}%22 d=%22${esc(it.path!)}%22/%3E%3C/svg%3E') ${n(x)}px ${n(y)}px/${size}px ${size}px`
}

/** A layer's matrix, about the point `past` in from its element's corner both ways. */
const matrixCss = (it: LayerLook, past = 0) =>
  // A share of the size needs more than hundredths.
  it.m ? `;transform-origin:${past ? `${n(past)}px ${n(past)}px` : '0 0'};transform:matrix(${it.m.map((v) => (Math.round(v * 1e4) / 1e4).toString()).join(',')})` : ''

/**
 * A shadow or glow of outlines alone, which most are: its color, through a picture of them blurred.
 * WebKit without a graphics card takes many times as long to blur elements.
 */
function castHtml(it: Extract<PaintItem, { t: 'group' }>, media: MediaUrl): string {
  const past = Math.ceil(it.blur! * 3) + 1
  const [w, h] = [n(it.w + 2 * past), n(it.h + 2 * past)]
  const round = host.boxShadows && it.round
  // The style sheets place what's in a `gr`.
  const start = `<div class="${round ? 'gr' : 'rc'}" style="left:${n(it.x - past)}px;top:${n(it.y - past)}px;width:${w}px;height:${h}px${matrixCss(it, past)}`
  const alpha = it.alpha ?? 1
  if (round) {
    const [inset, rx, ry] = round
    const at = past + inset
    // How solid the shadow is is in its color, as `opacity` would have it drawn apart first.
    const color = esc(it.tint!) + Math.round(alpha * 255).toString(16).padStart(2, '0')
    return `${start};overflow:hidden"><div class="rc" style="left:${n(at - it.w - 2 * past)}px;top:${n(at)}px;width:${n(it.w - 2 * inset)}px;height:${n(it.h - 2 * inset)}px;border-radius:${n(rx)}px/${n(ry)}px;box-shadow:${w}px 0 ${n(2 * it.blur!)}px;color:${color}"></div></div>`
  }
  if (it.round) {
    const [inset, rx, ry] = [past + it.round[0], it.round[1], it.round[2]]
    // How far each corner's curve and blur reach. Between them it's the same all along.
    const [cx, cy] = [rx, ry].map((v) => Math.ceil(inset + v + 3 * it.blur!))
    const nine = it.w + 2 * past >= 2 * cx && it.h + 2 * past >= 2 * cy
    const [pw, ph] = nine ? [2.5 * cx, 2.5 * cy] : [it.w + 2 * past, it.h + 2 * past]
    const id = `shadow:${it.tint!.replace('#', '')},${[alpha, pw, ph, inset, rx, ry, it.blur!].map(n).join()}`
    const url = media(id)
    if (url && nine) return `${start};box-sizing:border-box;border:solid transparent;border-width:${cy}px ${cx}px;border-image:url('${esc(url)}#${esc(id)}') 40% fill"></div>`
    if (url) return `${start};background:url('${esc(url)}#${esc(id)}') 0 0/100% 100%"></div>`
  }
  const box = it.round && `%3Crect x=%22${n(it.round[0])}%22 y=%22${n(it.round[0])}%22 width=%22${n(it.w - 2 * it.round[0])}%22 height=%22${n(it.h - 2 * it.round[0])}%22 rx=%22${n(it.round[1])}%22 ry=%22${n(it.round[2])}%22/%3E`
  const paths = it.items.map((p) =>
    p.t === 'path'
      ? `%3Cpath transform=%22translate(${n(p.x)} ${n(p.y)})%22 d=%22${esc(p.d)}%22${p.fill ? '' : ' fill=%22none%22'}${p.stroke ? ` stroke=%22currentColor%22 stroke-width=%22${n(p.sw ?? 0)}%22${dashAttr(p.dash, p.sw, '%22')}` : ''}/%3E`
      : '',
  )
  return (
    `${start};background:${SVG} width=%22${w}%22 height=%22${h}%22%3E%3Cfilter id=%22f%22 filterUnits=%22userSpaceOnUse%22 x=%22${-past}%22 y=%22${-past}%22 width=%22${w}%22 height=%22${h}%22%3E%3CfeGaussianBlur stdDeviation=%22${n(it.blur!)}%22/%3E%3C/filter%3E` +
    `%3Cg filter=%22url(%23f)%22 transform=%22translate(${past} ${past})%22 stroke-linejoin=%22round%22 ${box ? 'fill-' : ''}opacity=%22${n(alpha)}%22 fill=%22currentColor%22 color=%22%23${esc(it.tint!.replace('#', ''))}%22%3E` +
    `${box ?? paths.join('')}%3C/g%3E%3C/svg%3E') 0 0/${w}px ${h}px no-repeat"></div>`
  )
}

/** What a layer does to its items, in CSS. Nothing refers to an element by id: the page has a slide's HTML several times. */
function layerCss(it: Extract<PaintItem, { t: 'group' }>): string {
  let css = it.alpha === undefined ? '' : `;opacity:${n(it.alpha)}`
  css += matrixCss(it)
  if (it.blur) css += `;filter:blur(${n(it.blur)}px)`
  if (it.fade) {
    const [angle, from, solid, to, clear] = it.fade
    return `${css};-webkit-mask:linear-gradient(${n(angle)}deg,rgba(0,0,0,${n(solid)}) ${n(from * 100)}%,rgba(0,0,0,${n(clear)}) ${n(to * 100)}%)`
  }
  if (!it.path || it.behind) return css
  const d = esc(it.path)
  if (it.tile) {
    const size = n(it.tile)
    return `${css};-webkit-mask:url('data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%22${size}%22 height=%22${size}%22%3E%3Cpath d=%22${d}%22/%3E%3C/svg%3E') 0 0/${size}px ${size}px`
  }
  if (it.soft) {
    // The outline drawn in by half of that far, then blurred out to it.
    // (Chromium prints a line at the edge of the box, where there's nothing left of it.)
    return css + mask(it, `%3Cfilter id=%22f%22%3E%3CfeGaussianBlur stdDeviation=%22${n(it.soft / 4)}%22/%3E%3C/filter%3E%3Cmask id=%22m%22%3E%3Cpath fill=%22%23fff%22 stroke=%22%23000%22 stroke-width=%22${n(it.soft)}%22 d=%22${d}%22/%3E%3C/mask%3E%3Cg filter=%22url(%23f)%22%3E%3Cpath mask=%22url(%23m)%22 fill=%22%23fff%22 d=%22${d}%22/%3E%3C/g%3E`) + ';clip-path:inset(1px)'
  }
  if (!it.sw) return `${css};clip-path:path('${esc(it.path)}')`
  return css + mask(it, `%3Cpath fill=%22none%22 stroke=%22%23fff%22 stroke-width=%22${n(it.sw)}%22${dashAttr(it.dash, it.sw, '%22')} d=%22${esc(it.path)}%22/%3E`)
}

/**
 * Small capitals at the size they were measured at (`SMALL_CAPS_SCALE` in crates/office-engine/src/style.rs).
 * `font-variant` rounds it to whole pixels, or uses the font's own small capitals, which are other widths.
 */
const smallCapsHtml = (text: string) =>
  text.split(/(\p{Lowercase}+)/u).map((part, i) => (i % 2 ? `<span style="font-size:70%;text-transform:uppercase">${part}</span>` : esc(part))).join('')

/**
 * Text whose letters are clear or a shadow's color, which emoji's own colors don't follow: they'd be clear too, or
 * show in the shadow. So emoji are solid over their outline, and only an outline in a shadow.
 */
function emojiHtml(text: string, style: number, styles: StyleSheet, cast: boolean): string {
  const font = /[^\0-\u1fff]/.test(text) && styles.style(style)?.style.font
  if (!font) return esc(text)
  const look = cast ? '-webkit-text-fill-color:transparent;-webkit-text-stroke:0;text-shadow:0 0 currentcolor' : 'color:#000'
  return host.colored(font, text).map((part, i) => (i % 2 ? `<span style="${look}">${esc(part)}</span>` : esc(part))).join('')
}

/**
 * The items as HTML. `line` says they're what a line is filled with, for dark pages (pageColors.ts),
 * `tint` is the one color a shadow or glow is all drawn in, and `inked` the group whose ink fills text.
 */
export function itemsHtml(items: PaintItem[], styles: StyleSheet, media: MediaUrl, line = false, tint?: string, inked?: Extract<PaintItem, { t: 'group' }>): string {
  let out = ''
  for (const it of items) {
    switch (it.t) {
      case 'text': {
        const ink = tint ? undefined : inked?.ink
        // The ink shows in the text's own box, so that has room for what reaches past it.
        const [left, top] = [it.x, styles.top(it.s, it.y)].map((v) => v - (ink?.[1] ?? 0))
        let style = `left:${n(left)}px;top:${n(top)}px`
        if (it.ws) style += `;word-spacing:${n(it.ws / styles.scale(it.s))}px`
        // The engine orders mixed-direction text into pieces that each run one way.
        if (it.rtl) style += ';direction:rtl'
        if (tint) style += `;color:${esc(tint)};background:none`
        if (ink) style += `;box-sizing:content-box;padding:${n(ink[1])}px;color:transparent;background:${inked!.behind ? patternCss(inked!, ink[1] - left, ink[1] - top) : `${esc(ink[0])} ${n(-left)}px ${n(-top)}px/${n(inked!.w)}px ${n(inked!.h)}px no-repeat`};-webkit-background-clip:text`
        const link = it.link ? ` data-link="${esc(it.link)}"` : ''
        out += `<span class="${styles.prefix}${it.s}${it.link ? ' ln' : ''}" style="${style}"${link}>${styles.smallCaps.has(it.s) ? smallCapsHtml(it.text) : ink || tint ? emojiHtml(it.text, it.s, styles, !!tint) : esc(it.text)}</span>`
        break
      }
      case 'rect':
        out += `<div class="rc${line ? ' ik' : ''}" style="left:${n(it.x)}px;top:${n(it.y)}px;width:${n(it.w)}px;height:${n(it.h)}px${it.fill ? `;background:${esc(it.fill)}` : ''}"></div>`
        break
      case 'line': {
        // A border has only CSS's dashes. DrawingML's are drawn as SVG.
        const css = it.dash && /^(solid|dashed|dotted|double|groove|ridge|inset|outset|none|hidden)$/.test(it.dash) ? it.dash : undefined
        const lengths = dashAttr(it.dash, it.w, '"')
        const border = !!css || !lengths
        const dash = css ?? 'solid'
        if (border && Math.abs(it.y1 - it.y2) < 0.01) {
          const x = Math.min(it.x1, it.x2)
          out += `<div class="ln-h" style="left:${n(x)}px;top:${n(it.y1 - it.w / 2)}px;width:${n(Math.abs(it.x2 - it.x1))}px;border-top:${n(it.w)}px ${dash} ${esc(it.color)}"></div>`
        } else if (border && Math.abs(it.x1 - it.x2) < 0.01) {
          const y = Math.min(it.y1, it.y2)
          out += `<div class="ln-v" style="left:${n(it.x1 - it.w / 2)}px;top:${n(y)}px;height:${n(Math.abs(it.y2 - it.y1))}px;border-left:${n(it.w)}px ${dash} ${esc(it.color)}"></div>`
        } else {
          out += `<svg class="pa"><line x1="${n(it.x1)}" y1="${n(it.y1)}" x2="${n(it.x2)}" y2="${n(it.y2)}" stroke="${esc(it.color)}" stroke-width="${n(it.w)}"${lengths}/></svg>`
        }
        break
      }
      case 'image': {
        const src = media(it.media)
        if (tint) {
          // The color, where the picture isn't clear.
          if (!src) break
          const [l, t, r, b] = it.crop ?? [0, 0, 0, 0]
          const iw = it.w / Math.max(0.01, 1 - l - r)
          const ih = it.h / Math.max(0.01, 1 - t - b)
          out += `<div class="rc" style="left:${n(it.x)}px;top:${n(it.y)}px;width:${n(it.w)}px;height:${n(it.h)}px;-webkit-mask:url('${esc(src)}') ${n(-l * iw)}px ${n(-t * ih)}px/${n(iw)}px ${n(ih)}px no-repeat;background:${esc(tint)}"></div>`
          break
        }
        const id = it.id ? ` data-id="${esc(it.id)}"` : ''
        if (!src) {
          out += `<div class="im missing" style="left:${n(it.x)}px;top:${n(it.y)}px;width:${n(it.w)}px;height:${n(it.h)}px"${id}></div>`
          break
        }
        const [l, t, r, b] = it.crop ?? [0, 0, 0, 0]
        const iw = it.w / Math.max(0.01, 1 - l - r)
        const ih = it.h / Math.max(0.01, 1 - t - b)
        out += `<div class="im" style="left:${n(it.x)}px;top:${n(it.y)}px;width:${n(it.w)}px;height:${n(it.h)}px"${id}><img src="${esc(src)}" draggable="false" style="left:${n(-l * iw)}px;top:${n(-t * ih)}px;width:${n(iw)}px;height:${n(ih)}px" alt=""></div>`
        break
      }
      case 'tile': {
        const src = media(it.media)
        const at = src ? `;background:url('${esc(src)}') ${n(it.tx ?? 0)}px ${n(it.ty ?? 0)}px/${n(it.tw)}px ${n(it.th)}px` : ''
        out += `<div class="im${src ? '' : ' missing'}" style="left:${n(it.x)}px;top:${n(it.y)}px;width:${n(it.w)}px;height:${n(it.h)}px${at}"></div>`
        break
      }
      case 'path': {
        const dash = dashAttr(it.dash, it.sw, '"')
        const fill = esc((it.fill && tint) || it.fill || 'none')
        const stroke = esc((it.stroke && tint) || it.stroke || 'none')
        // A path drawn as text (an equation) says so before its fill, for dark pages (pageColors.ts), and so does one in a shadow.
        out += `<svg class="pa" style="left:${n(it.x)}px;top:${n(it.y)}px">${it.ink || tint ? `<path class="${tint ? 'sh' : 'ik'}" fill="${fill}" d="${esc(it.d)}"` : `<path d="${esc(it.d)}" fill="${fill}"`} stroke="${stroke}"${it.sw ? ` stroke-width="${n(it.sw)}"` : ''}${dash}/></svg>`
        break
      }
      case 'group': {
        if (it.tint && it.blur && it.items.every((p) => p.t === 'path')) {
          out += castHtml(it, media)
          break
        }
        const tf: string[] = []
        if (it.rot) tf.push(`rotate(${n(it.rot)}deg)`)
        if (it.fh || it.fv) tf.push(`scale(${it.fh ? -1 : 1},${it.fv ? -1 : 1})`)
        const cls = `gr${it.clip ? ' clip' : ''}${it.id === 'hf-dim' ? ' dim' : ''}`
        const id = it.id ? ` data-id="${esc(it.id)}"` : ''
        out += `<div class="${cls}" style="left:${n(it.x)}px;top:${n(it.y)}px;width:${n(it.w)}px;height:${n(it.h)}px${tf.length ? `;transform:${tf.join(' ')}` : ''}${layerCss(it)}"${id}>${itemsHtml(it.items, styles, media, line || !!it.line, it.tint ?? tint, it.ink ? it : inked)}</div>`
        break
      }
    }
  }
  return out
}

/**
 * Blob URLs for a document's pictures, made on first use and freed with the document. A picture
 * the web view can't show itself (a Windows metafile, a TIFF or HEIC outside Safari's engine) or that's
 * recolored is converted first: until it is, it has no URL, and `late` runs when it arrives so the document
 * draws it.
 */
const DEFAULT_MEDIA_MAX_BYTES = 64 * 1024 * 1024
const DEFAULT_MEDIA_MAX_ENTRIES = 256

export class MediaCache {
  private urls = new Map<string, { url: string; bytes: number; blob: Blob; width?: number; height?: number }>()
  private totalUrlBytes = 0
  /** Conversions under way or done: the picture to show instead, or null to show it as it is. */
  private converted = new Map<string, Promise<void> | { bytes: Uint8Array; type: string } | null>()
  private convertedBytes = 0
  /** Media ids that finished lazy conversion or were evicted since the last `takeLateIds()` drain. */
  private lateIds = new Set<string>()
  /** Pinned media ids active during a print/render batch; protected from mid-batch eviction. */
  private pinned = new Set<string>()
  /** Media ids referenced by the most recent render/print pass, kept alive for the DOM/print consumer. */
  private lastActive = new Set<string>()
  private pinDepth = 0
  private evictNotifyScheduled = false
  /** Set when the document is freed: nothing may read it after that (a print waiting on a picture). */
  disposed = false

  private read: (id: string) => { bytes: Uint8Array; type: string } | null
  private late?: () => void
  private maxBytes: number
  private maxEntries: number

  constructor(
    read: (id: string) => { bytes: Uint8Array; type: string } | null,
    late?: () => void,
    maxBytes = DEFAULT_MEDIA_MAX_BYTES,
    maxEntries = DEFAULT_MEDIA_MAX_ENTRIES,
  ) {
    this.read = read
    this.late = late
    this.maxBytes = maxBytes
    this.maxEntries = maxEntries
  }

  private scheduleEvictNotify() {
    if (this.evictNotifyScheduled || !this.late) return
    this.evictNotifyScheduled = true
    queueMicrotask(() => {
      this.evictNotifyScheduled = false
      if (!this.disposed && this.lateIds.size) this.late?.()
    })
  }

  private evict(keepId?: string) {
    const isProtected = (key: string) => key === keepId || this.pinned.has(key) || this.lastActive.has(key)
    // First shed unconsumed converted byte buffers under the shared byte budget.
    for (const [key, entry] of this.converted) {
      if (this.totalUrlBytes + this.convertedBytes <= this.maxBytes) break
      if (isProtected(key) || entry instanceof Promise) continue
      this.converted.delete(key)
      if (entry) this.convertedBytes -= entry.bytes.byteLength
    }
    // Then evict oldest unprotected Blob URLs and notify renderers so cached HTML drops revoked URLs.
    let evictedAny = false
    for (const [key, entry] of this.urls) {
      if (this.urls.size <= this.maxEntries && this.totalUrlBytes + this.convertedBytes <= this.maxBytes) break
      if (isProtected(key)) continue
      this.urls.delete(key)
      this.totalUrlBytes -= entry.bytes
      URL.revokeObjectURL(entry.url)
      this.lateIds.add(key)
      evictedAny = true
    }
    if (evictedAny) this.scheduleEvictNotify()
  }

  url = (id: string): string | undefined => {
    if (this.disposed) return undefined
    if (this.pinDepth > 0) this.pinned.add(id)
    const hit = this.urls.get(id)
    if (hit) {
      this.urls.delete(id)
      this.urls.set(id, hit)
      if (this.pinDepth === 0) {
        this.lastActive.clear()
        this.evict(id)
      }
      return hit.url
    }
    const done = this.converted.get(id)
    if (done instanceof Promise) return undefined
    const { id: from, recolor } = pictureOf(id)
    const m = done ?? (isShadow(id) ? shadowPicture(id) : this.read(from))
    if (!m) {
      if (this.pinDepth === 0) {
        this.lastActive.clear()
        this.evict()
      }
      return undefined
    }
    if (done === undefined && (recolor || needsWebPicture(pictureFormat(m.bytes, m.type)))) {
      this.convert(id, m, recolor)
      return undefined
    }
    const size = m.bytes.byteLength
    const blob = new Blob([m.bytes as Uint8Array<ArrayBuffer>], { type: m.type || 'image/png' })
    const u = URL.createObjectURL(blob)
    this.urls.set(id, { url: u, bytes: size, blob, ...rasterDimensions(m.bytes) })
    this.totalUrlBytes += size
    // Release converted byte buffers once the browser holds them in the Blob URL.
    if (done !== undefined) {
      this.converted.delete(id)
      if (done) this.convertedBytes -= done.bytes.byteLength
    }
    if (this.pinDepth === 0) this.lastActive.clear()
    this.evict(id)
    return u
  }

  /**
   * Runs `render` with a non-reentrant URL lookup (safe inside Rust WASM `&mut self` calls such as
   * `paintHtml`). Any uncached media ids are loaded once `render` returns, and `render` is re-run
   * with `retry = true` if any resolved synchronously.
   */
  renderPinned<T>(render: (peek: MediaUrl, retry: boolean) => T): T {
    return this.withPinned(() => {
      const missing: string[] = []
      const peek: MediaUrl = (id) => {
        if (this.disposed) return undefined
        if (this.pinDepth > 0) this.pinned.add(id)
        const hit = this.urls.get(id)
        if (hit) {
          this.urls.delete(id)
          this.urls.set(id, hit)
          return hit.url
        }
        missing.push(id)
        return undefined
      }
      const first = render(peek, false)
      if (!missing.length) return first
      let resolved = false
      for (const id of missing) {
        if (this.url(id)) resolved = true
      }
      return resolved ? render(peek, true) : first
    })
  }

  /** Pins every URL accessed inside `fn` so a render pass keeps its returned HTML URLs alive until the next pass. */
  withPinned<T>(fn: () => T): T {
    this.pinDepth++
    try {
      return fn()
    } finally {
      this.pinDepth--
      if (this.pinDepth === 0) {
        this.lastActive = new Set(this.pinned)
        this.pinned.clear()
        this.evict()
      }
    }
  }

  /** Pins every URL accessed inside an async batch (such as multi-slide printing) until the next pass. */
  async withPinnedAsync<T>(fn: () => Promise<T>): Promise<T> {
    this.pinDepth++
    try {
      return await fn()
    } finally {
      this.pinDepth--
      if (this.pinDepth === 0) {
        this.lastActive = new Set(this.pinned)
        this.pinned.clear()
        this.evict()
      }
    }
  }

  /** The URL of a picture to show beside what the last pass drew, whose own stay as they are. */
  beside = (id: string): string | undefined =>
    this.withPinned(() => {
      for (const shown of this.lastActive) this.pinned.add(shown)
      return this.url(id)
    })

  /** The picture a URL from here shows, and its size when it's known: for making a smaller copy. */
  source(url: string): { id: string; blob: Blob; width?: number; height?: number } | undefined {
    for (const [id, entry] of this.urls) if (entry.url === url) return { id, ...entry }
    return undefined
  }

  /** Total bytes currently held by active Blob URLs and pending conversions. */
  get urlBytes(): number {
    return this.totalUrlBytes + this.convertedBytes
  }

  /** Number of active Blob URLs currently cached. */
  get urlCount(): number {
    return this.urls.size
  }

  /** The picture's URL once it can be shown, waiting for its conversion if it needs one. */
  load = async (id: string): Promise<string | undefined> => {
    this.url(id)
    await this.converted.get(id)
    return this.url(id)
  }

  /** Every picture the items show, ready: for printing, which can't draw a picture that arrives later. */
  loadAll = async (items: readonly PaintItem[]): Promise<void> => {
    const ids: string[] = []
    const walk = (list: readonly PaintItem[]) => {
      for (const it of list) {
        const media = mediaOf(it)
        if (media) ids.push(media)
        else if (it.t === 'group') walk(it.items)
      }
    }
    walk(items)
    this.pinDepth++
    for (const id of ids) this.pinned.add(id)
    try {
      await Promise.all(ids.map(this.load))
    } finally {
      this.pinDepth--
      if (this.pinDepth === 0) {
        this.lastActive = new Set(this.pinned)
        this.pinned.clear()
        this.evict()
      }
    }
  }

  /** Drains media ids that recently completed lazy conversion or eviction. */
  takeLateIds(): string[] {
    if (!this.lateIds.size) return []
    const ids = Array.from(this.lateIds)
    this.lateIds.clear()
    return ids
  }

  private convert(id: string, m: { bytes: Uint8Array; type: string }, recolor?: string) {
    // A recolored one takes the page's thread a few milliseconds, which the slides being drawn need first.
    const turn = recolor && typeof requestIdleCallback === 'function' ? new Promise((done) => requestIdleCallback(done, { timeout: 200 })) : null
    const job = Promise.all([import('../lib/images/decode'), turn])
      .then(([{ recolorPicture, webPicture }]) => (recolor ? recolorPicture(m.bytes, m.type, recolor) : webPicture(m.bytes, m.type)))
      .catch(() => null)
      .then((shown) => {
        if (this.disposed || this.converted.get(id) !== job) return
        const entry = shown && { bytes: shown.bytes, type: shown.type }
        this.converted.set(id, entry)
        if (entry) {
          this.convertedBytes += entry.bytes.byteLength
          this.evict(id)
        }
        this.lateIds.add(id)
        this.late?.()
      })
    this.converted.set(id, job)
  }

  dispose() {
    this.disposed = true
    for (const entry of this.urls.values()) URL.revokeObjectURL(entry.url)
    this.urls.clear()
    this.totalUrlBytes = 0
    this.converted.clear()
    this.convertedBytes = 0
    this.pinned.clear()
    this.lastActive.clear()
    this.pinDepth = 0
    this.lateIds.clear()
  }
}
