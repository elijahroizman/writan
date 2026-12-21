// view_document's screenshots: when the slide, page or cells an agent asks for are on screen in
// Writan's window, it gets a screenshot of just that part (lib/capture.ts), as people see it.
// Otherwise view_document draws it from the layout (slides.ts, word.ts, sheets.ts).

import { HEAD_H, HEAD_W, type SheetsEngine } from '../../engine/sheets/engine'
import type { Element as Shape, SlidesEngine } from '../../engine/slides/engine'
import type { WordEngine } from '../../engine/word/engine'
import { canScreenshot, capture, type Area } from '../../lib/capture'
import { useWorkspace } from '../../state/workspace'
import { engineOf } from '../session'
import { type Answer, type Args, canvasPicture, int, num, str } from './common'
import { mark } from './picture'
import { chartAt, rangeOf, refName, sheetIndex } from './sheets'
import { findShape, slideIndex } from './slides'

/** Other people's carets, boxes and name tags aren't part of the document. */
const PRESENCE = '.peer-caret, .peer-box, .peer-sel, .peer-tags, .peer-dots'

/** The tab's view, when it's the one showing. */
function viewOf(tab: string): HTMLElement | null {
  if (!canScreenshot || document.hidden || document.querySelector('.modal-backdrop')) return null
  const ws = useWorkspace.getState()
  if (ws.activeId !== tab) return null
  return document.querySelector<HTMLElement>(`.views [data-report-tab="${CSS.escape(tab)}"][data-active="true"]`)
}

/** How much of `a` is inside `within`, from 0 to 1. */
function share(a: Area, within: Area): number {
  const w = Math.min(a.x + a.width, within.x + within.width) - Math.max(a.x, within.x)
  const h = Math.min(a.y + a.height, within.y + within.height) - Math.max(a.y, within.y)
  return w > 0 && h > 0 ? (w * h) / (a.width * a.height) : 0
}

const windowArea = (): Area => ({ x: 0, y: 0, width: window.innerWidth, height: window.innerHeight })
const areaOf = (el: Element | DOMRect): Area => {
  const r = el instanceof DOMRect ? el : el.getBoundingClientRect()
  return { x: r.x, y: r.y, width: r.width, height: r.height }
}
const within = (a: Area, b: Area): Area => {
  const x = Math.max(a.x, b.x)
  const y = Math.max(a.y, b.y)
  return { x, y, width: Math.max(0, Math.min(a.x + a.width, b.x + b.width) - x), height: Math.max(0, Math.min(a.y + a.height, b.y + b.height) - y) }
}

const SCREENSHOT = 'A screenshot of Writan’s window, as people see it.'

/** The part of a scrolling box its content shows in: without its scroll bars. */
function clientArea(el: Element): Area {
  const r = el.getBoundingClientRect()
  return { x: r.x + el.clientLeft, y: r.y + el.clientTop, width: el.clientWidth, height: el.clientHeight }
}

/** The nearest box around `el` that scrolls, or the view. */
function scrollerOf(el: Element, view: HTMLElement): Element {
  for (let at = el.parentElement; at && at !== view; at = at.parentElement) {
    const { overflowX, overflowY } = getComputedStyle(at)
    if (/(auto|scroll)/.test(overflowX + overflowY)) return at
  }
  return view
}

/** `a` is all inside `b`, give or take a pixel. */
const inside = (a: Area, b: Area) => a.x >= b.x - 1 && a.y >= b.y - 1 && a.x + a.width <= b.x + b.width + 1 && a.y + a.height <= b.y + b.height + 1

const sameArea = (a: Area, b: Area) => Math.abs(a.x - b.x) < 0.5 && Math.abs(a.y - b.y) < 0.5 && Math.abs(a.width - b.width) < 0.5 && Math.abs(a.height - b.height) < 0.5

/** Where the part is on screen, and what the window shows (which tab, slide or sheet). */
interface Found {
  area: Area
  shows: string
}

/**
 * A screenshot of what `locate` finds. Null when it moved or something else came on screen while
 * the picture was taken (another tab, slide or sheet, or scrolling): then the drawing is right.
 */
async function steady(tab: string, locate: () => Found | null, maxWidth: number): Promise<HTMLCanvasElement | null> {
  const before = locate()
  if (!before) return null
  const canvas = await capture(before.area, { maxWidth, hide: PRESENCE })
  const after = viewOf(tab) ? locate() : null
  if (after && after.shows === before.shows && sameArea(after.area, before.area)) return canvas
  canvas.width = canvas.height = 0
  return null
}

