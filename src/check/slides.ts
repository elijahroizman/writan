// The layout check for a presentation. It reads what the engine drew (each slide's display
// list, laid out with the real fonts) and the shapes' boxes, so what it finds is what shows.

import { gradientAt, parseGradient } from '../engine/gradient'
import type { PaintItem } from '../engine/paint'
import type { Element, SlidesEngine } from '../engine/slides/engine'
import { grouped } from '../collab/agents/common'
import { BLACK, contrast, neededContrast, over, parseColor, type Rgba, WHITE } from './color'
import { firstFamily, fontPx, missingFont, replacementFont } from './fonts'
import { plainTitles } from './titles'
import { plural, type Problem } from './types'

interface Box {
  x: number
  y: number
  w: number
  h: number
}

/** A piece of text as drawn, in slide pixels. */
interface Run {
  frame: string | null
  /** Left edge and baseline, on the slide. */
  x: number
  y: number
  w: number
  ascent: number
  descent: number
  color: string
  font: string
  px: number
  bold: boolean
  text: string
  chars: number
  /** Inside a turned group, where boxes on the slide don't say where it is. */
  turned: boolean
  order: number
}

/** Something drawn under text: a color, or a picture (`null`), whose colors aren't known. */
interface Fill {
  /** Whether it's drawn at a point on the slide. */
  covers: (x: number, y: number) => boolean
  color: Rgba | null | ((x: number, y: number) => Rgba)
  order: number
}

/** Turns a point on the slide into the coordinates a group's items are drawn in. */
type ToLocal = (x: number, y: number) => [number, number]

/** The coordinates inside group `g`, which is drawn in `outer`'s: moved, then turned and flipped about its middle. */
function inside(outer: ToLocal, g: Extract<PaintItem, { t: 'group' }>): ToLocal {
  const a = (-(g.rot ?? 0) * Math.PI) / 180
  const [cos, sin] = [Math.cos(a), Math.sin(a)]
  return (x, y) => {
    const [ox, oy] = outer(x, y)
    const dx = ox - g.x - g.w / 2
    const dy = oy - g.y - g.h / 2
    const lx = dx * cos - dy * sin
    const ly = dx * sin + dy * cos
    return [(g.fh ? -lx : lx) + g.w / 2, (g.fv ? -ly : ly) + g.h / 2]
  }
}

let canvas: CanvasRenderingContext2D | null = null
const context = () => (canvas ??= document.createElement('canvas').getContext('2d'))

/** Whether an outline, filled as SVG fills it, covers a point. */
const inPath = (path: Path2D, x: number, y: number) => !!context()?.isPointInPath(path, x, y)

/** How far a run's letters reach above and below its baseline: less than its line, which has room to spare. */
function inkOf(run: Run): { up: number; down: number } {
  const ctx = context()
  if (!ctx) return { up: run.ascent, down: run.descent }
  ctx.font = run.font
  const m = ctx.measureText(run.text)
  return { up: m.actualBoundingBoxAscent, down: m.actualBoundingBoxDescent }
}

/** A shape as drawn: its box on the slide (before turning) and the text drawn in it. */
interface Frame {
  box: Box
  turned: boolean
  runs: Run[]
}

interface Drawn {
  runs: Run[]
  fills: Fill[]
  frames: Map<string, Frame>
}

/** Frames carry their shape's id; the engine numbers paragraphs `p0`, `p1`… for animations. */
const isFrameId = (id: string | undefined): id is string => !!id && /^\d+$/.test(id)

