// Draws a slide or page from the engine's display list (src/engine/paint.ts) onto a canvas, so
// an agent can see it. The editor shows the same items as DOM; a canvas turns into a picture
// for MCP without the DOM, and draws with the fonts the page has loaded, like the editor.

import { blurAlpha } from '../../engine/blur'
import { dashes } from '../../engine/dashes'
import { boxCoverage } from '../../engine/shadows'
import { fillRect, gradientInk, patternInk } from '../../engine/gradient'
import { mediaOf } from '../../engine/media'
import type { MediaCache, PaintItem, StyleSheet } from '../../engine/paint'
import { drawShadows } from '../../engine/textShadows'

/** A box to mark on the picture with a label, in the drawing's pixels. */
export interface Mark {
  label: string
  x: number
  y: number
  w: number
  h: number
  rot?: number
}

export interface Drawing {
  width: number
  height: number
  items: PaintItem[]
  styles: Styles
  media: MediaCache
  /** What it's drawn on: white, unless it says. */
  paper?: string
}

type Styles = Pick<StyleSheet, 'style'>
type Layer = Extract<PaintItem, { t: 'group' }>
type Pictures = Map<string, HTMLImageElement | ImageBitmap>

/** What `draw` gives with the pictures the items show, which last only while it runs. */
async function withPictures<T>(items: PaintItem[], media: MediaCache, draw: (images: Pictures) => T): Promise<T> {
  const images = await pictures(items, media)
  try {
    return draw(images)
  } finally {
    for (const img of images.values()) if (img instanceof ImageBitmap) img.close()
  }
}

/** Loads the pictures the items show, for `withPictures`. */
async function pictures(items: PaintItem[], media: MediaCache): Promise<Pictures> {
  const ids = new Set<string>()
  const walk = (list: PaintItem[]) => {
    for (const it of list) {
      const id = mediaOf(it)
      if (id) ids.add(id)
      else if (it.t === 'group') walk(it.items)
    }
  }
  walk(items)
  const out: Pictures = new Map()
  await Promise.all(
    [...ids].map(async (id) => {
      // A metafile, TIFF or HEIC is converted first, as the editor does.
      const url = await media.load(id)
      if (!url) return
      const from = media.source(url)
      // Chromium keeps an `<img>` decoded long after, and a bitmap is let go. One of unknown size is an SVG.
      if (from?.width && from.height) {
        const bitmap = await createImageBitmap(from.blob).catch(() => null)
        if (bitmap) {
          out.set(id, bitmap)
          return
        }
      }
      const img = new Image()
      img.src = url
      try {
        await img.decode()
        out.set(id, img)
      } catch {
        // A picture that can't be read at all is left out, as in the editor.
      }
    }),
  )
  return out
}

/**
 * Draws `d` scaled to `scale`, the part from `view` (x, y, w, h in the drawing's pixels) when
 * given, with `marks` outlined and labelled on top.
 */
export async function draw(d: Drawing, scale: number, marks: Mark[] = [], view?: { x: number; y: number; w: number; h: number }): Promise<HTMLCanvasElement> {
  const area = view ?? { x: 0, y: 0, w: d.width, h: d.height }
  return withPictures(d.items, d.media, (images) => {
    const canvas = document.createElement('canvas')
    canvas.width = Math.max(1, Math.round(area.w * scale))
    canvas.height = Math.max(1, Math.round(area.h * scale))
    const ctx = canvas.getContext('2d')!
    ctx.fillStyle = d.paper ?? '#ffffff'
    ctx.fillRect(0, 0, canvas.width, canvas.height)
    ctx.scale(scale, scale)
    ctx.translate(-area.x, -area.y)
    ctx.textBaseline = 'alphabetic'
    ctx.textAlign = 'left'
    paint(ctx, d.items, d.styles, images)
    if (marks.length) markAll(ctx, marks, textBoxes(ctx, d.items, d.styles), 1 / scale, area)
    return canvas
  })
}

