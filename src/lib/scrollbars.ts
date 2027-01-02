// Writan's scrollbars, the same on every system: a slim thumb over the edge of a box, after a Mac's.
//
// app.css hides the web view's own, and this draws a thumb over the right or bottom edge of a box
// while it scrolls, or while the pointer is at that edge. The thumb fades out a second later, widens
// under the pointer, and can be dragged; a click beside it scrolls a page. It takes no room, so a
// layout is the same width on every system. A Mac's own can't be used there: with a mouse, or set to
// always show, they're wide gray ones in a gutter, and no theme changes them.
//
// One listener each for scroll and pointer movement on the document serves every box, and a box
// gets its bars only while they show.

import '../styles/scrollbars.css'

const HIT = 12 // px of edge that reveals the bar and takes clicks
const INSET = 4 // px between the bar's ends and the box's corners
const EDGE = 3 // px between the thumb and the box's edge, left to a resize handle that overlaps it
const CORNER = 16 // px at the end of a box that people can resize by its corner
const MIN_THUMB = 32
const LINGER = 1000 // ms the bar stays after the last scroll
const FADE = 300 // ms, as in scrollbars.css
const CHECK = 100 // ms between looks at the boxes whose bars show
/** Rows of buttons that scroll sideways when they don't fit. A bar would cover them. */
const WITHOUT_BARS = '.tabs-scroll, .img-toolbar, .vp-tabs'

/** How much of a box's bottom has something to click that stays there, in px (`data-bar-above`). Its bar goes above that. */
const taken = (box: Element) => Number((box as HTMLElement).dataset?.barAbove) || 0

type Axis = 'y' | 'x'

interface Edges {
  left: number
  top: number
  right: number
  bottom: number
}

class Bar {
  readonly track = document.createElement('div')
  readonly thumb = document.createElement('div')
  // Thumb position and length along the track, in px, from the last layout.
  private start = 0
  private length = 0
  private room = 0
  private range = 0
  private place = { x: 0, y: 0, w: 0, h: 0 }

  constructor(
    readonly box: Element,
    readonly axis: Axis,
    private readonly corner: number,
    layer: HTMLElement,
  ) {
    this.track.className = `overlay-scrollbar overlay-scrollbar-${axis}`
    this.thumb.className = 'overlay-scrollbar-thumb'
    this.track.append(this.thumb)
    layer.append(this.track)
  }

  /** Measures the box. Returns false when there is nothing to scroll on this axis. */
  measure(rect: DOMRect, other: boolean): boolean {
    const box = this.box
    const y = this.axis === 'y'
    const view = y ? box.clientHeight : box.clientWidth
    const full = y ? box.scrollHeight : box.scrollWidth
    if (full - view < 1 || view < MIN_THUMB) return false
    // Leaves the corner to the other bar when both show.
    const trackLength = view - INSET * 2 - Math.max(other ? HIT - INSET : 0, this.corner)
    if (trackLength < MIN_THUMB / 2) return false
    // In a box a few lines high, the shortest thumb still leaves room to drag it.
    this.length = Math.round(Math.max(Math.min(MIN_THUMB, trackLength * 0.6), (trackLength * view) / full))
    this.room = trackLength - this.length
    this.range = full - view
    const pos = y ? box.scrollTop : Math.abs(box.scrollLeft)
    // To the screen's own pixels, so a long document's thumb glides instead of stepping.
    const px = window.devicePixelRatio || 1
    this.start = Math.round(((this.room * Math.min(this.range, Math.max(0, pos))) / this.range) * px) / px
    const left = rect.left + box.clientLeft
    const top = rect.top + box.clientTop
    this.place = y
      ? { x: left + box.clientWidth - HIT, y: top + INSET, w: HIT - EDGE, h: trackLength }
      : { x: left + INSET, y: top + box.clientHeight - HIT - taken(box), w: trackLength, h: HIT - EDGE }
    return true
  }

  /** `within` is what the boxes around this one leave in view. */
  draw(within: Edges) {
    const { x, y, w, h } = this.place
    const t = this.track.style
    const cut = [within.top - y, x + w - within.right, y + h - within.bottom, within.left - x]
    t.clipPath = cut.some((px) => px > 0) ? `inset(${cut.map((px) => `${Math.max(px, 0)}px`).join(' ')})` : ''
    t.transform = `translate(${x}px, ${y}px)`
    t.width = `${w}px`
    t.height = `${h}px`
    const s = this.thumb.style
    if (this.axis === 'y') {
      s.height = `${this.length}px`
      s.transform = `translateY(${this.start}px)`
    } else {
      s.width = `${this.length}px`
      s.transform = `translateX(${this.start}px)`
    }
  }

  private scrollTo(pos: number) {
    const value = Math.min(this.range, Math.max(0, pos))
    if (this.axis === 'y') this.box.scrollTop = value
    else this.box.scrollLeft = this.box.scrollLeft < 0 ? -value : value
  }