function drawn(e: SlidesEngine, index: number): Drawn {
  const items = e.paintItems(index)
  const out: Drawn = { runs: [], fills: [], frames: new Map() }
  let order = 0
  /** `shows` is where on the slide what's in a group shows, when an outline cuts some of it off. */
  const walk = (list: PaintItem[], ox: number, oy: number, local: ToLocal, frame: string | null, turned: boolean, shows?: (x: number, y: number) => boolean) => {
    const boxFill = (b: Box, color: Fill['color']) => {
      const covers = (px: number, py: number) => {
        const [x, y] = local(px, py)
        return x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h && (!shows || shows(px, py))
      }
      out.fills.push({ covers, color, order })
    }
    for (const it of list) {
      order++
      switch (it.t) {
        case 'text': {
          const s = e.styles.style(it.s)
          if (!s) break
          const run: Run = {
            frame,
            x: ox + it.x,
            y: oy + it.y - (s.style.shift ?? 0),
            w: it.w,
            ascent: s.ascent,
            descent: s.descent,
            color: s.style.color,
            font: s.style.font,
            px: fontPx(s.style.font) ?? 16,
            bold: /^(?:italic )?bold /.test(s.style.font),
            text: it.text,
            chars: it.text.replace(/\s/g, '').length,
            turned,
            order,
          }
          if (!run.chars) break
          out.runs.push(run)
          if (frame) out.frames.get(frame)?.runs.push(run)
          break
        }
        case 'rect':
          if (it.fill) {
            const g = parseGradient(it.fill, it.w, it.h)
            boxFill(
              it,
              g
                ? (px, py) => {
                    const [x, y] = local(px, py)
                    const [r, green, b, a] = gradientAt(g, x - it.x, y - it.y)
                    return { r, g: green, b, a }
                  }
                : parseColor(it.fill),
            )
          }
          break
        case 'path': {
          // An equation's glyphs are ink, not something under it.
          if (!it.fill || it.fill === 'none' || it.ink) break
          const path = new Path2D(it.d)
          const covers = (px: number, py: number) => {
            const [x, y] = local(px, py)
            return inPath(path, x - it.x, y - it.y) && (!shows || shows(px, py))
          }
          out.fills.push({ covers, color: parseColor(it.fill), order })
          break
        }
        case 'image':
          boxFill(it, null)
          break
        case 'group': {
          // A shadow, glow or reflection is a copy of what's there, not more of it.
          if (it.tint || it.fade) break
          const x = ox + it.x
          const y = oy + it.y
          const box = { x, y, w: it.w, h: it.h }
          const own = isFrameId(it.id) ? it.id : null
          if (own) out.frames.set(own, { box, turned: turned || !!it.rot, runs: [] })
          // A line filled with a gradient is a line, which isn't counted as under text.
          if (it.line) break
          const within = inside(local, it)
          let cut = shows
          if (it.path) {
            const path = new Path2D(it.path)
            const once = (v: number) => (it.tile ? ((v % it.tile) + it.tile) % it.tile : v)
            cut = (px, py) => {
              const [lx, ly] = within(px, py)
              return inPath(path, once(lx), once(ly)) && (!shows || shows(px, py))
            }
          }
          walk(it.items, x, y, within, own ?? frame, turned || !!it.rot || !!it.fh || !!it.fv, cut)
          break
        }
      }
    }
  }
  walk(items, 0, 0, (x, y) => [x, y], null, false)
  return out
}

const elementsOf = (e: SlidesEngine, i: number) => JSON.parse(e.doc.elements(i)) as Element[]

function flatElements(els: Element[]): Element[] {
  const out: Element[] = []
  const walk = (list: Element[]) => {
    for (const el of list) {
      out.push(el)
      if (el.children) walk(el.children)
    }
  }
  walk(els)
  return out
}

const r = Math.round
const named = (el: Element | undefined, id: string) => (el?.name ? `“${el.name}”` : `shape ${id}`)
const isTitle = (el: Element) => el.placeholder === 'title' || el.placeholder === 'ctrTitle'
/** Footers, dates and slide numbers sit where the layout puts them; nothing lines up with them on purpose. */
const isChrome = (el: Element) => el.placeholder === 'dt' || el.placeholder === 'ftr' || el.placeholder === 'sldNum'

/** Picks shapes on slide `i`, as clicking them does. */
function pick(e: SlidesEngine, i: number, ids: string[]) {
  if (e.state.active !== i) e.run({ cmd: 'setActive', index: i })
  if (e.state.editing) e.run({ cmd: 'endEdit' })
  e.run({ cmd: 'selectFrames', ids: ids.map(Number) })
}