/** Draws more on a picture `draw` made, whose context is still in the drawing's pixels. */
export const drawOver = (ctx: CanvasRenderingContext2D, d: Pick<Drawing, 'items' | 'styles' | 'media'>) =>
  withPictures(d.items, d.media, (images) => {
    ctx.save()
    ctx.textBaseline = 'alphabetic'
    paint(ctx, d.items, d.styles, images)
    ctx.restore()
  })

/** A box in the drawing's pixels. */
export interface Box {
  x: number
  y: number
  w: number
  h: number
}

/** Where the items' text is, one box per run, level even when what holds it is turned. */
export function textBoxes(ctx: CanvasRenderingContext2D, items: PaintItem[], styles: Styles): Box[] {
  const out: Box[] = []
  const walk = (list: PaintItem[], at: DOMMatrix) => {
    for (const it of list) {
      if (it.t === 'group') {
        if (it.tint || it.fade) continue
        const inner = at.translate(it.x + it.w / 2, it.y + it.h / 2).rotate(it.rot ?? 0).scale(it.fh ? -1 : 1, it.fv ? -1 : 1).translate(-it.w / 2, -it.h / 2)
        walk(it.items, inner)
        continue
      }
      const s = it.t === 'text' && it.text.trim() ? styles.style(it.s) : null
      if (it.t !== 'text' || !s) continue
      ctx.font = s.style.font
      const w = ctx.measureText(it.text).width
      const y = it.y - (s.style.shift ?? 0)
      const corners = [[it.x, y - s.ascent], [it.x + w, y - s.ascent], [it.x, y + s.descent], [it.x + w, y + s.descent]].map(([x, y]) => at.transformPoint({ x, y }))
      const [xs, ys] = [corners.map((p) => p.x), corners.map((p) => p.y)]
      const [x0, y0] = [Math.min(...xs), Math.min(...ys)]
      out.push({ x: x0, y: y0, w: Math.max(...xs) - x0, h: Math.max(...ys) - y0 })
    }
  }
  ctx.save()
  walk(items, new DOMMatrix())
  ctx.restore()
  return out
}

const overlap = (a: Box, b: Box) => Math.max(0, Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x)) * Math.max(0, Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y))

/**
 * Where each label's tag goes: at a corner of its box, just outside when there's room, and not
 * over text or another tag when any place is free. `sizes` are the tags', `view` what's drawn.
 */
export function placeTags(marks: Mark[], sizes: { w: number; h: number }[], text: Box[], view: Box): Box[] {
  const placed: Box[] = []
  marks.forEach((m, i) => {
    const { w, h } = sizes[i]
    const [right, bottom] = [m.x + m.w, m.y + m.h]
    const places = [
      [m.x, m.y - h], [right - w, m.y - h], [m.x, bottom], [right - w, bottom], // above and below
      [m.x - w, m.y], [right, m.y], [m.x - w, bottom - h], [right, bottom - h], // beside
      [right - w, m.y], [m.x, bottom - h], [right - w, bottom - h], [m.x, m.y], // inside
      // Then along its edges, where the corners are taken.
      ...[0.25, 0.5, 0.75].flatMap((k) => [
        ...[m.y - h, bottom, m.y, bottom - h].map((y) => [m.x + (m.w - w) * k, y]),
        ...[m.x - w, right, m.x, right - w].map((x) => [x, m.y + (m.h - h) * k]),
      ]),
    ].map(([x, y]) => ({ x, y, w, h }))
    let best = places[0]
    let least = Infinity
    for (const p of places) {
      const out = w * h - overlap(p, view)
      const cost = out * 4 + text.reduce((n, t) => n + overlap(p, t), 0) + placed.reduce((n, t) => n + overlap(p, t) * 2, 0)
      if (cost < least - 0.01) [best, least] = [p, cost]
    }
    placed.push(best)
  })
  return placed
}

