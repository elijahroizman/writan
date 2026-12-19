// Scrollbars that look and behave like a Mac's overlay scrollbars, for Windows and Linux.
//
// A Mac keeps its own. Elsewhere app.css hides the webview's scrollbars and this draws a thumb over
// the right or bottom edge of a box while it scrolls, or while the pointer is at that edge. The
// thumb fades out a second later, widens under the pointer, and can be dragged; a click beside it
// scrolls a page. It takes no room, so a layout is the same width on every system.
//
// One listener each for scroll and pointer movement on the document serves every box, and a box
// gets its bars only while they show. A Mac never loads this file or its styles.

import '../styles/scrollbars.css'

const HIT = 14 // px of edge that reveals the bar and takes clicks
const INSET = 3 // px between the bar's ends and the box's corners
const MIN_THUMB = 32
const LINGER = 1000 // ms the bar stays after the last scroll

type Axis = 'y' | 'x'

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
    layer: HTMLElement,
  ) {
    this.track.className = `overlay-scrollbar overlay-scrollbar-${axis}`
    this.thumb.className = 'overlay-scrollbar-thumb'
    this.track.append(this.thumb)
    layer.append(this.track)
    this.track.addEventListener('pointerdown', this.onPointerDown)
  }

  /** Measures the box. Returns false when there is nothing to scroll on this axis. */
  measure(rect: DOMRect, other: boolean): boolean {
    const box = this.box
    const y = this.axis === 'y'
    const view = y ? box.clientHeight : box.clientWidth
    const full = y ? box.scrollHeight : box.scrollWidth
    if (full - view < 1 || view < MIN_THUMB) return false
    // Leaves the corner to the other bar when both show.
    const trackLength = view - INSET * 2 - (other ? HIT - INSET : 0)
    this.length = Math.max(MIN_THUMB, Math.round((trackLength * view) / full))
    this.room = trackLength - this.length
    this.range = full - view
    const pos = y ? box.scrollTop : Math.abs(box.scrollLeft)
    this.start = Math.round((this.room * Math.min(this.range, Math.max(0, pos))) / this.range)
    const left = rect.left + box.clientLeft
    const top = rect.top + box.clientTop
    this.place = y
      ? { x: left + box.clientWidth - HIT, y: top + INSET, w: HIT, h: trackLength }
      : { x: left + INSET, y: top + box.clientHeight - HIT, w: trackLength, h: HIT }
    return true
  }

  draw() {
    const { x, y, w, h } = this.place
    const t = this.track.style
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

  private onPointerDown = (e: PointerEvent) => {
    if (e.button !== 0) return
    e.preventDefault()
    e.stopPropagation()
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
      overlay?.linger(this.box)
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
  timer: number
  /** The pointer is over a bar, or dragging one: it stays. */
  held: boolean
}

class Overlay {
  private readonly layer = document.createElement('div')
  private readonly shown = new Map<Element, Shown>()
  private readonly dirty = new Set<Element>()
  private frame = 0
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

  /** Shows a box's bars, or keeps them, and hides them after a pause. */
  show(box: Element) {
    let entry = this.shown.get(box)
    if (!entry) {
      if (!wantsBars(box)) return
      entry = { y: new Bar(box, 'y', this.layer), x: new Bar(box, 'x', this.layer), timer: 0, held: false }
      this.shown.set(box, entry)
    }
    this.linger(box)
    this.dirty.add(box)
    if (!this.frame) this.frame = requestAnimationFrame(this.update)
  }

  linger(box: Element) {
    const entry = this.shown.get(box)
    if (!entry) return
    clearTimeout(entry.timer)
    entry.timer = window.setTimeout(() => this.hide(box), LINGER)
  }

  private hide(box: Element) {
    const entry = this.shown.get(box)
    if (!entry) return
    if (entry.held || entry.y.track.dataset.dragging !== undefined || entry.x.track.dataset.dragging !== undefined) {
      this.linger(box)
      return
    }
    for (const bar of [entry.y, entry.x]) delete bar.track.dataset.shown
    // Removed once faded, unless it came back meanwhile.
    entry.timer = window.setTimeout(() => {
      if (entry.y.track.dataset.shown !== undefined || entry.x.track.dataset.shown !== undefined) return
      entry.y.remove()
      entry.x.remove()
      this.shown.delete(box)
    }, 400)
  }

  private update = () => {
    this.frame = 0
    // Reads every box first, then writes, so the layout is worked out once.
    const plans: [Shown, boolean, boolean][] = []
    for (const box of this.dirty) {
      const entry = this.shown.get(box)
      if (!entry) continue
      if (!box.isConnected) {
        entry.y.remove()
        entry.x.remove()
        clearTimeout(entry.timer)
        this.shown.delete(box)
        continue
      }
      const rect = box.getBoundingClientRect()
      const scrollsY = box.scrollHeight - box.clientHeight >= 1
      const scrollsX = box.scrollWidth - box.clientWidth >= 1
      const y = scrollsY && entry.y.measure(rect, scrollsX)
      const x = scrollsX && entry.x.measure(rect, scrollsY)
      plans.push([entry, y, x])
    }
    this.dirty.clear()
    for (const [entry, y, x] of plans) {
      for (const [bar, on] of [[entry.y, y], [entry.x, x]] as const) {
        if (on) {
          bar.draw()
          bar.track.dataset.shown = ''
        } else delete bar.track.dataset.shown
      }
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
      const bottom = rect.top + el.clientTop + el.clientHeight
      const atY = scrollsY && e.clientX >= right - HIT && e.clientX <= right
      const atX = scrollsX && e.clientY >= bottom - HIT && e.clientY <= bottom
      if ((atY || atX) && scrolls(el)) {
        this.show(el)
        return
      }
    }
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
    this.linger(entry.y.box)
  }

  private entryFor(target: EventTarget | null): Shown | undefined {
    if (!(target instanceof Element)) return undefined
    const track = target.closest('.overlay-scrollbar')
    if (!track) return undefined
    for (const entry of this.shown.values()) if (entry.y.track === track || entry.x.track === track) return entry
    return undefined
  }
}

/** Whether a box scrolls on its own, with bars of its own. */
function scrolls(box: Element): boolean {
  const style = getComputedStyle(box)
  if (style.scrollbarWidth === 'none') return false
  return /auto|scroll/.test(style.overflowY) || /auto|scroll/.test(style.overflowX)
}

/** Whether a box that scrolled should show bars: it scrolls by design and is on screen. */
function wantsBars(box: Element): boolean {
  if (!scrolls(box)) return false
  // A background tab is laid out but hidden (app.css), and may still scroll.
  return box.checkVisibility?.({ visibilityProperty: true, contentVisibilityAuto: true }) ?? true
}

let overlay: Overlay | null = null

/**
 * Starts the bars. main.tsx calls it on the first scroll or pointer movement, and has already
 * hidden the webview's own scrollbars, so this code downloads only once someone needs it.
 */
export function startOverlayScrollbars(first: Event) {
  overlay ??= new Overlay()
  if (first.type === 'scroll' && first.target instanceof Element) overlay.show(first.target)
}