/** How far a frame's text runs past its box, side by side: positive is past it. */
function spill(f: Frame): { top: number; bottom: number; left: number; right: number } | null {
  if (!f.runs.length) return null
  let top = Infinity
  let bottom = -Infinity
  let left = Infinity
  let right = -Infinity
  for (const run of f.runs) {
    top = Math.min(top, run.y - run.ascent)
    bottom = Math.max(bottom, run.y + run.descent)
    left = Math.min(left, run.x)
    right = Math.max(right, run.x + run.w)
  }
  const { x, y, w, h } = f.box
  return { top: y - top, bottom: bottom - (y + h), left: x - left, right: right - (x + w) }
}

/** The color under a point of `run` (its middle unless given), from what was drawn before it; null over a picture. */
function background(run: Run, fills: Fill[], px = run.x + run.w / 2, py = run.y - run.ascent / 2): Rgba | null {
  let color: Rgba | null = WHITE
  for (const f of fills) {
    if (f.order > run.order) break
    if (!f.covers(px, py)) continue
    const c = typeof f.color === 'function' ? f.color(px, py) : f.color
    if (!c) color = null
    else if (c.a >= 0.999) color = c
    else if (color) color = over(c, color)
  }
  return color
}

/** The different colors under a run's letters, a point every 2 pixels, so a thin line behind them counts too; null when some of them are over a picture. */
function backgrounds(run: Run, fills: Fill[]): Rgba[] | null {
  const found = new Map<string, Rgba>()
  const before = fills.filter((f) => f.order < run.order)
  const { up, down } = inkOf(run)
  for (let y = run.y - up; y <= run.y + down; y += 2) {
    for (let x = run.x; x <= run.x + run.w; x += 2) {
      const c = background(run, before, x, y)
      if (!c) return null
      found.set(`${c.r},${c.g},${c.b}`, c)
    }
  }
  return [...found.values()]
}

