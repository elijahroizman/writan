// Draws a slide or page from the engine's display list (src/engine/paint.ts) onto a canvas, so
// an agent can see it. The editor shows the same items as DOM; a canvas turns into a picture
// for MCP without the DOM, and draws with the fonts the page has loaded, like the editor.

import type { MediaCache, PaintItem, StyleSheet } from '../../engine/paint'
import { drawShadows } from '../../engine/shadows'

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
  styles: StyleSheet
  media: MediaCache
}

/** Loads the pictures the items show. */
async function pictures(items: PaintItem[], load: (id: string) => Promise<string | undefined>): Promise<Map<string, HTMLImageElement>> {
  const ids = new Set<string>()
  const walk = (list: PaintItem[]) => {
    for (const it of list) {
      if (it.t === 'image') ids.add(it.media)
      else if (it.t === 'group') walk(it.items)
    }
  }
  walk(items)
  const out = new Map<string, HTMLImageElement>()
  await Promise.all(
    [...ids].map(async (id) => {
      // A metafile, TIFF or HEIC is converted first, as the editor does.
      const url = await load(id)
      if (!url) return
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

const DASHES: Record<string, number[]> = { dashed: [6, 4], dash: [6, 4], dotted: [1.5, 3], dot: [1.5, 3], sysDot: [1.5, 3] }

/**
 * Draws `d` scaled to `scale`, the part from `view` (x, y, w, h in the drawing's pixels) when
 * given, with `marks` outlined and labelled on top.
 */
export async function draw(d: Drawing, scale: number, marks: Mark[] = [], view?: { x: number; y: number; w: number; h: number }): Promise<HTMLCanvasElement> {
  const images = await pictures(d.items, d.media.load)
  const area = view ?? { x: 0, y: 0, w: d.width, h: d.height }
  const canvas = document.createElement('canvas')
  canvas.width = Math.max(1, Math.round(area.w * scale))
  canvas.height = Math.max(1, Math.round(area.h * scale))
  const ctx = canvas.getContext('2d')!
  ctx.fillStyle = '#ffffff'
  ctx.fillRect(0, 0, canvas.width, canvas.height)
  ctx.scale(scale, scale)
  ctx.translate(-area.x, -area.y)
  ctx.textBaseline = 'alphabetic'
  ctx.textAlign = 'left'
  paint(ctx, d.items, d.styles, images)
  if (marks.length) markAll(ctx, marks, textBoxes(ctx, d.items, d.styles), 1 / scale, area)
  return canvas
}

/** A box in the drawing's pixels. */
export interface Box {
  x: number
  y: number
  w: number
  h: number
}

/** Where the items' text is, one box per run, level even when what holds it is turned. */
export function textBoxes(ctx: CanvasRenderingContext2D, items: PaintItem[], styles: StyleSheet): Box[] {
  const out: Box[] = []
  const walk = (list: PaintItem[], at: DOMMatrix) => {
    for (const it of list) {
      if (it.t === 'group') {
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

type Styles = Pick<StyleSheet, 'style'>
export type Layer = Extract<PaintItem, { t: 'group' }>

/** Whether a group shows its items through something. */
export const isLayer = (it: PaintItem): boolean => it.t === 'group' && !!(it.path || it.fade || it.alpha !== undefined || it.blur || it.m)

/** A CSS gradient over a box, in the forms crates/office-slides/src/view/fills.rs writes. */
function gradient(ctx: CanvasRenderingContext2D, css: string, { x, y, w, h }: Box): CanvasGradient | string {
  const stops = [...css.matchAll(/,\s*(#[0-9a-f]+|rgba?\([^)]*\)) (-?[\d.]+)%/gi)].map(([, color, at]) => ({ color, at: Number(at) / 100 }))
  const turn = /^linear-gradient\((-?[\d.]+)deg/.exec(css)
  const circle = /^radial-gradient\(circle ([\d.]+)px at (-?[\d.]+)px (-?[\d.]+)px/.exec(css)
  if (!stops.length || (!turn && !circle)) return stops[0]?.color ?? 'transparent'
  // A canvas only takes stops from 0 to 1: the line is made as long as they need.
  const [from, to] = [Math.min(0, stops[0].at), Math.max(1, stops[stops.length - 1].at)]
  let g: CanvasGradient
  if (turn) {
    const a = (Number(turn[1]) * Math.PI) / 180
    const [dx, dy] = [Math.sin(a), -Math.cos(a)]
    const long = Math.abs(w * dx) + Math.abs(h * dy)
    const at = (t: number) => [x + w / 2 + dx * long * (t - 0.5), y + h / 2 + dy * long * (t - 0.5)] as const
    g = ctx.createLinearGradient(...at(from), ...at(to))
  } else {
    const [r, cx, cy] = circle!.slice(1).map(Number)
    g = ctx.createRadialGradient(x + cx, y + cy, 0, x + cx, y + cy, r * to)
  }
  const start = turn ? from : 0
  for (const s of stops) g.addColorStop(Math.min(1, Math.max(0, (s.at - start) / (to - start))), s.color)
  return g
}

/** A layer's items, cut to its outline and laid over the page by its matrix. */
function paintLayer(ctx: CanvasRenderingContext2D, it: Layer, styles: Styles, images: Map<string, HTMLImageElement>) {
  ctx.save()
  ctx.translate(it.x, it.y)
  if (it.m) ctx.transform(...it.m)
  if (it.path && !it.tile && !it.soft) ctx.clip(new Path2D(it.path))
  paint(ctx, it.items, styles, images)
  if (it.tile || it.soft || it.fade) mask(ctx, it)
  ctx.restore()
}

/** Leaves of what's drawn on a canvas what a layer shows it through: its dots, its soft edges or its fading. */
function mask(ctx: CanvasRenderingContext2D, it: Layer) {
  const at = ctx.getTransform()
  const scale = Math.max(0.01, Math.hypot(at.a, at.b))
  const own = document.createElement('canvas')
  const g = own.getContext('2d')!
  ctx.globalCompositeOperation = 'destination-in'
  if (it.fade) {
    const [angle, from, solid, to, clear] = it.fade
    ctx.fillStyle = gradient(ctx, `linear-gradient(${angle}deg,rgba(0,0,0,${solid}) ${from * 100}%,rgba(0,0,0,${clear}) ${to * 100}%)`, { x: 0, y: 0, w: it.w, h: it.h })
    ctx.fillRect(0, 0, it.w, it.h)
  } else if (it.tile) {
    own.width = own.height = Math.max(1, Math.round(it.tile * scale))
    g.scale(own.width / it.tile, own.height / it.tile)
    g.fill(new Path2D(it.path))
    const dots = ctx.createPattern(own, 'repeat')!
    dots.setTransform(new DOMMatrix().scale(it.tile / own.width, it.tile / own.height))
    ctx.fillStyle = dots
    ctx.fillRect(0, 0, it.w, it.h)
  } else {
    // The outline drawn in by half of that far, then blurred out to it: as its own shadow, drawn off to the side.
    const soft = it.soft!
    own.width = ctx.canvas.width
    own.height = ctx.canvas.height
    const path = new Path2D(it.path)
    g.setTransform(at)
    g.fill(path)
    g.globalCompositeOperation = 'destination-out'
    g.lineWidth = soft
    g.stroke(path)
    const faded = document.createElement('canvas')
    faded.width = own.width
    faded.height = own.height
    const f = faded.getContext('2d')!
    f.shadowColor = '#000000'
    f.shadowBlur = (soft / 2) * scale
    f.shadowOffsetX = own.width * 2
    f.drawImage(own, -own.width * 2, 0)
    ctx.setTransform(1, 0, 0, 1, 0, 0)
    ctx.drawImage(faded, 0, 0)
    faded.width = faded.height = 0
  }
  own.width = own.height = 0
}

/** A layer that's see-through or blurred: drawn on a canvas of its own first, then all of it at once. */
function paintTogether(ctx: CanvasRenderingContext2D, it: Layer, styles: Styles, images: Map<string, HTMLImageElement>) {
  const { width, height } = ctx.canvas
  const own = document.createElement('canvas')
  own.width = width
  own.height = height
  const inner = own.getContext('2d')!
  inner.setTransform(ctx.getTransform())
  inner.textBaseline = ctx.textBaseline
  paintLayer(inner, it, styles, images)
  ctx.save()
  ctx.globalAlpha *= it.alpha ?? 1
  const t = ctx.getTransform()
  ctx.setTransform(1, 0, 0, 1, 0, 0)
  if (it.blur && it.fade) {
    // A reflection has colors of its own. Where a web view's canvas has no filters, it's sharp.
    if ('filter' in ctx) ctx.filter = `blur(${it.blur * Math.hypot(t.a, t.b)}px)`
    ctx.drawImage(own, 0, 0)
  } else if (it.blur) {
    // As its own shadow, drawn off to the side: not every web view's canvas has filters. It's all one color.
    ctx.shadowColor = colorOf(it.items) ?? '#000000'
    ctx.shadowBlur = 2 * it.blur * Math.hypot(t.a, t.b)
    ctx.shadowOffsetX = width * 2
    ctx.drawImage(own, -width * 2, 0)
  } else ctx.drawImage(own, 0, 0)
  ctx.restore()
  own.width = own.height = 0
}

function colorOf(items: PaintItem[]): string | undefined {
  for (const it of items) if (it.t === 'path') return it.fill ?? it.stroke
}

/** The box around what items draw, from the outlines and boxes they say. */
function extent(items: PaintItem[]): [number, number, number, number] {
  let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity]
  const add = (x: number, y: number) => {
    ;[x0, y0, x1, y1] = [Math.min(x0, x), Math.min(y0, y), Math.max(x1, x), Math.max(y1, y)]
  }
  for (const it of items) {
    if (it.t === 'line') {
      add(it.x1, it.y1)
      add(it.x2, it.y2)
    } else if (it.t === 'path') {
      const past = (it.sw ?? 0) * 2
      let [x, y] = [0, 0]
      for (const [, c, args] of it.d.matchAll(/([MLHVCQAZ])([^MLHVCQAZ]*)/g)) {
        const v = args.match(/-?[\d.]+(?:e-?\d+)?/g)?.map(Number) ?? []
        const step = c === 'A' ? 7 : c === 'H' || c === 'V' ? 1 : 2
        for (let i = 0; i + step <= v.length; i += step) {
          if (c === 'H') x = v[i]
          else if (c === 'V') y = v[i]
          else [x, y] = [v[i + step - 2], v[i + step - 1]]
          // (An arc can go on past its ends.)
          const reach = c === 'A' ? 2 * Math.max(v[i], v[i + 1]) : 0
          add(it.x + x - reach - past, it.y + y - reach - past)
          add(it.x + x + reach + past, it.y + y + reach + past)
        }
      }
    } else if (it.t === 'text') {
      add(it.x - 20, it.y - 400)
      add(it.x + it.w + 20, it.y + 200)
    } else {
      add(it.x, it.y)
      add(it.x + it.w, it.y + it.h)
    }
  }
  return x1 < x0 ? [0, 0, 0, 0] : [x0, y0, x1, y1]
}

/** A layer as a picture, and where it goes, for a PDF. */
export async function layerPicture(it: Layer, styles: Styles, load: (id: string) => Promise<string | undefined>): Promise<{ png: Uint8Array; x: number; y: number; w: number; h: number } | null> {
  const [x0, y0, x1, y1] = it.path ? [0, 0, it.w, it.h] : extent(it.items)
  const past = (it.blur ?? 0) * 3 + 1
  const m = new DOMMatrix(it.m)
  const corners = [[x0, y0], [x1, y0], [x0, y1], [x1, y1]].map(([x, y]) => m.transformPoint({ x, y }))
  const x = it.x + Math.min(...corners.map((p) => p.x)) - past
  const y = it.y + Math.min(...corners.map((p) => p.y)) - past
  const w = it.x + Math.max(...corners.map((p) => p.x)) + past - x
  const h = it.y + Math.max(...corners.map((p) => p.y)) + past - y
  if (!(w > 0 && h > 0 && w < 20000 && h < 20000)) return null
  const images = await pictures(it.items, load)
  // Blurred things need fewer pixels, and none more than a canvas can be.
  const scale = Math.min(it.blur ? 2 : 4, 4096 / Math.max(w, h))
  const canvas = document.createElement('canvas')
  canvas.width = Math.max(1, Math.ceil(w * scale))
  canvas.height = Math.max(1, Math.ceil(h * scale))
  try {
    const ctx = canvas.getContext('2d')!
    ctx.scale(scale, scale)
    ctx.translate(-x, -y)
    ctx.textBaseline = 'alphabetic'
    paint(ctx, [it], styles, images)
    const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/png'))
    return blob && { png: new Uint8Array(await blob.arrayBuffer()), x, y, w: canvas.width / scale, h: canvas.height / scale }
  } finally {
    canvas.width = canvas.height = 0
  }
}

function paint(ctx: CanvasRenderingContext2D, items: PaintItem[], styles: Styles, images: Map<string, HTMLImageElement>) {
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
        ctx.fillStyle = style.color
        ctx.save()
        ctx.translate(x, baseline)
        ctx.scale(scale, 1)
        drawShadows(ctx, style.shadows, ctx.getTransform().a / scale, () => ctx.fillText(it.text, 0, 0))
        if (style.outline) {
          ctx.strokeStyle = style.color
          ctx.lineWidth = style.outline
          ctx.strokeText(it.text, 0, 0)
        } else {
          ctx.fillText(it.text, 0, 0)
        }
        ctx.restore()
        const deco = style.decoration ?? ''
        if (deco.includes('underline') || deco.includes('line-through')) {
          const thick = Math.max(1, (ascent + descent) / 18)
          ctx.fillStyle = style.color
          if (deco.includes('underline')) ctx.fillRect(left, baseline + Math.max(1, descent * 0.35), width, thick)
          if (deco.includes('line-through')) ctx.fillRect(left, baseline - ascent * 0.32, width, thick)
        }
        ctx.textAlign = 'left'
        ctx.direction = 'ltr'
        break
      }
      case 'rect':
        if (it.fill) {
          ctx.fillStyle = it.fill.includes('gradient(') ? gradient(ctx, it.fill, it) : it.fill
          ctx.fillRect(it.x, it.y, it.w, it.h)
        }
        break
      case 'line': {
        ctx.save()
        ctx.strokeStyle = it.color
        ctx.lineWidth = it.w
        ctx.setLineDash(DASHES[it.dash ?? ''] ?? [])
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
        ctx.drawImage(img, it.x - l * iw, it.y - t * ih, iw, ih)
        ctx.restore()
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
          ctx.setLineDash(DASHES[it.dash ?? ''] ?? [])
          ctx.stroke(path)
        }
        ctx.restore()
        break
      }
      case 'group': {
        if (it.alpha !== undefined || it.blur || it.tile || it.soft || it.fade) {
          paintTogether(ctx, it, styles, images)
          break
        }
        if (it.path || it.m) {
          paintLayer(ctx, it, styles, images)
          break
        }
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
        paint(ctx, it.items, styles, images)
        ctx.restore()
        break
      }
    }
  }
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