/**
 * view_document as a screenshot, when what it asks for is on screen. `null` when it isn't, or
 * the window can't be pictured: then view_document draws it instead.
 */
export async function viewOnScreen(
  tab: string,
  kind: 'docx' | 'pptx' | 'xlsx',
  engine: WordEngine | SlidesEngine | SheetsEngine,
  args: Args,
  /** The tab's own engine, which says what the window shows. */
  tabEngine = engineOf(tab),
): Promise<Answer | null> {
  if (!viewOf(tab) || !tabEngine) return null
  try {
    if (kind === 'pptx') return await slideShot(tab, tabEngine as SlidesEngine, engine as SlidesEngine, args)
    if (kind === 'docx') return await pageShot(tab, engine as WordEngine, args)
    return await cellsShot(tab, tabEngine as SheetsEngine, engine as SheetsEngine, args)
  } catch {
    // Whatever went wrong with the screenshot, the drawing still shows the document.
    return null
  }
}

async function slideShot(tab: string, shown: SlidesEngine, e: SlidesEngine, args: Args): Promise<Answer | null> {
  const i = slideIndex(e, int(args, 'slide'))
  const id = str(args, 'shape')
  const box = id ? findShape(e, i, id).el : null
  const pad = 12
  const from = box ? { x: Math.max(0, box.x - pad), y: Math.max(0, box.y - pad) } : { x: 0, y: 0 }
  const to = box ? { x: Math.min(e.width, box.x + box.width + pad), y: Math.min(e.height, box.y + box.height + pad) } : { x: e.width, y: e.height }
  let k = 1
  const locate = (): Found | null => {
    const view = viewOf(tab)
    const slideEl = view?.querySelector('.sc-slide')
    // The same slide as the copy's: by id, since slides move. Its revision goes in `shows`, so
    // a change while the picture is taken makes it wrong.
    const slide0 = shown.slides[i]
    if (!view || !slideEl || shown.state.active !== i || !slide0 || slide0.id !== e.slides[i]?.id) return null
    const slide = areaOf(slideEl)
    k = slide.width / e.width
    const area = { x: slide.x + from.x * k, y: slide.y + from.y * k, width: (to.x - from.x) * k, height: (to.y - from.y) * k }
    if (!inside(area, within(clientArea(scrollerOf(slideEl, view)), windowArea()))) return null
    return { area, shows: `${tab} ${i} ${slide0.id} ${slide0.revision}` }
  }
  const canvas = await steady(tab, locate, Math.min(2000, Math.max(200, num(args, 'width') ?? 1280)))
  if (!canvas) return null
  // Each shape outlined with its id, as in the drawing.
  if (args.labels !== false) {
    const ctx = canvas.getContext('2d')!
    const s = canvas.width / (to.x - from.x)
    ctx.save()
    ctx.scale(s, s)
    ctx.translate(-from.x, -from.y)
    const walk = (list: Shape[]) => {
      for (const el of list) {
        mark(ctx, { label: el.id, x: el.x, y: el.y, w: el.width, h: el.height, rot: el.rotation }, 1 / s)
        if (el.children) walk(el.children)
      }
    }
    walk(JSON.parse(e.doc.elements(i)) as Shape[])
    ctx.restore()
  }
  return {
    text: `Slide ${i + 1}${id ? `, shape "${id}"` : ''}, ${canvas.width} × ${canvas.height}. ${SCREENSHOT}${args.labels !== false ? ' Each shape is outlined in pink with its id.' : ''}`,
    pictures: [await canvasPicture(canvas)],
  }
}

async function pageShot(tab: string, e: WordEngine, args: Args): Promise<Answer | null> {
  const total = e.state.page.total
  const n = int(args, 'page') ?? 1
  if (n < 1 || n > total) return null
  let page: Area | null = null
  let part = 0
  const locate = (): Found | null => {
    const view = viewOf(tab)
    const pageEl = view?.querySelector(`.docx-page[data-page-index="${n - 1}"]`)
    if (!view || !pageEl) return null
    page = areaOf(pageEl)
    // Only where the pages scroll: not the sidebars or the footer beside them.
    const shownArea = within(clientArea(scrollerOf(pageEl, view)), windowArea())
    part = share(page, shownArea)
    // A page taller than the window: the part on screen, when it's a good part of it.
    if (part < 0.3) return null
    return { area: within(page, shownArea), shows: tab }
  }
  const first = locate()
  if (!first || !page) return null
  const want = Math.min(2000, Math.max(200, num(args, 'width') ?? 1000))
  const canvas = await steady(tab, locate, want * (first.area.width / (page as Area).width))
  if (!canvas) return null
  const p = page as Area
  const top = Math.round(((first.area.y - p.y) / p.height) * 100)
  const bottom = Math.round(((first.area.y + first.area.height - p.y) / p.height) * 100)
  const which = part > 0.98 ? '' : ` Only part of it is on screen: from ${top}% to ${bottom}% of the way down. view_document with a page that isn’t on screen draws the whole page.`
  return { text: `Page ${n} of ${total}, ${canvas.width} × ${canvas.height}. ${SCREENSHOT}${which}`, pictures: [await canvasPicture(canvas)] }
}