/** Outlines each mark's box and labels it, keeping the labels off `text`. `px` is one picture pixel. */
export function markAll(ctx: CanvasRenderingContext2D, marks: Mark[], text: Box[], px: number, view: Box) {
  const tags = placeTags(marks, marks.map((m) => tagSize(ctx, m.label, px)), text, view)
  marks.forEach((m) => outline(ctx, m, px))
  marks.forEach((m, i) => tag(ctx, m.label, tags[i], px))
}

/** Draws items. `ink` fills text in place of its color. */
function paint(ctx: CanvasRenderingContext2D, items: PaintItem[], styles: Styles, images: Pictures, ink?: CanvasGradient | CanvasPattern) {
  for (const it of items) {
    switch (it.t) {
      case 'text': {
        const s = styles.style(it.s)
        if (!s) break
        const { style, ascent, descent } = s
        const baseline = it.y - (style.shift ?? 0)
        ctx.font = style.font
        ctx.fontKerning = 'normal'
        ;(ctx as CanvasRenderingContext2D & { fontVariantCaps?: string }).fontVariantCaps = style.smallCaps ? 'small-caps' : 'normal'
        // The space between letters and words isn't stretched with them.
        const scale = style.scale ?? 1
        ;(ctx as CanvasRenderingContext2D & { wordSpacing?: string }).wordSpacing = it.ws ? `${it.ws / scale}px` : '0px'
        ;(ctx as CanvasRenderingContext2D & { letterSpacing?: string }).letterSpacing = `${(style.letterSpacing ?? 0) / scale}px`
        ctx.direction = it.rtl ? 'rtl' : 'ltr'
        const width = ctx.measureText(it.text).width * scale
        // With rtl, canvas measures from the right; the editor places the run's left edge at x.
        const left = it.x
        const x = it.rtl ? it.x + width : it.x
        ctx.textAlign = it.rtl ? 'right' : 'left'
        ctx.fillStyle = ctx.strokeStyle = ink ?? style.color
        ctx.lineWidth = style.outline ?? 1
        ctx.save()
        if (style.shadows) {
          ctx.save()
          ctx.translate(x, baseline)
          ctx.scale(scale, 1)
          drawShadows(ctx, style.shadows, ctx.getTransform().a / scale, () => ctx.fillText(it.text, 0, 0))
          ctx.restore()
        }
        // A gradient would move along, so only what's stretched is drawn from a place of its own.
        if (scale !== 1) {
          ctx.translate(x, baseline)
          ctx.scale(scale, 1)
        }
        const at = scale === 1 ? ([x, baseline] as const) : ([0, 0] as const)
        if (style.outline) ctx.strokeText(it.text, ...at)
        else ctx.fillText(it.text, ...at)
        ctx.restore()
        const deco = style.decoration ?? ''
        if (deco.includes('underline') || deco.includes('line-through')) {
          const thick = Math.max(1, (ascent + descent) / 18)
          ctx.fillStyle = ink ?? style.color
          if (deco.includes('underline')) ctx.fillRect(left, baseline + Math.max(1, descent * 0.35), width, thick)
          if (deco.includes('line-through')) ctx.fillRect(left, baseline - ascent * 0.32, width, thick)
        }
        ctx.textAlign = 'left'
        ctx.direction = 'ltr'
        break
      }
      case 'rect':
        if (it.fill) fillRect(ctx, it.fill, it.x, it.y, it.w, it.h)
        break
      case 'line': {
        ctx.save()
        ctx.strokeStyle = it.color
        ctx.lineWidth = it.w
        ctx.setLineDash(dashes(it.dash, it.w))
        ctx.beginPath()
        ctx.moveTo(it.x1, it.y1)
        ctx.lineTo(it.x2, it.y2)
        ctx.stroke()
        ctx.restore()
        break
      }
      case 'image': {
        const img = images.get(it.media)
        if (!img) {
          ctx.fillStyle = '#e6e6e6'
          ctx.fillRect(it.x, it.y, it.w, it.h)
          break
        }
        const [l, t, r, b] = it.crop ?? [0, 0, 0, 0]
        const iw = it.w / Math.max(0.01, 1 - l - r)
        const ih = it.h / Math.max(0.01, 1 - t - b)
        ctx.save()
        ctx.beginPath()
        ctx.rect(it.x, it.y, it.w, it.h)
        ctx.clip()
        // Chromium skips a bitmap's pixels when it's drawn smaller, unless asked not to.
        ctx.imageSmoothingQuality = 'medium'
        ctx.drawImage(img, it.x - l * iw, it.y - t * ih, iw, ih)
        ctx.restore()
        break
      }
      case 'tile': {
        const img = images.get(it.media)
        if (img) tile(ctx, it, img)
        break
      }
      case 'path': {
        ctx.save()
        ctx.translate(it.x, it.y)
        let path: Path2D
        try {
          path = new Path2D(it.d)
        } catch {
          ctx.restore()
          break
        }
        if (it.fill && it.fill !== 'none') {
          ctx.fillStyle = it.fill
          ctx.fill(path)
        }
        if (it.stroke && it.stroke !== 'none') {
          ctx.strokeStyle = it.stroke
          ctx.lineWidth = it.sw ?? 1
          ctx.setLineDash(dashes(it.dash, it.sw ?? 1))
          ctx.stroke(path)
        }
        ctx.restore()
        break
      }
      case 'group': {
        ctx.save()
        // Turned and flipped about its middle, as the editor's CSS does.
        ctx.translate(it.x + it.w / 2, it.y + it.h / 2)
        if (it.rot) ctx.rotate((it.rot * Math.PI) / 180)
        if (it.fh || it.fv) ctx.scale(it.fh ? -1 : 1, it.fv ? -1 : 1)
        ctx.translate(-it.w / 2, -it.h / 2)
        if (it.clip) {
          ctx.beginPath()
          ctx.rect(0, 0, it.w, it.h)
          ctx.clip()
        }
        if (it.m) ctx.transform(...it.m)
        if (it.path && !it.sw && !it.soft && !it.tile) ctx.clip(new Path2D(it.path))
        const text = it.ink ? textInk(ctx, it, it.ink) : ink
        if (it.sw || (it.tile && !it.behind) || it.soft || it.fade || it.tint || it.blur || it.alpha !== undefined) apart(ctx, it, (on) => paint(on, it.items, styles, images, text))
        else paint(ctx, it.items, styles, images, text)
        ctx.restore()
        break
      }
    }
  }
}