export function checkSlides(e: SlidesEngine): Problem[] {
  const problems: Problem[] = []
  const titles: { slide: number; el: Element }[] = []
  /** Characters of text in each font family, and where it's used. */
  const families = new Map<string, { chars: number; places: { slide: number; frame: string }[] }>()
  const allowed = new Set([e.theme.heading, e.theme.body].filter(Boolean).map((f) => f.toLowerCase()))

  e.slides.forEach((_, i) => {
    const slide = `Slide ${i + 1}`
    const els = elementsOf(e, i)
    const all = new Map(flatElements(els).map((el) => [el.id, el]))
    const d = drawn(e, i)
    const fills = d.fills.sort((a, b) => a.order - b.order)

    for (const el of els) if (isTitle(el)) titles.push({ slide: i, el })

    for (const [id, frame] of d.frames) {
      const el = all.get(id)
      if (!el || el.mathTag) continue

      // Text past its box.
      const s = el.type === 'text' || el.type === 'shape' ? spill(frame) : null
      if (s) {
        const line = Math.max(...frame.runs.map((run) => run.ascent + run.descent))
        const tolerance = Math.max(2, line * 0.25)
        const down = Math.max(s.bottom, s.top)
        const across = Math.max(s.left, s.right)
        if (down > tolerance || across > tolerance) {
          const name = named(el, id)
          const past = down > tolerance ? `${r(down)} px past the ${s.bottom >= s.top ? 'bottom' : 'top'}` : `${r(across)} px past the ${s.right >= s.left ? 'right' : 'left'} side`
          const grow = down > tolerance && across <= tolerance && s.top <= tolerance && !el.rotation && el.y + el.height + down + 4 <= e.height
          problems.push({
            id: `overflow:${i + 1}:${id}`,
            kind: 'overflow',
            where: slide,
            text: `The text in ${name} runs ${past} of its box.`,
            fix: grow ? 'Make the box taller' : 'Shrink the text to fit',
            place: { slide: i, shape: id },
            apply: () => (grow ? growBox(e, i, el, down) : shrinkToFit(e, i, id)),
          })
        }
      }

      // Hard to read on what's behind it.
      if (!frame.turned) {
        let worst: { ratio: number; needed: number; run: Run } | null = null
        for (const run of frame.runs) {
          if (run.turned) continue
          const ink = parseColor(run.color)
          const under = background(run, fills)
          if (!ink || !under) continue
          const ratio = contrast(over(ink, under), under)
          const needed = neededContrast(run.px, run.bold)
          if (ratio < needed && (!worst || ratio / needed < worst.ratio / worst.needed)) worst = { ratio, needed, run }
        }
        if (worst) {
          // Black or white, whichever reads well on everything behind the shape's text: the fix
          // colors all of it, so none of it may read worse than it does now. Text over both light
          // and dark gets no fix, and nor does text where what's behind some of it isn't known.
          const inks = frame.runs.map((run) => {
            const ink = parseColor(run.color)
            const unders = run.turned || !ink ? null : backgrounds(run, fills)
            return unders && ink ? unders.map((under) => ({ under, needed: Math.max(neededContrast(run.px, run.bold), contrast(over(ink, under), under)) })) : null
          })
          const reads = (c: Rgba) => inks.every((spots) => spots !== null && spots.every((s) => contrast(c, s.under) >= s.needed))
          const to = reads(BLACK) ? '#000000' : reads(WHITE) ? '#FFFFFF' : null
          const why = to ? '' : inks.includes(null) ? ' Part of it is over a picture or a gradient, so Writan can’t pick a color for it.' : ' Neither black nor white is easy to read on everything behind it, so move the text or change what’s behind it.'
          problems.push({
            id: `contrast:${i + 1}:${id}`,
            kind: 'contrast',
            where: slide,
            text: `The text in ${named(el, id)} is hard to read on its background: its contrast is ${worst.ratio.toFixed(1)} to 1, and ${worst.needed} to 1 is easy to read.${why}`,
            fix: to ? (to === '#000000' ? 'Make the text black' : 'Make the text white') : undefined,
            place: { slide: i, shape: id },
            apply: to
              ? () => {
                  pick(e, i, [id])
                  e.run({ cmd: 'textStyle', patch: { color: to } })
                }
              : undefined,
          })
        }
      }

      // Fonts, for mixed and missing fonts after every slide is read.
      for (const run of frame.runs) {
        const family = firstFamily(run.font)
        // A bullet is drawn in its own font, which isn't the text's.
        if (!family || !/[\p{L}\p{N}]/u.test(run.text)) continue
        const use = families.get(family) ?? { chars: 0, places: [] }
        use.chars += run.chars
        if (!use.places.some((p) => p.slide === i && p.frame === id)) use.places.push({ slide: i, frame: id })
        families.set(family, use)
      }
    }

    problems.push(...nearlyAligned(e, i, els))
  })

  // A layout puts its title where its design wants it: only titles on the same one should match.
  const onLayout = new Map<string | null, typeof titles>()
  for (const t of titles) {
    const layout = e.slides[t.slide].layout
    onLayout.set(layout, [...(onLayout.get(layout) ?? []), t])
  }
  for (const same of onLayout.values()) problems.push(...movingTitles(e, same), ...titleSizes(e, same))
  problems.push(...plainTitles(e))

  // Fonts the theme doesn't name, used for a little of the text.
  const total = [...families.values()].reduce((n, u) => n + u.chars, 0)
  const main = [...families.entries()].sort((a, b) => b[1].chars - a[1].chars)[0]?.[0]
  for (const [family, use] of families) {
    const key = family.toLowerCase()
    if (missingFont(family)) {
      const to = replacementFont(family)
      const slides = [...new Set(use.places.map((p) => p.slide + 1))]
      problems.push({
        id: `missing-font:${family}`,
        kind: 'missing-font',
        where: slides.length === 1 ? `Slide ${slides[0]}` : `${plural(slides.length, 'slide')}`,
        text: `${family} isn’t on this computer, so its text shows in another font here and may break into lines differently.`,
        fix: `Use ${to}`,
        place: { slide: use.places[0].slide, shape: use.places[0].frame },
        apply: () => setFont(e, use.places, to),
      })
      continue
    }
    if (allowed.has(key) || !main || family === main || use.chars > total * 0.2 || /mono|courier|consolas|menlo|code/i.test(family)) continue
    for (const place of use.places) {
      const el = flatElements(elementsOf(e, place.slide)).find((x) => x.id === place.frame)
      if (!el) continue
      const to = isTitle(el) && e.theme.heading ? e.theme.heading : e.theme.body || main
      problems.push({
        id: `mixed-font:${place.slide + 1}:${place.frame}`,
        kind: 'mixed-font',
        where: `Slide ${place.slide + 1}`,
        text: `${named(el, place.frame)} is in ${family}, and the rest of the presentation uses ${to}.`,
        fix: `Use ${to}`,
        place: { slide: place.slide, shape: place.frame },
        apply: () => setFont(e, [place], to),
      })
    }
  }
  // In slide order; problems found across the deck come after each slide's own.
  const slideOf = (p: Problem) => ('slide' in p.place ? p.place.slide : 0)
  return problems.map((p, n) => ({ p, n })).sort((a, b) => slideOf(a.p) - slideOf(b.p) || a.n - b.n).map(({ p }) => p)
}