async function cellsShot(tab: string, shown: SheetsEngine, e: SheetsEngine, args: Args): Promise<Answer | null> {
  const s = sheetIndex(e, str(args, 'sheet'))
  const chart = int(args, 'chart')
  const range = str(args, 'range')
  const c = chart !== undefined ? chartAt(e, s, chart) : null
  const r = range ? rangeOf(range) : null
  let what = c ? `chart ${chart}` : r ? `${refName(r.r0, r.c0)}:${refName(r.r1, r.c1)}` : ''
  const locate = (): Found | null => {
    const view = viewOf(tab)
    const cellsEl = view?.querySelector('.sg-cells')
    const scrollEl = view?.querySelector('.sg-scroller')
    if (!cellsEl || !scrollEl || shown.state.sheet !== s) return null
    const g = shown.geometryOf(s)
    const cells = areaOf(cellsEl)
    const z = cells.width / g.width
    const client = within(clientArea(scrollEl), windowArea())
    // The headings hide the cells under them, and so do frozen rows and columns
    // (src/engine/sheets/Grid.tsx).
    const [rows, cols] = g.pinned(scrollEl.clientWidth, scrollEl.clientHeight, z)
    const open = { x: client.x + HEAD_W, y: client.y + HEAD_H, width: client.width - HEAD_W, height: client.height - HEAD_H }
    const [pinW, pinH] = [g.x(cols) * z, g.y(rows) * z]
    /** Where a box in grid pixels shows, or null while some of it is scrolled under a frozen part. */
    const shownAt = (x: number, y: number, w: number, h: number): Area | null => {
      const [fixedX, fixedY] = [(x + w) * z <= pinW + 0.5, (y + h) * z <= pinH + 0.5]
      if ((!fixedX && x * z < scrollEl.scrollLeft + pinW - 0.5 && scrollEl.scrollLeft > 0) || (!fixedY && y * z < scrollEl.scrollTop + pinH - 0.5 && scrollEl.scrollTop > 0)) return null
      return { x: (fixedX ? open.x : cells.x) + x * z, y: (fixedY ? open.y : cells.y) + y * z, width: w * z, height: h * z }
    }
    let area: Area | null
    if (c) area = shownAt(c.x - 8, c.y - 8, c.w + 16, c.h + 16)
    else if (r) area = shownAt(g.x(r.c0), g.y(r.r0), g.x(r.c1 + 1) - g.x(r.c0), g.y(r.r1 + 1) - g.y(r.r0))
    else {
      // The cells on screen, with their row and column headings.
      area = client
      const c0 = g.colAt(Math.max(0, (open.x + pinW - cells.x) / z))
      const r0 = g.rowAt(Math.max(0, (open.y + pinH - cells.y) / z))
      const c1 = g.colAt((open.x + open.width - cells.x) / z)
      const r1 = g.rowAt((open.y + open.height - cells.y) / z)
      what = `the cells on screen, about ${refName(r0, c0)}:${refName(r1, c1)}`
      const frozen = [rows && `the first ${rows === 1 ? 'row' : `${rows} rows`}`, cols && `the first ${cols === 1 ? 'column' : `${cols} columns`}`].filter(Boolean).join(' and ')
      if (frozen) what += `, and ${frozen}, which are frozen`
      return { area, shows: `${tab} ${s} ${what}` }
    }
    return area && inside(area, open) ? { area, shows: `${tab} ${s}` } : null
  }
  const canvas = await steady(tab, locate, Math.min(2400, Math.max(200, num(args, 'width') ?? 1400)))
  if (!canvas) return null
  return {
    text: `${e.sheets[s].name}, ${what}, ${canvas.width} × ${canvas.height}. ${SCREENSHOT}`,
    pictures: [await canvasPicture(canvas)],
  }
}