/** What fills the text in a layer that has an ink. */
function textInk(ctx: CanvasRenderingContext2D, it: Layer, [css, past]: [string, number]) {
  if (!it.behind || !it.path || !it.tile) return gradientInk(ctx, css, 0, 0, it.w, it.h)
  return patternInk(ctx, [css, it.behind], it.path, it.tile, past, past, scaleOf(ctx.getTransform()))
}

/** How many picture pixels there are for each of a layer's, on average. */
const scaleOf = (m: DOMMatrix) => Math.sqrt(Math.abs(m.a * m.d - m.b * m.c))

/** Draws a layer's items on a canvas of their own, then shows that as the layer says. */
function apart(ctx: CanvasRenderingContext2D, it: Layer, draw: (ctx: CanvasRenderingContext2D) => void) {
  const whole = ctx.getTransform()
  const scale = scaleOf(whole)
  // Only where the layer is, as a slide can have a hundred: its box, and the blur around it.
  const past = Math.ceil((it.blur ?? 0) * scale * 3) + 2
  const corners = [[0, 0], [it.w, 0], [0, it.h], [it.w, it.h]].map(([x, y]) => whole.transformPoint({ x, y }))
  const span = (values: number[], end: number) => {
    const from = Math.max(-past, Math.floor(Math.min(...values)) - past)
    return [from, Math.min(end + past, Math.ceil(Math.max(...values)) + past) - from]
  }
  const [left, width] = span(corners.map((p) => p.x), ctx.canvas.width)
  const [top, height] = span(corners.map((p) => p.y), ctx.canvas.height)
  if (!(width > 0 && height > 0)) return
  const at = new DOMMatrix().translate(-left, -top).multiply(whole)
  let canvas = like({ width, height }, !!it.tint)
  const on = canvas.getContext('2d')!
  on.setTransform(at)
  draw(on)
  on.setTransform(at)
  if (it.sw) {
    on.globalCompositeOperation = 'destination-in'
    on.lineWidth = it.sw
    on.setLineDash(dashes(it.dash, it.sw))
    on.stroke(new Path2D(it.path))
  }
  if (it.tile && it.path && !it.behind) {
    const dots = like({ width: Math.max(1, Math.round(it.tile * scale)), height: Math.max(1, Math.round(it.tile * scale)) })
    const one = dots.getContext('2d')!
    one.scale(dots.width / it.tile, dots.height / it.tile)
    one.fill(new Path2D(it.path))
    const pattern = on.createPattern(dots, 'repeat')!
    pattern.setTransform(new DOMMatrix().scale(it.tile / dots.width, it.tile / dots.height))
    on.globalCompositeOperation = 'destination-in'
    on.fillStyle = pattern
    on.fillRect(0, 0, it.w, it.h)
  }
  if (it.soft && it.path) {
    // The outline drawn in by half of that far, then blurred out to it.
    const shape = like(canvas, true)
    const g = shape.getContext('2d')!
    g.setTransform(at)
    const path = new Path2D(it.path)
    g.fill(path)
    g.globalCompositeOperation = 'destination-out'
    g.lineWidth = it.soft
    g.stroke(path)
    const mask = cast(shape, (it.soft / 4) * scale, '#000')
    on.resetTransform()
    on.globalCompositeOperation = 'destination-in'
    on.drawImage(mask, 0, 0)
    mask.width = 0
  }
  if (it.tint) canvas = cast(canvas, (it.blur ?? 0) * scale, it.tint)
  if (it.fade) {
    const [angle, from, solid, to, clear] = it.fade
    const g = canvas.getContext('2d')!
    g.setTransform(at)
    g.globalCompositeOperation = 'destination-in'
    fillRect(g, `linear-gradient(${angle}deg,rgba(0,0,0,${solid}) ${from * 100}%,rgba(0,0,0,${clear}) ${to * 100}%)`, 0, 0, it.w, it.h, it.w + it.h)
  }
  ctx.save()
  ctx.resetTransform()
  ctx.globalAlpha *= it.alpha ?? 1
  // Safari's canvas has no filters: a reflection there is as sharp as what it reflects.
  if (it.blur && !it.tint && 'filter' in ctx) ctx.filter = `blur(${it.blur * scale}px)`
  ctx.drawImage(canvas, left, top)
  ctx.restore()
  canvas.width = canvas.height = 0
}