  press(e: PointerEvent) {
    const y = this.axis === 'y'
    const at = y ? e.clientY : e.clientX
    const trackStart = y ? this.place.y : this.place.x
    const pos = y ? this.box.scrollTop : Math.abs(this.box.scrollLeft)
    if (at < trackStart + this.start || at > trackStart + this.start + this.length) {
      // Beside the thumb: a page towards the click, as a Mac does by default.
      const view = y ? this.box.clientHeight : this.box.clientWidth
      this.scrollTo(pos + (at < trackStart + this.start ? -1 : 1) * view * 0.9)
      return
    }
    const track = this.track
    track.setPointerCapture(e.pointerId)
    track.dataset.dragging = ''
    const perPixel = this.room > 0 ? this.range / this.room : 0
    const move = (m: PointerEvent) => this.scrollTo(pos + ((y ? m.clientY : m.clientX) - at) * perPixel)
    const end = () => {
      delete track.dataset.dragging
      track.removeEventListener('pointermove', move)
      track.removeEventListener('pointerup', end)
      track.removeEventListener('pointercancel', end)
      overlay?.show(this.box)
    }
    track.addEventListener('pointermove', move)
    track.addEventListener('pointerup', end)
    track.addEventListener('pointercancel', end)
  }

  remove() {
    this.track.remove()
  }
}

interface Shown {
  y: Bar
  x: Bar
  /** Which ways the box scrolls by design. */
  axes: { y: boolean; x: boolean }
  /** The boxes around it that cut off what's outside them. */
  around: Element[]
  /** When the bars start to fade, unless the pointer holds them. */
  until: number
  /** The pointer is over a bar: it stays. */
  held: boolean
}

const dragging = (e: Shown) => e.y.track.dataset.dragging !== undefined || e.x.track.dataset.dragging !== undefined

class Overlay {
  private readonly layer = document.createElement('div')
  private readonly shown = new Map<Element, Shown>()
  private frame = 0
  private check = 0
  private hoverFrame = 0
  private pointer: PointerEvent | null = null

  constructor() {
    this.layer.className = 'overlay-scrollbars-layer'
    document.body.append(this.layer)
    document.addEventListener('scroll', this.onScroll, { capture: true, passive: true })
    document.addEventListener('pointermove', this.onPointerMove, { capture: true, passive: true })
    this.layer.addEventListener('wheel', this.onWheel, { passive: false })
    this.layer.addEventListener('pointerover', this.onBarEnter)
    this.layer.addEventListener('pointerout', this.onBarLeave)
  }

  private onScroll = (e: Event) => {
    const box = e.target
    if (!(box instanceof Element) || box === document.documentElement) return
    this.show(box)
  }

  /** Shows a box's bars, or keeps them for another moment. */
  show(box: Element) {
    let entry = this.shown.get(box)
    if (!entry) {
      const axes = scrolls(box)
      if ((!axes.y && !axes.x) || !onScreen(box)) return
      const corner = box instanceof HTMLTextAreaElement && getComputedStyle(box).resize !== 'none' ? CORNER : 0
      entry = { y: new Bar(box, 'y', corner, this.layer), x: new Bar(box, 'x', corner, this.layer), axes, around: around(box), until: 0, held: false }
      this.shown.set(box, entry)
    }
    entry.until = performance.now() + LINGER
    this.draw()
    // Nothing says that a box closed, moved, or went to the back with its tab, so while bars show,
    // look. Without it they'd hang over whatever is there now.
    this.check ||= window.setInterval(this.draw, CHECK)
  }

  private draw = () => {
    this.frame ||= requestAnimationFrame(this.update)
  }

  private update = () => {
    this.frame = 0
    const now = performance.now()
    // Reads every box first, then writes, so the layout is worked out once.
    const plans: [Shown, boolean, boolean, Edges][] = []
    for (const [box, entry] of this.shown) {
      const late = entry.held || dragging(entry) ? 0 : now - entry.until
      if (late > FADE || !onScreen(box)) {
        entry.y.remove()
        entry.x.remove()
        this.shown.delete(box)
        continue
      }
      if (late > 0) {
        plans.push([entry, false, false, EVERYWHERE])
        continue
      }
      const rect = box.getBoundingClientRect()
      const scrollsY = entry.axes.y && box.scrollHeight - box.clientHeight >= 1
      const scrollsX = entry.axes.x && box.scrollWidth - box.clientWidth >= 1
      const y = scrollsY && entry.y.measure(rect, scrollsX)
      const x = scrollsX && entry.x.measure(rect, scrollsY)
      plans.push([entry, y, x, inView(entry.around)])
    }
    for (const [entry, y, x, within] of plans) {
      for (const [bar, on] of [[entry.y, y], [entry.x, x]] as const) {
        if (on) {
          bar.draw(within)
          bar.track.dataset.shown = ''
        } else delete bar.track.dataset.shown
      }
    }
    if (!this.shown.size) {
      clearInterval(this.check)
      this.check = 0
    }
  }