function setFont(e: SlidesEngine, places: { slide: number; frame: string }[], family: string) {
  grouped(e, () => {
    for (const p of places) {
      pick(e, p.slide, [p.frame])
      e.run({ cmd: 'textStyle', patch: { fontFamily: family } })
    }
  })
}

function growBox(e: SlidesEngine, i: number, el: Element, by: number) {
  pick(e, i, [el.id])
  e.run({ cmd: 'setBox', id: Number(el.id), x: el.x, y: el.y, w: el.width, h: Math.ceil(el.height + by + 4), rot: el.rotation })
}

/** Makes the text one size smaller at a time until it fits its box, down to 8 pt. */
function shrinkToFit(e: SlidesEngine, i: number, id: string) {
  const fits = () => {
    const f = drawn(e, i).frames.get(id)
    const s = f && spill(f)
    return !s || Math.max(s.top, s.bottom, s.left, s.right) <= 0.5
  }
  const sizeOf = () => flatElements(elementsOf(e, i)).find((x) => x.id === id)?.textStyle?.fontSize ?? 18
  grouped(e, () => {
    pick(e, i, [id])
    for (let size = Math.floor(sizeOf()) - 1, n = 0; size >= 8 && n < 40 && !fits(); size--, n++) {
      e.run({ cmd: 'textStyle', patch: { fontSize: size } })
    }
  })
}

/** Shapes a few pixels off lining up with another, which reads as a mistake. */
function nearlyAligned(e: SlidesEngine, i: number, els: Element[]): Problem[] {
  const out: Problem[] = []
  const pairs = new Set<string>()
  const area = e.width * e.height
  const shapes = els.filter((el) => !isChrome(el) && !el.rotation && el.width * el.height < area * 0.8 && el.width > 0 && el.height > 0)
  const edges = (el: Element) => ({
    x: [
      ['left edge', el.x],
      ['middle', el.x + el.width / 2],
      ['right edge', el.x + el.width],
    ] as const,
    y: [
      ['top', el.y],
      ['middle', el.y + el.height / 2],
      ['bottom', el.y + el.height],
    ] as const,
  })
  for (const [n, a] of shapes.entries()) {
    for (const axis of ['x', 'y'] as const) {
      let best: { by: number; edge: string; other: Element } | null = null
      let lined = false
      for (const [m, b] of shapes.entries()) {
        // Two shapes where their layout puts them are placed as its design wants.
        if (m === n || (a.fromLayout && b.fromLayout)) continue
        const ea = edges(a)[axis]
        const eb = edges(b)[axis]
        for (let k = 0; k < 3; k++) {
          const by = eb[k][1] - ea[k][1]
          if (Math.abs(by) < 0.5) lined = true
          else if (Math.abs(by) <= 4 && (!best || Math.abs(by) < Math.abs(best.by))) best = { by, edge: ea[k][0], other: b }
        }
      }
      // A shape already lined up with something on this side is placed on purpose; one of each
      // nearly lined-up pair is enough.
      if (!best || lined) continue
      const { by, edge, other } = best
      const pair = [a.id, other.id].sort().join('-') + axis
      if (pairs.has(pair)) continue
      pairs.add(pair)
      const way = axis === 'x' ? (by > 0 ? 'left of' : 'right of') : by > 0 ? 'above' : 'below'
      out.push({
        id: `near-align:${i + 1}:${a.id}:${axis}`,
        kind: 'near-align',
        where: `Slide ${i + 1}`,
        text: `${named(a, a.id)} is ${plural(Math.max(1, r(Math.abs(by))), 'pixel')} ${way} lining up its ${edge} with ${named(other, other.id)}.`,
        fix: 'Line it up',
        place: { slide: i, shape: a.id },
        apply: () => {
          pick(e, i, [a.id])
          e.run({ cmd: 'moveFrames', ids: [Number(a.id)], dx: axis === 'x' ? by : 0, dy: axis === 'y' ? by : 0 })
        },
      })
    }
  }
  return out.slice(0, 6)
}