/** An empty canvas. One whose pixels are `read` back is kept in plain memory, not the graphics card's. */
function like(size: { width: number; height: number }, read = false) {
  const canvas = document.createElement('canvas')
  canvas.width = size.width
  canvas.height = size.height
  if (read) canvas.getContext('2d', { willReadFrequently: true })
  return canvas
}

/**
 * What `from` draws, in one color and blurred by `blur` pixels: its shadow. Frees `from`. A canvas has
 * shadows of its own, but WebKit without a graphics card takes a tenth of a second for each.
 */
function cast(from: HTMLCanvasElement, blur: number, color: string) {
  // A wide blur has nothing fine in it, so it's worked out smaller and drawn back up.
  const down = Math.max(1, blur / 3)
  const [w, h] = [Math.max(1, Math.ceil(from.width / down)), Math.max(1, Math.ceil(from.height / down))]
  let small = from
  if (down > 1) {
    small = like({ width: w, height: h }, true)
    small.getContext('2d')!.drawImage(from, 0, 0, from.width / down, from.height / down)
  }
  const ctx = small.getContext('2d')!
  const alpha = blurAlpha((y, rows) => ctx.getImageData(0, y, w, rows).data, w, h, blur / down)
  const px = ctx.createImageData(w, h)
  for (let i = 0; i < alpha.length; i++) px.data[i * 4 + 3] = alpha[i]
  ctx.globalCompositeOperation = 'source-over'
  ctx.putImageData(px, 0, 0)
  ctx.resetTransform()
  ctx.globalCompositeOperation = 'source-in'
  ctx.fillStyle = color
  ctx.fillRect(0, 0, w, h)
  ctx.globalCompositeOperation = 'source-over'
  if (small === from) return from
  const out = like(from, true)
  out.getContext('2d')!.drawImage(small, 0, 0, w * down, h * down)
  from.width = from.height = small.width = small.height = 0
  return out
}

