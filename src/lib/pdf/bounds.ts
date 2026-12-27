// What of a drawing shows in part of it: which of a sheet's items are on one of its pages.

import type { PaintItem, StyleSheet } from '../../engine/paint'

/** The color the engine draws gridlines in (crates/office-sheets/src/view/gridlines.rs). */
const GRIDLINE = '#e1e1e1'

export type PdfPaintItem =
  | Exclude<PaintItem, { t: 'text' | 'group' }>
  | (Extract<PaintItem, { t: 'text' }> & { invisible?: boolean })
  | (Omit<Extract<PaintItem, { t: 'group' }>, 'items'> & { items: PdfPaintItem[] })

export function itemBounds(item: Exclude<PdfPaintItem, { t: 'text' }>): Box {
  switch (item.t) {
    case 'rect':
    case 'image':
    case 'tile':
      return [item.x, item.y, item.x + item.w, item.y + item.h]
    case 'group': {
      const pad = item.rot ? Math.hypot(item.w, item.h) * 0.5 : 0
      return [item.x - pad, item.y - pad, item.x + item.w + pad, item.y + item.h + pad]
    }
    case 'line':
      return [
        Math.min(item.x1, item.x2) - item.w, Math.min(item.y1, item.y2) - item.w,
        Math.max(item.x1, item.x2) + item.w, Math.max(item.y1, item.y2) + item.w,
      ]
    case 'path': {
      const nums = item.d.match(/-?\d+(?:\.\d+)?/g)
      const hasRel = /[mlhvcsqt]/.test(item.d)
      const radius = !nums?.length
        ? 64
        : hasRel
          ? nums.reduce((acc, n) => acc + Math.abs(Number(n)), 24)
          : Math.max(24, ...nums.map((n) => Math.abs(Number(n))))
      return [item.x - radius, item.y - radius, item.x + radius, item.y + radius]
    }
  }
}

type AffineTransform = [number, number, number, number, number, number]

function thenLocal(parent: AffineTransform, child: AffineTransform): AffineTransform {
  const [a, b, c, d, e, f] = parent
  const [g, h, i, j, k, l] = child
  return [a * g + c * h, b * g + d * h, a * i + c * j, b * i + d * j, a * k + c * l + e, b * k + d * l + f]
}

const IDENTITY: AffineTransform = [1, 0, 0, 1, 0, 0]

function translateTransform(x: number, y: number): AffineTransform {
  return [1, 0, 0, 1, x, y]
}

function groupTransform(item: Extract<PdfPaintItem, { t: 'group' }>): AffineTransform {
  const degrees = ((item.rot ?? 0) * Math.PI) / 180
  const sin = Math.sin(degrees)
  const cos = Math.cos(degrees)
  let transform = thenLocal(translateTransform(item.x + item.w / 2, item.y + item.h / 2), [cos, sin, -sin, cos, 0, 0])
  transform = thenLocal(transform, [item.fh ? -1 : 1, 0, 0, item.fv ? -1 : 1, 0, 0])
  return thenLocal(transform, translateTransform(-item.w / 2, -item.h / 2))
}

type Point = [number, number]
export type Box = [number, number, number, number]

function applyTransform(t: AffineTransform, x: number, y: number): Point {
  return [t[0] * x + t[2] * y + t[4], t[1] * x + t[3] * y + t[5]]
}

/** The box `[x0, y0, x1, y1]` in `t`'s local space, as a page-space quadrilateral. */
function transformedRect(t: AffineTransform, [x0, y0, x1, y1]: Box): Point[] {
  return [applyTransform(t, x0, y0), applyTransform(t, x1, y0), applyTransform(t, x1, y1), applyTransform(t, x0, y1)]
}

function doubledArea(polygon: readonly Point[]): number {
  let sum = 0
  for (let i = 0; i < polygon.length; i++) {
    const [x0, y0] = polygon[i]
    const [x1, y1] = polygon[(i + 1) % polygon.length]
    sum += x0 * y1 - x1 * y0
  }
  return sum
}

/** Sutherland–Hodgman: the part of `subject` inside the convex polygon `clip`, either winding. */
function clipPolygon(subject: readonly Point[], clip: readonly Point[]): Point[] {
  const sign = Math.sign(doubledArea(clip))
  if (!sign) return []
  let out = subject.slice()
  for (let i = 0; i < clip.length && out.length; i++) {
    const [ax, ay] = clip[i]
    const [bx, by] = clip[(i + 1) % clip.length]
    const side = ([x, y]: Point) => sign * ((bx - ax) * (y - ay) - (by - ay) * (x - ax))
    const input = out
    out = []
    for (let j = 0; j < input.length; j++) {
      const p = input[j]
      const q = input[(j + 1) % input.length]
      const sp = side(p)
      const sq = side(q)
      if (sp >= 0) out.push(p)
      if ((sp >= 0) !== (sq >= 0)) {
        const t = sp / (sp - sq)
        out.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t])
      }
    }
  }
  return out
}

/** Whether two convex polygons share some area, not just an edge or a corner. */
function overlaps(subject: readonly Point[], region: readonly Point[]): boolean {
  return region.length >= 3 && Math.abs(doubledArea(clipPolygon(subject, region))) > 1e-6
}

const DECORATION_LINES: ReadonlyArray<[string, number]> = [['underline', 0.115], ['line-through', -0.28], ['overline', -0.78]]