/** The box most slides' titles share, when most do. */
function commonBox(titles: { el: Element }[]): Box | null {
  if (titles.length < 3) return null
  const counts = new Map<string, { n: number; box: Box }>()
  for (const { el } of titles) {
    const key = `${r(el.x)},${r(el.y)},${r(el.width)},${r(el.height)}`
    const c = counts.get(key) ?? { n: 0, box: { x: el.x, y: el.y, w: el.width, h: el.height } }
    c.n++
    counts.set(key, c)
  }
  const best = [...counts.values()].sort((a, b) => b.n - a.n)[0]
  return best && best.n >= 2 && best.n * 2 > titles.length ? best.box : null
}

/** Titles that sit somewhere else than on the layout's other slides, so they jump when the slide changes. */
function movingTitles(e: SlidesEngine, all: { slide: number; el: Element }[]): Problem[] {
  const titles = all.filter((t) => t.el.placeholder === 'title')
  const box = commonBox(titles)
  if (!box) return []
  const out: Problem[] = []
  for (const { slide, el } of titles) {
    const dx = el.x - box.x
    const dy = el.y - box.y
    const dw = el.width - box.w
    const dh = el.height - box.h
    if (Math.max(Math.abs(dx), Math.abs(dy), Math.abs(dw), Math.abs(dh)) < 1.5) continue
    const moves = [Math.abs(dy) >= 1.5 && `${r(Math.abs(dy))} px ${dy > 0 ? 'lower' : 'higher'}`, Math.abs(dx) >= 1.5 && `${r(Math.abs(dx))} px further ${dx > 0 ? 'right' : 'left'}`].filter(Boolean)
    out.push({
      id: `title-moves:${slide + 1}:${el.id}`,
      kind: 'title-moves',
      where: `Slide ${slide + 1}`,
      text: moves.length ? `The title is ${moves.join(' and ')} than on the other slides, so it jumps when the slide changes.` : 'The title’s box is a different size than on the other slides, so its text can jump when the slide changes.',
      fix: 'Line it up with the others',
      place: { slide, shape: el.id },
      apply: () => {
        pick(e, slide, [el.id])
        e.run({ cmd: 'setBox', id: Number(el.id), x: box.x, y: box.y, w: box.w, h: box.h, rot: el.rotation })
      },
    })
  }
  return out
}

/** Titles in another size than most of the layout's titles. */
function titleSizes(e: SlidesEngine, all: { slide: number; el: Element }[]): Problem[] {
  const titles = all.filter((t) => t.el.placeholder === 'title' && t.el.textStyle?.fontSize && t.el.text.trim())
  if (titles.length < 3) return []
  const counts = new Map<number, number>()
  for (const t of titles) counts.set(t.el.textStyle!.fontSize!, (counts.get(t.el.textStyle!.fontSize!) ?? 0) + 1)
  const [size, n] = [...counts.entries()].sort((a, b) => b[1] - a[1])[0]
  if (n < 2 || n * 2 <= titles.length) return []
  return titles
    .filter((t) => Math.abs(t.el.textStyle!.fontSize! - size) >= 1)
    .map(({ slide, el }) => ({
      id: `mixed-size:${slide + 1}:${el.id}`,
      kind: 'mixed-size' as const,
      where: `Slide ${slide + 1}`,
      text: `The title is ${el.textStyle!.fontSize} pt, and the other slides’ titles are ${size} pt.`,
      fix: `Make it ${size} pt`,
      place: { slide, shape: el.id },
      apply: () => {
        pick(e, slide, [el.id])
        e.run({ cmd: 'textStyle', patch: { fontSize: size } })
      },
    }))
}