/** The most pixels a side of a layer's own picture has. */
const MAX_LAYER = 4096

/** Where a layer's own picture goes. Null when there's nothing to see. */
export function layerBox(it: Layer): Box | null {
  const past = (it.blur ?? 0) * 3
  const m = new DOMMatrix(it.m)
  const corners = [[-past, -past], [it.w + past, -past], [-past, it.h + past], [it.w + past, it.h + past]].map(([x, y]) => m.transformPoint({ x, y }))
  const [xs, ys] = [corners.map((p) => it.x + p.x), corners.map((p) => it.y + p.y)]
  const box = { x: Math.min(...xs), y: Math.min(...ys), w: Math.max(...xs) - Math.min(...xs), h: Math.max(...ys) - Math.min(...ys) }
  return box.w > 0 && box.h > 0 ? box : null
}

/** What a layer looks like alone, in its `layerBox`, for a PDF. */
export async function layerPicture(it: Layer, box: Box, styles: Styles, media: MediaCache): Promise<HTMLCanvasElement> {
  return withPictures(it.items, media, (images) => {
    // Its edges are as sharp as a good print.
    const scale = Math.min(2, MAX_LAYER / box.w, MAX_LAYER / box.h)
    const canvas = like({ width: Math.max(1, Math.ceil(box.w * scale)), height: Math.max(1, Math.ceil(box.h * scale)) }, true)
    const ctx = canvas.getContext('2d')!
    ctx.scale(canvas.width / box.w, canvas.height / box.h)
    ctx.translate(-box.x, -box.y)
    ctx.textBaseline = 'alphabetic'
    paint(ctx, [it], styles, images)
    return canvas
  })
}

/**
 * How solid a shadow or glow is over its `layerBox`, row by row, which is all a PDF needs besides
 * its color. The more it's blurred, the fewer pixels that takes.
 */
export async function layerCoverage(it: Layer, box: Box, styles: Styles, media: MediaCache): Promise<{ alpha: Uint8Array<ArrayBuffer>; width: number; height: number }> {
  const [a, b, c, d, e, f] = it.m ?? [1, 0, 0, 1, 0, 0]
  const blur = (it.blur ?? 0) * Math.sqrt(Math.abs(a * d - b * c))
  // Not all PDF viewers smooth a picture's pixels, so none gets big enough to see.
  const scale = Math.min(2, blur ? Math.max(0.75, 1.6 / blur) : 2, MAX_LAYER / box.w, MAX_LAYER / box.h)
  // A box's is worked out without a canvas, which takes more memory and time.
  const made = it.round && !it.m ? boxCoverage(box.w, box.h, [blur * 3 + it.round[0], it.round[1], it.round[2]], blur, scale) : await drawn()
  if (it.alpha !== undefined) for (let i = 0; i < made.alpha.length; i++) made.alpha[i] = made.alpha[i] * it.alpha + 0.5
  return made

  function drawn() {
    return withPictures(it.items, media, (images) => {
      const [width, height] = [Math.max(1, Math.ceil(box.w * scale)), Math.max(1, Math.ceil(box.h * scale))]
      const canvas = like({ width, height }, true)
      const ctx = canvas.getContext('2d')!
      ctx.scale(width / box.w, height / box.h)
      ctx.translate(-box.x, -box.y)
      ctx.transform(a, b, c, d, e, f)
      ctx.textBaseline = 'alphabetic'
      paint(ctx, it.items, styles, images)
      const alpha = blurAlpha((y, rows) => ctx.getImageData(0, y, width, rows).data, width, height, blur * scale)
      canvas.width = canvas.height = 0
      return { alpha, width, height }
    })
  }
}