  // The pointer at a box's right or bottom edge shows that box's bars, as on a Mac.
  private onPointerMove = (e: PointerEvent) => {
    if (e.pointerType === 'touch' || e.buttons !== 0) return
    this.pointer = e
    if (!this.hoverFrame) this.hoverFrame = requestAnimationFrame(this.hover)
  }

  private hover = () => {
    this.hoverFrame = 0
    const e = this.pointer
    if (!e || !(e.target instanceof Element) || this.layer.contains(e.target)) return
    for (let el: Element | null = e.target; el && el !== document.body; el = el.parentElement) {
      const scrollsY = el.scrollHeight - el.clientHeight >= 1
      const scrollsX = el.scrollWidth - el.clientWidth >= 1
      if (!scrollsY && !scrollsX) continue
      const rect = el.getBoundingClientRect()
      const right = rect.left + el.clientLeft + el.clientWidth
      const bottom = rect.top + el.clientTop + el.clientHeight - taken(el)
      const atY = scrollsY && e.clientX >= right - HIT && e.clientX <= right
      const atX = scrollsX && e.clientY >= bottom - HIT && e.clientY <= bottom
      if (!atY && !atX) continue
      const axes = scrolls(el)
      if ((atY && axes.y) || (atX && axes.x)) {
        this.show(el)
        return
      }
    }
  }

  press(e: Event) {
    const entry = this.entryFor(e.target)
    if (!entry) return
    e.preventDefault()
    e.stopImmediatePropagation()
    if (!(e instanceof PointerEvent) || e.type !== 'pointerdown' || e.button !== 0) return
    ;(entry.y.track.contains(e.target as Node) ? entry.y : entry.x).press(e)
  }

  // A wheel over a bar scrolls its box, as it would without the bar on top.
  private onWheel = (e: WheelEvent) => {
    if (e.ctrlKey) return
    const entry = this.entryFor(e.target)
    if (!entry) return
    e.preventDefault()
    const box = entry.y.box
    const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? box.clientHeight : 1
    box.scrollBy({ left: e.deltaX * unit, top: e.deltaY * unit, behavior: 'instant' })
  }

  private onBarEnter = (e: PointerEvent) => {
    const entry = this.entryFor(e.target)
    if (entry) entry.held = true
  }

  private onBarLeave = (e: PointerEvent) => {
    const entry = this.entryFor(e.target)
    if (!entry || (e.relatedTarget instanceof Node && (entry.y.track.contains(e.relatedTarget) || entry.x.track.contains(e.relatedTarget)))) return
    entry.held = false
    this.show(entry.y.box)
  }

  private entryFor(target: EventTarget | null): Shown | undefined {
    if (!(target instanceof Element)) return undefined
    const track = target.closest('.overlay-scrollbar')
    if (!track) return undefined
    for (const entry of this.shown.values()) if (entry.y.track === track || entry.x.track === track) return entry
    return undefined
  }
}

/** Which ways a box scrolls by design, and shows it. */
function scrolls(box: Element) {
  if (box.matches(WITHOUT_BARS)) return { y: false, x: false }
  const style = getComputedStyle(box)
  return { y: /auto|scroll/.test(style.overflowY), x: /auto|scroll/.test(style.overflowX) }
}

/** The boxes that cut `box` off where it reaches past them: a code block in a page that scrolls, say. */
function around(box: Element): Element[] {
  const found: Element[] = []
  let position = getComputedStyle(box).position
  for (let el = box.parentElement; el && el !== document.body && position !== 'fixed'; el = el.parentElement) {
    const style = getComputedStyle(el)
    // An absolute box is placed by, and cut off by, the nearest positioned one.
    if (position === 'absolute' && style.position === 'static') continue
    if (style.overflow !== 'visible') found.push(el)
    position = style.position
  }
  return found
}

const EVERYWHERE: Edges = { left: -Infinity, top: -Infinity, right: Infinity, bottom: Infinity }

function inView(boxes: Element[]): Edges {
  const all = { ...EVERYWHERE }
  for (const box of boxes) {
    const r = box.getBoundingClientRect()
    all.left = Math.max(all.left, r.left)
    all.top = Math.max(all.top, r.top)
    all.right = Math.min(all.right, r.right)
    all.bottom = Math.min(all.bottom, r.bottom)
  }
  return all
}

/** A background tab is laid out but hidden (app.css), and may still scroll. */
function onScreen(box: Element): boolean {
  if (!box.isConnected) return false
  if (box.checkVisibility) return box.checkVisibility({ visibilityProperty: true, contentVisibilityAuto: true })
  // Safari before 17.4.
  return getComputedStyle(box).visibility !== 'hidden' && box.getClientRects().length > 0
}

let overlay: Overlay | null = null

/** Starts the bars. main.tsx calls it on the first scroll or pointer movement, so a start doesn't load this. */
export function startOverlayScrollbars(first: Event) {
  overlay ??= new Overlay()
  if (first.type === 'scroll' && first.target instanceof Element) overlay.show(first.target)
}

/** A press anywhere: one on a bar goes to the bar and nowhere else. */
export const pressScrollbar = (e: Event) => overlay?.press(e)