/**
 * A box, as `[x0, y0, x1, y1]` in the run's local space, that holds everything a text run can
 * paint, with room to spare. It starts from the font's line box and the decoration lines
 * `draw_decoration` in crates/office-pdf/src/writer.rs strokes, some of which fall outside the line
 * box. Italic overhangs, swashes, stacked accents and tall fallback glyphs can reach past those, so
 * the box grows by at least one font size on every side. Null when the style isn't known.
 */
function textPaintBounds(item: Extract<PdfPaintItem, { t: 'text' }>, styleSheet: Pick<StyleSheet, 'style'>): Box | null {
  const resolved = styleSheet.style(item.s)
  if (!resolved) return null
  const match = /(\d+(?:\.\d+)?)(px|pt)\b/.exec(resolved.style.font)
  const size = match ? Number(match[1]) * (match[2] === 'pt' ? 4 / 3 : 1) : 16
  const baseline = item.y - (resolved.style.shift ?? 0)
  const right = item.x + (item.w > 0 ? item.w : Math.max(1, item.text.length) * size)
  let top = baseline - resolved.ascent
  let bottom = baseline + resolved.descent
  const tokens = resolved.style.decoration?.split(/\s+/) ?? []
  const lines = DECORATION_LINES.filter(([kind]) => tokens.includes(kind)).map(([, at]) => baseline + size * at)
  if (lines.length) {
    const thickness = Math.max(size / 16, 0.4)
    const extra = tokens.includes('double') ? 1.8 * thickness : 0
    // A wavy line bends one thickness off its baseline, and every stroke is half its width wider.
    const reach = 1.5 * thickness + 1
    top = Math.min(top, Math.min(...lines) - reach)
    bottom = Math.max(bottom, Math.max(...lines) + extra + reach)
  }
  const margin = Math.max(size, resolved.ascent + resolved.descent, 4)
  return [Math.min(item.x, right) - margin, top - margin, Math.max(item.x, right) + margin, bottom + margin]
}

/**
 * The group's items with text left out where it can't paint in `region`, the page slice narrowed
 * by the clip of every group above, in page space. A line set well above or below its cell's clip,
 * as in a bottom-aligned merged cell taller than its rows, paints nowhere, so PDFium shouldn't find
 * it on that page. The test is loose on purpose (`textPaintBounds`): a run is left out only when
 * nothing it could paint can reach the region, so a line near a break may stay on both pages.
 */
function filterTextToRegion(items: readonly PdfPaintItem[], region: readonly Point[], transform: AffineTransform, styleSheet: Pick<StyleSheet, 'style'>): PdfPaintItem[] {
  const out: PdfPaintItem[] = []
  for (const item of items) {
    if (item.t === 'text') {
      const bounds = textPaintBounds(item, styleSheet)
      if (!bounds || overlaps(transformedRect(transform, bounds), region)) out.push(item)
      continue
    }
    if (item.t === 'group') {
      const inner = thenLocal(transform, groupTransform(item))
      const clipped = item.clip ? clipPolygon(region, transformedRect(inner, [0, 0, item.w, item.h])) : region
      out.push({ ...item, items: filterTextToRegion(item.items, clipped, inner, styleSheet) })
      continue
    }
    out.push(item)
  }
  return out
}

export const overlapsBox = (a: Box, b: Box) => a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]

/**
 * A sheet's items that show on the page with `box` of the sheet. Text in a cell that crosses the
 * page's edge is left out where it cannot paint, counting the clip of each group it sits in.
 */
export function itemsOnPage(items: readonly PdfPaintItem[], box: Box, styleSheet: Pick<StyleSheet, 'style'>): PdfPaintItem[] {
  const [x0, y0, x1, y1] = box
  const region: Point[] = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
  const out: PdfPaintItem[] = []
  for (const item of items) {
    if (item.t === 'text') {
      out.push(...filterTextToRegion([item], region, IDENTITY, styleSheet))
      continue
    }
    const bounds = itemBounds(item)
    if (!overlapsBox(bounds, box)) continue
    const inside = bounds[0] >= x0 && bounds[1] >= y0 && bounds[2] <= x1 && bounds[3] <= y1
    if (item.t !== 'group' || inside) {
      out.push(item)
      continue
    }
    const [group] = filterTextToRegion([item], region, IDENTITY, styleSheet)
    if (group.t === 'group' && group.items.length) out.push(group)
  }
  return out
}

/** Whether a page has more than gridlines and white cells. Lines on its edge belong to the next page. */
export function hasInk(items: readonly PdfPaintItem[], [x0, y0, x1, y1]: Box): boolean {
  const inner: Box = [x0 + 2, y0 + 2, x1 - 2, y1 - 2]
  return items.some((item) => {
    if (item.t === 'text') return true
    // A cell's clip goes on over the empty cells beside it, which its text may not reach. As in
    // `print_page` (crates/office-sheets/src/view/print.rs), so both ways to a PDF have the same pages.
    if (item.t === 'group' && item.clip && !item.rot && item.items.every((p) => p.t === 'text')) {
      const [left, right, lean] = [item.x, item.x + item.w, item.h * 0.25]
      return item.items.some((p) => p.t === 'text' && overlapsBox([Math.max(left, left + p.x - lean), item.y, Math.min(right, left + p.x + p.w + lean), item.y + item.h], [x0, y0, x1, y1]))
    }
    if (item.t === 'line' && item.color === GRIDLINE) return false
    if (item.t === 'rect' && (!item.fill || item.fill === '#ffffff')) return false
    return overlapsBox(itemBounds(item), inner)
  })
}