/** Repeats a picture over a box. It's drawn once at the size it shows, so a big one scaled down stays smooth. */
function tile(ctx: CanvasRenderingContext2D, it: Extract<PaintItem, { t: 'tile' }>, img: CanvasImageSource) {
  const m = ctx.getTransform()
  const canvas = document.createElement('canvas')
  canvas.width = Math.min(4096, Math.max(1, Math.round(it.tw * Math.hypot(m.a, m.b))))
  canvas.height = Math.min(4096, Math.max(1, Math.round(it.th * Math.hypot(m.c, m.d))))
  const small = canvas.getContext('2d')!
  small.imageSmoothingQuality = 'medium'
  small.drawImage(img, 0, 0, canvas.width, canvas.height)
  const pattern = ctx.createPattern(canvas, 'repeat')!
  pattern.setTransform(new DOMMatrix([it.tw / canvas.width, 0, 0, it.th / canvas.height, it.tx ?? 0, it.ty ?? 0]))
  ctx.save()
  ctx.translate(it.x, it.y)
  ctx.fillStyle = pattern
  ctx.fillRect(0, 0, it.w, it.h)
  ctx.restore()
}

/** A box outlined, with its label in a tag at its top left. `px` is one picture pixel. */
export function mark(ctx: CanvasRenderingContext2D, m: Mark, px: number) {
  outline(ctx, m, px)
  tag(ctx, m.label, { x: m.x, y: m.y, ...tagSize(ctx, m.label, px) }, px)
}

const tagFont = (px: number) => `bold ${13 * px}px sans-serif`

function tagSize(ctx: CanvasRenderingContext2D, label: string, px: number) {
  ctx.save()
  ctx.font = tagFont(px)
  const w = ctx.measureText(label).width + 8 * px
  ctx.restore()
  return { w, h: 19 * px }
}

function outline(ctx: CanvasRenderingContext2D, m: Mark, px: number) {
  ctx.save()
  ctx.translate(m.x + m.w / 2, m.y + m.h / 2)
  if (m.rot) ctx.rotate((m.rot * Math.PI) / 180)
  ctx.translate(-m.w / 2, -m.h / 2)
  ctx.strokeStyle = '#E5007E'
  ctx.lineWidth = 2 * px
  ctx.setLineDash([6 * px, 4 * px])
  ctx.strokeRect(0, 0, m.w, m.h)
  ctx.restore()
}

function tag(ctx: CanvasRenderingContext2D, label: string, at: Box, px: number) {
  ctx.save()
  ctx.font = tagFont(px)
  ctx.fillStyle = '#E5007E'
  ctx.fillRect(at.x, at.y, at.w, at.h)
  ctx.fillStyle = '#ffffff'
  ctx.textBaseline = 'middle'
  ctx.textAlign = 'left'
  ctx.fillText(label, at.x + 4 * px, at.y + at.h / 2)
  ctx.restore()
}

/** The picture's natural size in pixels, from its bytes. */
export async function naturalSize(media: MediaCache, id: string): Promise<{ width: number; height: number } | null> {
  const url = await media.load(id)
  if (!url) return null
  const img = new Image()
  img.src = url
  try {
    await img.decode()
    return { width: img.naturalWidth, height: img.naturalHeight }
  } catch {
    return null
  }
}
