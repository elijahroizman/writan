// The slide being edited: drawn from the engine, with the selected frames' boxes and handles
// over it. Click picks a frame (shift or ⌘ adds), dragging moves it, handles resize and rotate
// it, dragging on empty slide picks what's inside, and a double-click (or typing on a picked
// text frame) edits its text, with the caret and selection drawn inside the frame.
//
// A finger on a phone or tablet: a tap picks a frame, a tap on the picked text frame (or a
// double tap) edits its text, and a picked frame follows the finger. Holding a frame for a moment
// picks it up to move, and lifting without moving shows its menu. A swipe pans a zoomed slide.

import { ChevronLeft, ChevronRight } from 'lucide-react'
import type { ReactNode } from 'react'
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import { PeerBox, PeerCaret, PeerSelection, together } from '../../collab/cursors'
import { usePlaces } from '../../collab/session'
import type { MenuEntry } from '../../components/ui'
import { PopoverMenu } from '../../components/ui'
import { isMac, isMobile } from '../../lib/platform'
import { spellingMenu } from '../../lib/spelling'
import type { Box, SlidesEngine } from './engine'
import type { SlideSpelling } from './spelling'
import { slideWordAt, watchSlideSpelling } from './spelling'
import './slides.css'

export const SLIDES_CLIPBOARD = 'application/x-workspace-slides'

const HANDLES = ['nw', 'n', 'ne', 'e', 'se', 's', 'sw', 'w'] as const
type HandleName = (typeof HANDLES)[number]

interface Props {
  engine: SlidesEngine
  /** Zoom relative to fitting the slide in the view (1 fits). */
  scale: number
  /** Space around the slide when it fits. */
  padding?: number
  /** Where the slide's top sits while it fits the view. Otherwise it sits in the middle. */
  topInset?: number
  /** Whether keyboard and pointer go to the slide (the tab is active). */
  active: boolean
  onContextMenu?: (x: number, y: number) => void
  /** The scrolling view and the slide's wrapper, for zooming around a point and pinching. */
  viewportRef?: React.MutableRefObject<HTMLDivElement | null>
  wrapperRef?: React.MutableRefObject<HTMLDivElement | null>
  /** The scale in pixels per slide pixel, reported as it changes. */
  onPixelScale?: (s: number) => void
  /** A double-click on a frame without text to edit, such as a video; true when it was handled. */
  onOpenFrame?: (id: string) => boolean
  /** Something shown over one of the slide's frames, such as its video playing. */
  frameOverlay?: { id: string; node: ReactNode } | null
  /** Shown just under the slide while it fits the view (a phone's "2 of 3"). */
  caption?: ReactNode
  /**
   * A phone's edit menu over the picked frames, as Keynote's: Edit Text (the canvas's own), then
   * these (the editor's Cut, Copy, Delete, and secondary actions such as Duplicate under More).
   */
  frameActions?: () => { label: string; run: () => void; secondary?: boolean }[]
}

/** A finger resting this long picks up what's under it, if it drifted less than SLOP points. */
const HOLD_MS = 450
const SLOP = 8
/** A second tap within this long and this many points of the first is a double tap. */
const TAP_MS = 350
const TAP_NEAR = 24
/** A finger's touch target around a handle, in points, and how far it leans out of the frame. */
const TARGET = 44
const LEAN = 10

/** A finger on the slide, until it's clear what it's doing. */
interface Finger {
  id: number
  x0: number
  y0: number
  /** Where it went down, in slide pixels. */
  p0: { x: number; y: number }
  /** pending: not yet moved or held; swipe: turning slides; pan: moving a zoomed slide; held: held on nothing. */
  mode: 'pending' | 'swipe' | 'pan' | 'held' | 'done'
  hit: string | null
  /** The frame under it was already picked. */
  picked: boolean
  /** It's inside the frame whose text is being edited. */
  inText: boolean
  timer: number
  scroll: { left: number; top: number }
  last: { x: number; t: number }
  prev: { x: number; t: number }
}

type Drag =
  | { kind: 'move'; ids: string[]; x0: number; y0: number; dx: number; dy: number; moved: boolean; lifted?: boolean }
  | { kind: 'resize'; box: Box; handle: HandleName; x0: number; y0: number; next: Box; keep: boolean }
  /** `from`: a finger's knob can sit under the frame, so the turn follows the finger's angle from where it went down. */
  | { kind: 'rotate'; box: Box; rot: number; from?: number }
  | { kind: 'marquee'; x0: number; y0: number; x1: number; y1: number; additive: boolean }
  | { kind: 'text'; frame: string }

export function SlideCanvas({ engine, scale, padding = isMobile ? 10 : 40, topInset, active, onContextMenu, viewportRef, wrapperRef, onPixelScale, onOpenFrame, frameOverlay, caption, frameActions }: Props) {
  const viewport = useRef<HTMLDivElement | null>(null)
  const slideRef = useRef<HTMLDivElement | null>(null)
  const inputRef = useRef<HTMLTextAreaElement>(null)
  const [view, setView] = useState({ w: 800, h: 600 })
  const [, setTick] = useState(0)
  const [drag, setDrag] = useState<Drag | null>(null)
  const dragRef = useRef<Drag | null>(null)
  dragRef.current = drag
  const composing = useRef(false)
  const [spelling, setSpelling] = useState<SlideSpelling | null>(null)
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuEntry[] } | null>(null)
  const stageRef = useRef<HTMLDivElement>(null)
  /** The finger driving the drag, or null for the mouse. */
  const dragPointer = useRef<number | null>(null)
  const finger = useRef<Finger | null>(null)
  const fingers = useRef(new Set<number>())
  const lastTap = useRef({ t: 0, x: 0, y: 0, count: 0 })
  /** When a finger last went down: the mouse events a tap imitates afterwards are ignored. */
  const touchedAt = useRef(-Infinity)
  const swiping = useRef(false)

  useEffect(() => engine.subscribe(() => setTick((t) => t + 1)), [engine])
  // Where everyone else is, while the presentation is shared.
  const places = usePlaces(engine)
  // Misspelled words get a wavy underline; right-clicking one offers corrections.
  useEffect(() => watchSlideSpelling(engine, setSpelling), [engine])

  useLayoutEffect(() => {
    const el = viewport.current
    if (!el) return
    const measure = () => {
      if (el.clientWidth === 0 || el.clientHeight === 0) return
      setView({ w: el.clientWidth, h: el.clientHeight })
    }
    measure()
    const ro = new ResizeObserver(measure)
    ro.observe(el)
    return () => ro.disconnect()
  }, [])

  const fit = Math.max(0.05, Math.min((view.w - padding * 2) / engine.width, (view.h - padding * 2) / engine.height))
  const px = fit * scale
  const sw = engine.width * px
  const sh = engine.height * px
  const stageW = Math.max(view.w, sw + padding * 2)
  const stageH = Math.max(view.h, sh + padding * 2)
  const left = (stageW - sw) / 2
  const top = topInset !== undefined && stageH === view.h ? topInset : (stageH - sh) / 2
  useEffect(() => {
    onPixelScale?.(px)
  }, [px, onPixelScale])

  useEffect(() => {
    // A phone's keyboard comes up with the field, so it's focused only to type.
    if (active && (!isMobile || engine.state.editing)) inputRef.current?.focus({ preventScroll: true })
  }, [active, engine])

  // WebKit validates native Copy and Cut before sending clipboard events. The
  // textarea is empty even when the engine has selected frames or text.
  useEffect(() => {
    const input = inputRef.current!
    const enableCopyCut = (event: Event) => {
      const { editing, frames } = engine.state
      if (editing ? engine.doc.copyText() : frames.length) event.preventDefault()
    }
    input.addEventListener('beforecopy', enableCopyCut)
    input.addEventListener('beforecut', enableCopyCut)
    return () => {
      input.removeEventListener('beforecopy', enableCopyCut)
      input.removeEventListener('beforecut', enableCopyCut)
    }
  }, [engine])

  const st = engine.state
  const html = engine.html(st.active)

  /** A client point in slide pixels. */
  const toSlide = (cx: number, cy: number) => {
    const r = slideRef.current!.getBoundingClientRect()
    return { x: (cx - r.left) / px, y: (cy - r.top) / px }
  }

  // Live preview of a move: the moving frames' drawings shift with the pointer.
  useLayoutEffect(() => {
    const surface = slideRef.current?.querySelector('.slide-surface')
    if (!surface) return
    const els = Array.from(surface.querySelectorAll<HTMLElement>(':scope > .gr[data-id]'))
    for (const el of els) {
      const moving = drag?.kind === 'move' && drag.moved && drag.ids.includes(el.dataset.id!)
      el.style.translate = moving ? `${drag.dx}px ${drag.dy}px` : ''
    }
  }, [drag, html])

  const run = <T,>(cmd: Record<string, unknown> & { cmd: string }) => engine.run<T>(cmd)

  // ── Pointer
  const onMouseDown = (e: React.MouseEvent) => {
    if (e.button !== 0) return
    e.preventDefault()
    if (fromTouch()) return
    inputRef.current?.focus({ preventScroll: true })
    const p = toSlide(e.clientX, e.clientY)
    const target = e.target as HTMLElement
    const handle = target.closest<HTMLElement>('[data-handle]')?.dataset.handle as HandleName | 'rot' | undefined
    if (handle && st.boxes.length === 1) {
      const box = st.boxes[0]
      if (handle === 'rot') setDrag({ kind: 'rotate', box, rot: box.rot })
      else setDrag({ kind: 'resize', box, handle, x0: p.x, y0: p.y, next: box, keep: false })
      return
    }
    const additive = e.shiftKey || (isMac ? e.metaKey : e.ctrlKey)
    if (st.editing) {
      const inEditing = engine.doc.frameAt(p.x, p.y) === st.editing
      if (inEditing) {
        run({ cmd: 'textClick', x: p.x, y: p.y, extend: e.shiftKey, count: e.detail })
        setDrag({ kind: 'text', frame: st.editing })
        return
      }
    }
    const hit = run<string | null>({ cmd: 'press', x: p.x, y: p.y, additive })
    if (hit && e.detail >= 2) {
      const el = engine.elements.find((x) => x.id === hit)
      if (!additive && el?.mathTag && onOpenFrame?.(hit)) return
      if (el && (el.type === 'text' || el.type === 'shape' || el.type === 'table')) {
        run({ cmd: 'beginEdit', id: Number(hit), x: p.x, y: p.y })
        return
      }
      if (!additive && onOpenFrame?.(hit)) return
    }
    if (hit && !additive) setDrag({ kind: 'move', ids: engine.state.frames, x0: p.x, y0: p.y, dx: 0, dy: 0, moved: false })
    else if (!hit) setDrag({ kind: 'marquee', x0: p.x, y0: p.y, x1: p.x, y1: p.y, additive })
  }

  // ── Touch (phones and tablets only; the mouse keeps the handlers above)
  /** Whether a mouse event is one a tap imitates. */
  const fromTouch = () => isMobile && performance.now() - touchedAt.current < 1500

  const focusInput = () => inputRef.current?.focus({ preventScroll: true })
  /** Puts the keyboard away once nothing is being edited. */
  const blurUnlessEditing = () => {
    if (!engine.state.editing && document.activeElement === inputRef.current) inputRef.current?.blur()
  }

  /** Hands the finger to the drag machinery below, which follows it until it lifts. */
  const startDrag = (pointer: number, next: Drag) => {
    dragPointer.current = pointer
    // Synchronously, so the drag's listeners are there before the finger can lift.
    flushSync(() => setDrag(next))
  }

  const stopFinger = () => {
    const f = finger.current
    finger.current = null
    if (!f) return
    window.clearTimeout(f.timer)
    if (f.mode === 'swipe') settleSwipe(0, 0)
  }

  /** The slide following a horizontal swipe; past the first or last slide it resists. */
  const swipeTo = (dx: number) => {
    const stage = stageRef.current
    if (!stage) return
    const s = engine.state
    const edge = (dx > 0 && s.active === 0) || (dx < 0 && s.active >= engine.slides.length - 1)
    stage.style.transition = 'none'
    stage.style.transform = `translateX(${edge ? dx / 3 : dx}px)`
  }

  /** Ends a swipe: on to the next or previous slide if it went far or fast enough, else back. */
  const settleSwipe = (dx: number, speed: number) => {
    const stage = stageRef.current
    const width = viewport.current?.clientWidth ?? 0
    if (!stage) return
    const dir = dx < -width * 0.18 || speed < -0.3 ? 1 : dx > width * 0.18 || speed > 0.3 ? -1 : 0
    const next = engine.state.active + dir
    if (!dir || next < 0 || next >= engine.slides.length) {
      stage.style.transition = 'transform 0.25s cubic-bezier(0.2, 0.8, 0.2, 1)'
      stage.style.transform = ''
      return
    }
    swiping.current = true
    stage.style.transition = 'transform 0.15s ease-in'
    stage.style.transform = `translateX(${-dir * width}px)`
    window.setTimeout(() => {
      flushSync(() => run({ cmd: 'setActive', index: next }))
      // The new slide comes in from the side the finger came from.
      stage.style.transition = 'none'
      stage.style.transform = `translateX(${dir * width}px)`
      void stage.offsetWidth
      stage.style.transition = 'transform 0.25s cubic-bezier(0.2, 0.8, 0.2, 1)'
      stage.style.transform = ''
      window.setTimeout(() => {
        stage.style.transition = ''
        swiping.current = false
      }, 260)
    }, 150)
  }

  /** A tap: picks, edits, or opens what's under the finger. */
  const tap = (f: Finger, ev: PointerEvent) => {
    const before = lastTap.current
    const count = ev.timeStamp - before.t < TAP_MS && Math.hypot(ev.clientX - before.x, ev.clientY - before.y) < TAP_NEAR ? before.count + 1 : 1
    lastTap.current = { t: ev.timeStamp, x: ev.clientX, y: ev.clientY, count }
    const p = f.p0
    const s = engine.state
    if (s.editing && f.inText) {
      // In the text being edited: the caret, a word, or the paragraph.
      run({ cmd: 'textClick', x: p.x, y: p.y, extend: false, count: Math.min(3, count) })
      focusInput()
      return
    }
    const el = f.hit ? engine.elements.find((x) => x.id === f.hit) : undefined
    if (f.hit && (count >= 2 || (f.picked && s.frames.length === 1))) {
      // A second tap on a picked frame: edit its text, open it, or show what can be done with it.
      if (!f.picked) run({ cmd: 'press', x: p.x, y: p.y, additive: false })
      if (el?.mathTag && onOpenFrame?.(f.hit)) return
      if (el && (el.type === 'text' || el.type === 'shape' || el.type === 'table')) {
        run({ cmd: 'beginEdit', id: Number(f.hit), x: p.x, y: p.y })
        focusInput()
        return
      }
      if (onOpenFrame?.(f.hit)) return
      if (f.picked) onContextMenu?.(ev.clientX, ev.clientY)
      return
    }
    run({ cmd: 'press', x: p.x, y: p.y, additive: false })
    blurUnlessEditing()
  }

  const onPointerDown = (e: React.PointerEvent) => {
    if (!isMobile || e.pointerType === 'mouse') return
    // No imitation mouse events afterwards: they'd land on whatever the touch opened.
    e.preventDefault()
    touchedAt.current = performance.now()
    // The first finger down starts afresh, in case a lift went unheard.
    if (e.isPrimary) fingers.current.clear()
    fingers.current.add(e.pointerId)
    if (fingers.current.size > 1 || swiping.current) {
      // A second finger is a pinch (lib/pinch.ts): whatever the first one began is dropped.
      stopFinger()
      if (dragPointer.current !== null) {
        dragPointer.current = null
        setDrag(null)
      }
      return
    }
    const p = toSlide(e.clientX, e.clientY)
    const s = engine.state
    const handle = (e.target as HTMLElement).closest<HTMLElement>('[data-handle]')?.dataset.handle as HandleName | 'rot' | undefined
    if (handle && s.boxes.length === 1 && !s.editing) {
      const box = s.boxes[0]
      startDrag(e.pointerId, handle === 'rot' ? { kind: 'rotate', box, rot: box.rot, from: angleFrom(box, p) } : { kind: 'resize', box, handle, x0: p.x, y0: p.y, next: box, keep: false })
      return
    }
    const hit = engine.doc.frameAt(p.x, p.y) ?? null
    const vp = viewport.current
    const f: Finger = {
      id: e.pointerId,
      x0: e.clientX,
      y0: e.clientY,
      p0: p,
      mode: 'pending',
      hit,
      picked: !!hit && s.frames.includes(hit),
      inText: !!s.editing && hit === s.editing,
      timer: 0,
      scroll: { left: vp?.scrollLeft ?? 0, top: vp?.scrollTop ?? 0 },
      last: { x: e.clientX, t: e.timeStamp },
      prev: { x: e.clientX, t: e.timeStamp },
    }
    finger.current = f
    // Held still: pick the frame up to move it (lifting without moving shows its menu).
    f.timer = window.setTimeout(() => {
      if (finger.current !== f || f.mode !== 'pending' || f.inText) return
      if (!f.hit) {
        f.mode = 'held'
        return
      }
      if (!f.picked) run({ cmd: 'press', x: p.x, y: p.y, additive: false })
      blurUnlessEditing()
      finger.current = null
      startDrag(f.id, { kind: 'move', ids: engine.state.frames, x0: p.x, y0: p.y, dx: 0, dy: 0, moved: false, lifted: true })
    }, HOLD_MS)

    const move = (ev: PointerEvent) => {
      if (ev.pointerId !== f.id || finger.current !== f) return
      const dx = ev.clientX - f.x0
      const dy = ev.clientY - f.y0
      f.prev = f.last
      f.last = { x: ev.clientX, t: ev.timeStamp }
      if (f.mode === 'pending') {
        if (Math.hypot(dx, dy) < SLOP) return
        window.clearTimeout(f.timer)
        if (f.inText) {
          // Dragging through the text being edited selects it.
          run({ cmd: 'textClick', x: f.p0.x, y: f.p0.y, extend: false, count: 1 })
          finish()
          finger.current = null
          startDrag(f.id, { kind: 'text', frame: f.hit! })
          return
        }
        if (f.picked && !engine.state.editing) {
          finish()
          finger.current = null
          startDrag(f.id, { kind: 'move', ids: engine.state.frames, x0: f.p0.x, y0: f.p0.y, dx: 0, dy: 0, moved: false })
          return
        }
        const zoomed = !!vp && (vp.scrollWidth > vp.clientWidth + 1 || vp.scrollHeight > vp.clientHeight + 1)
        f.mode = zoomed ? 'pan' : Math.abs(dx) > Math.abs(dy) && !engine.state.editing ? 'swipe' : 'done'
      }
      if (f.mode === 'swipe') swipeTo(dx)
      else if (f.mode === 'pan' && vp) {
        vp.scrollLeft = f.scroll.left - dx
        vp.scrollTop = f.scroll.top - dy
      }
    }
    const up = (ev: PointerEvent) => {
      if (ev.pointerId !== f.id) return
      finish()
      if (finger.current !== f) return
      finger.current = null
      window.clearTimeout(f.timer)
      if (ev.type === 'pointercancel') {
        if (f.mode === 'swipe') settleSwipe(0, 0)
        return
      }
      if (f.mode === 'swipe') {
        // Points per millisecond over the last move; a finger that stopped before lifting has none.
        const speed = ev.timeStamp - f.last.t > 100 ? 0 : (f.last.x - f.prev.x) / Math.max(1, f.last.t - f.prev.t)
        settleSwipe(ev.clientX - f.x0, speed)
      } else if (f.mode === 'held') onContextMenu?.(ev.clientX, ev.clientY)
      else if (f.mode === 'pending') tap(f, ev)
    }
    const finish = () => {
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      window.removeEventListener('pointercancel', up)
    }
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
    window.addEventListener('pointercancel', up)
  }

  // Which fingers are down, to tell a pinch from a drag.
  useEffect(() => {
    if (!isMobile) return
    const lift = (e: PointerEvent) => fingers.current.delete(e.pointerId)
    window.addEventListener('pointerup', lift, true)
    window.addEventListener('pointercancel', lift, true)
    return () => {
      window.removeEventListener('pointerup', lift, true)
      window.removeEventListener('pointercancel', lift, true)
    }
  }, [])

  useEffect(() => {
    if (!drag) return
    const pointer = dragPointer.current
    let raf = 0
    let pending: { clientX: number; clientY: number; shiftKey: boolean } | null = null
    const flush = () => {
      raf = 0
      const ev = pending
      pending = null
      if (!ev) return
      const d = dragRef.current
      if (!d) return
      const p = toSlide(ev.clientX, ev.clientY)
      switch (d.kind) {
        case 'move': {
          const dx = p.x - d.x0
          const dy = p.y - d.y0
          // A finger wobbles more than a mouse.
          setDrag({ ...d, dx, dy, moved: d.moved || Math.hypot(dx, dy) * px > (pointer === null ? 3 : SLOP) })
          break
        }
        case 'resize':
          setDrag({ ...d, next: resized(d.box, d.handle, p.x - d.x0, p.y - d.y0, ev.shiftKey || isPicture(engine, d.box.id)) })
          break
        case 'rotate': {
          let rot = d.from === undefined ? angleFrom(d.box, p) + 90 : d.box.rot + angleFrom(d.box, p) - d.from
          if (ev.shiftKey) rot = Math.round(rot / 15) * 15
          setDrag({ ...d, rot: ((rot % 360) + 360) % 360 })
          break
        }
        case 'marquee':
          setDrag({ ...d, x1: p.x, y1: p.y })
          break
        case 'text':
          run({ cmd: 'textClick', x: p.x, y: p.y, extend: true, count: 1 })
          break
      }
    }
    const move = (e: MouseEvent) => {
      if (pointer !== null && (e as PointerEvent).pointerId !== pointer) return
      pending = { clientX: e.clientX, clientY: e.clientY, shiftKey: e.shiftKey }
      if (!raf) raf = requestAnimationFrame(flush)
    }
    const up = (e: MouseEvent) => {
      if (pointer !== null && (e as PointerEvent).pointerId !== pointer) return
      dragPointer.current = null
      if (e.type === 'pointercancel') {
        // The system took the finger (a call, a gesture of its own): nothing changes.
        if (raf) cancelAnimationFrame(raf)
        raf = 0
        setDrag(null)
        return
      }
      if (raf) {
        cancelAnimationFrame(raf)
        raf = 0
        if (pending && dragRef.current?.kind !== 'text') flush()
        pending = null
      }
      const d = dragRef.current
      setDrag(null)
      if (!d) return
      if (d.kind === 'move' && d.moved) run({ cmd: 'moveFrames', ids: d.ids.map(Number), dx: d.dx, dy: d.dy })
      else if (d.kind === 'move' && d.lifted) onContextMenu?.(e.clientX, e.clientY)
      else if (d.kind === 'resize' && d.next !== d.box) run({ cmd: 'setBox', id: Number(d.box.id), x: d.next.x, y: d.next.y, w: d.next.w, h: d.next.h, rot: d.box.rot })
      else if (d.kind === 'rotate') run({ cmd: 'setBox', id: Number(d.box.id), x: d.box.x, y: d.box.y, w: d.box.w, h: d.box.h, rot: d.rot })
      else if (d.kind === 'marquee' && (Math.abs(d.x1 - d.x0) > 2 || Math.abs(d.y1 - d.y0) > 2)) run({ cmd: 'selectIn', x0: d.x0, y0: d.y0, x1: d.x1, y1: d.y1, additive: d.additive })
      else if (d.kind === 'text') {
        const p = toSlide(e.clientX, e.clientY)
        run({ cmd: 'textClick', x: p.x, y: p.y, extend: true, count: 1 })
      }
    }
    // A finger's drag follows its pointer events; the mouse's, as on the desktop, mouse events.
    const [moveEvent, upEvent] = pointer === null ? (['mousemove', 'mouseup'] as const) : (['pointermove', 'pointerup'] as const)
    window.addEventListener(moveEvent, move)
    window.addEventListener(upEvent, up)
    if (pointer !== null) window.addEventListener('pointercancel', up)
    return () => {
      if (raf) cancelAnimationFrame(raf)
      window.removeEventListener(moveEvent, move)
      window.removeEventListener(upEvent, up)
      window.removeEventListener('pointercancel', up)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [drag !== null, px])

  const onContext = (e: React.MouseEvent) => {
    e.preventDefault()
    // Android's long press: holding a finger already shows the menu.
    if (fromTouch()) return
    const at = toSlide(e.clientX, e.clientY)
    const word = spelling?.slide === engine.slides[st.active]?.id ? slideWordAt(spelling, at.x, at.y) : null
    if (word) {
      const { clientX: x, clientY: y } = e
      const select = () => run({ cmd: 'selectText', id: Number(word.frame), anchor: [word.path, word.start], focus: [word.path, word.end] })
      // The word is selected, as other apps do, so the correction replaces it.
      select()
      void spellingMenu(word.word, (w) => {
        select()
        run({ cmd: 'insertText', text: w })
      }).then((items) => items.length && setMenu({ x, y, items }))
      return
    }
    if (!st.editing) {
      const p = toSlide(e.clientX, e.clientY)
      const hit = engine.doc.frameAt(p.x, p.y)
      if (hit && !st.frames.includes(hit)) run({ cmd: 'press', x: p.x, y: p.y, additive: false })
      else if (!hit) run({ cmd: 'selectFrames', ids: [] })
    }
    onContextMenu?.(e.clientX, e.clientY)
  }

  // ── Keyboard
  const onKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (composing.current || e.nativeEvent.isComposing) return
    const mod = isMac ? e.metaKey : e.ctrlKey
    const byWord = isMac ? e.altKey : e.ctrlKey
    if (st.editing) {
      const moveTo = (to: string) => run({ cmd: 'moveCaret', to, extend: e.shiftKey })
      switch (e.key) {
        case 'ArrowLeft':
          moveTo(isMac && e.metaKey ? 'lineStart' : byWord ? 'wordLeft' : 'left')
          break
        case 'ArrowRight':
          moveTo(isMac && e.metaKey ? 'lineEnd' : byWord ? 'wordRight' : 'right')
          break
        case 'ArrowUp':
          moveTo(isMac && e.metaKey ? 'start' : 'up')
          break
        case 'ArrowDown':
          moveTo(isMac && e.metaKey ? 'end' : 'down')
          break
        case 'Home':
          moveTo(mod ? 'start' : 'lineStart')
          break
        case 'End':
          moveTo(mod ? 'end' : 'lineEnd')
          break
        case 'Backspace':
          run({ cmd: 'backspace', word: byWord })
          break
        case 'Delete':
          run({ cmd: 'deleteText', word: byWord })
          break
        case 'Enter':
          run({ cmd: e.shiftKey ? 'lineBreak' : 'enter' })
          break
        case 'Tab':
          run({ cmd: 'tab', shift: e.shiftKey })
          break
        case 'Escape':
          run({ cmd: 'endEdit' })
          break
        default: {
          if (!mod || e.altKey) return
          const k = e.key.toLowerCase()
          if (k === 'a') run({ cmd: 'selectAllText' })
          else if (k === 'z') run({ cmd: e.shiftKey ? 'redo' : 'undo' })
          else if (k === 'y' && !isMac) run({ cmd: 'redo' })
          else if (k === 'b' || k === 'i' || k === 'u') toggleText(engine, k)
          else return
        }
      }
      e.preventDefault()
      e.stopPropagation()
      return
    }
    // Objects.
    const nudge = e.shiftKey ? 10 : 1
    const turn = slideKey(e, st.active, engine.slides.length, st.frames.length > 0)
    if (turn !== null) {
      if (turn >= 0 && turn < engine.slides.length && turn !== st.active) run({ cmd: 'setActive', index: turn })
      e.preventDefault()
      e.stopPropagation()
      return
    }
    switch (e.key) {
      case 'Backspace':
      case 'Delete':
        if (!st.frames.length) return
        run({ cmd: 'delete' })
        break
      case 'ArrowLeft':
      case 'ArrowRight':
      case 'ArrowUp':
      case 'ArrowDown': {
        if (!st.frames.length) return
        const dx = e.key === 'ArrowLeft' ? -nudge : e.key === 'ArrowRight' ? nudge : 0
        const dy = e.key === 'ArrowUp' ? -nudge : e.key === 'ArrowDown' ? nudge : 0
        run({ cmd: 'moveFrames', ids: st.frames.map(Number), dx, dy })
        break
      }
      case 'Escape':
        if (!st.frames.length) return
        run({ cmd: 'selectFrames', ids: [] })
        break
      case 'Enter':
      case 'F2': {
        const id = st.frames.length === 1 ? st.frames[0] : null
        if (!id) return
        run({ cmd: 'beginEdit', id: Number(id), x: null, y: null })
        break
      }
      default: {
        if (!mod || e.altKey) return
        const k = e.key.toLowerCase()
        if (k === 'a') run({ cmd: 'selectFrames', ids: engine.elements.map((x) => Number(x.id)) })
        else if (k === 'z') run({ cmd: e.shiftKey ? 'redo' : 'undo' })
        else if (k === 'y' && !isMac) run({ cmd: 'redo' })
        else return
      }
    }
    e.preventDefault()
    e.stopPropagation()
  }

  const onBeforeInput = (e: React.FormEvent<HTMLTextAreaElement>) => {
    const ev = e.nativeEvent as InputEvent
    if (ev.inputType === 'historyUndo' || ev.inputType === 'historyRedo') {
      e.preventDefault()
      run({ cmd: ev.inputType === 'historyUndo' ? 'undo' : 'redo' })
      return
    }
    if (composing.current || (ev.inputType !== 'insertText' && ev.inputType !== 'insertReplacementText')) return
    const text = ev.data ?? ev.dataTransfer?.getData('text/plain') ?? ''
    e.preventDefault()
    if (!text) return
    typeText(text)
  }

  /** Typing goes into the text being edited, or starts editing the one picked text frame. */
  const typeText = (text: string) => {
    if (!engine.state.editing) {
      const id = engine.state.frames.length === 1 ? engine.state.frames[0] : null
      const el = id ? engine.elements.find((x) => x.id === id) : null
      if (!el || !(el.type === 'text' || el.type === 'shape')) return
      engine.run({ cmd: 'beginEdit', id: Number(id), x: null, y: null })
    }
    run({ cmd: 'insertText', text })
  }

  const onCopy = (e: React.ClipboardEvent, cut: boolean) => {
    if (st.editing) {
      const text = engine.doc.copyText()
      if (!text) return
      e.preventDefault()
      e.clipboardData.setData('text/plain', text)
      if (cut) run({ cmd: 'backspace', word: false })
      return
    }
    if (!st.frames.length) return
    const frames = engine.doc.copyFrames()
    e.preventDefault()
    if (frames === '[]') return
    e.clipboardData.setData(SLIDES_CLIPBOARD, frames)
    e.clipboardData.setData('text/plain', engine.elements.filter((x) => st.frames.includes(x.id)).map((x) => x.text).join('\n'))
    if (cut) run({ cmd: 'delete' })
  }

  const onPaste = (e: React.ClipboardEvent) => {
    const frames = e.clipboardData.getData(SLIDES_CLIPBOARD)
    if (frames && !st.editing) {
      e.preventDefault()
      run({ cmd: 'pasteFrames', json: frames })
      return
    }
    const text = e.clipboardData.getData('text/plain')
    if (text && st.editing) {
      e.preventDefault()
      run({ cmd: 'insertText', text: text.replace(/\r\n?/g, '\n') })
    }
  }

  // ── Overlay
  const boxes = drag?.kind === 'resize' ? st.boxes.map((b) => (b.id === drag.box.id ? drag.next : b)) : drag?.kind === 'rotate' ? st.boxes.map((b) => (b.id === drag.box.id ? { ...b, rot: drag.rot } : b)) : st.boxes
  const moveOffset = drag?.kind === 'move' && drag.moved ? { dx: drag.dx, dy: drag.dy } : { dx: 0, dy: 0 }
  const text = st.text
  const caret = text?.caret
  const caretX = caret && text.x + caret[0]
  const caretY = caret && text.y + caret[1]
  useLayoutEffect(() => {
    if (!isMobile || caretX == null || caretY == null) return
    const vp = viewport.current
    const mark = vp?.querySelector('.sc-caret')?.getBoundingClientRect()
    if (!vp || !mark) return
    const box = vp.getBoundingClientRect()
    const inset = 12
    if (mark.left < box.left + inset) vp.scrollLeft += mark.left - box.left - inset
    else if (mark.right > box.right - inset) vp.scrollLeft += mark.right - box.right + inset
    if (mark.top < box.top + inset) vp.scrollTop += mark.top - box.top - inset
    else if (mark.bottom > box.bottom - inset) vp.scrollTop += mark.bottom - box.bottom + inset
  }, [caretX, caretY, px, view.w, view.h])

  const overFrame = frameOverlay && engine.elements.find((x) => x.id === frameOverlay.id)
  // Everyone else on this slide. People who picked the same frame share its outline.
  const slideRev = engine.slides[st.active]?.revision ?? 0
  const remote = useMemo(
    () => places.map((place) => ({ place, o: engine.remoteOverlay(place.at) })),
    [engine, places, st.active, slideRev],
  )
  const peerBoxes = useMemo(
    () => together(remote.flatMap(({ place, o }) => o.boxes.map((b) => ({ place, key: [b.id, b.x, b.y, b.w, b.h, b.rot].join(), item: b })))),
    [remote],
  )
  // Someone typing in a frame is named at their caret, not on the frame too.
  const typing = useMemo(() => new Set(remote.filter(({ o }) => o.text?.caret).map(({ place }) => place.peer.client)), [remote])
  const peerCarets = useMemo(
    () =>
      together(
        remote.flatMap(({ place, o: { text: t } }) => (t?.caret ? [{ place, key: [t.frame, t.x, t.y, t.rot, ...t.caret].join(), item: { t, caret: t.caret } }] : [])),
      ),
    [remote],
  )

  /** Points between a frame and the view's edges, as it shows now. */
  const roomAround = (b: Box): Room => {
    const vp = viewport.current
    const x0 = left + b.x * px - (vp?.scrollLeft ?? 0)
    const y0 = top + b.y * px - (vp?.scrollTop ?? 0)
    return { above: y0, below: view.h - (y0 + b.h * px), left: x0, right: view.w - (x0 + b.w * px) }
  }

  // ── A phone's edit menu over the picked frames, as in Keynote: shown while they're picked and
  // still, and not while a sheet covers the slide (pptx.css). Above them, clear of the rotation
  // knob and handles, where the view has room; else under them, clear of other text boxes; else over.
  const editMenu = isMobile && frameActions && st.frames.length > 0 && st.boxes.length > 0 && !st.editing && !drag && !menu
  const editMenuRef = useRef<HTMLDivElement>(null)
  const [menuPage, setMenuPage] = useState<0 | 1>(0)
  const selectionKey = `${st.active}:${st.frames.join(',')}`
  useEffect(() => {
    setMenuPage(0)
  }, [selectionKey])
  const editable = st.frames.length === 1 && ['text', 'shape', 'table'].includes(engine.elements.find((x) => x.id === st.frames[0])?.type ?? '')
  const editText = () => {
    const b = st.boxes[0]
    if (!b) return
    // The caret at the end of the text, where Keynote's Edit Text puts it.
    run({ cmd: 'beginEdit', id: Number(st.frames[0]), x: b.x + b.w - 1, y: b.y + b.h - 1 })
    focusInput()
  }
  const allActions = editMenu ? frameActions!() : []
  const primaryActions = [...(editable ? [{ label: 'Edit Text', run: editText }] : []), ...allActions.filter((a) => !a.secondary)]
  const secondaryActions = allActions.filter((a) => a.secondary)
  const splitOverflow = secondaryActions.length > 0 && primaryActions.length + secondaryActions.length > 4
  const shownActions = splitOverflow ? (menuPage === 0 ? primaryActions : secondaryActions) : [...primaryActions, ...secondaryActions]

  // Placed after every render, and as a zoomed slide scrolls under it (without a render).
  const placeEditMenu = useRef(() => {})
  placeEditMenu.current = () => {
    const m = editMenuRef.current
    const vp = viewport.current
    if (!m || !vp || !st.boxes.length) return
    const vpRect = vp.getBoundingClientRect()
    const sx = vp.scrollLeft
    const sy = vp.scrollTop
    const x0 = left + Math.min(...st.boxes.map((b) => b.x)) * px
    const x1 = left + Math.max(...st.boxes.map((b) => b.x + b.w)) * px
    const y0 = top + Math.min(...st.boxes.map((b) => b.y)) * px
    const y1 = top + Math.max(...st.boxes.map((b) => b.y + b.h)) * px
    if (isMobile && (x1 < sx || x0 > sx + view.w || y1 < sy || y0 > sy + view.h)) {
      m.style.visibility = 'hidden'
      return
    }
    const knob = st.boxes.length === 1 ? knobPlace(roomAround(st.boxes[0])) : null
    const w = m.offsetWidth
    const h = m.offsetHeight
    // At least 16pt from both screen edges and 8pt inside the canvas viewport.
    const padLeft = Math.max(8, 16 - vpRect.left)
    const padRight = Math.max(8, 16 - (window.innerWidth - vpRect.right))
    const minX = sx + padLeft
    const maxX = Math.max(minX, sx + view.w - padRight - w)
    const clampX = (cx: number) => Math.max(minX, Math.min(maxX, cx))

    // Past the handles' dots (7px radius) + caret tip (7px) + clear breathing gap (8px),
    // and past the rotation knob when it sits on that side.
    const clearHandle = 22
    const clearKnob = (stem: number) => stem + 24
    const upAbove = y0 - (knob?.side === 'above' ? clearKnob(knob.stem) : clearHandle) - h
    const downBelow = y1 + (knob?.side === 'below' ? clearKnob(knob.stem) : clearHandle)
    const canAbove = upAbove >= sy + 6
    const canBelow = downBelow + h <= sy + view.h - 6

    // Measure other elements' rendered content so the menu stays clear of sibling text boxes.
    const obstacles: { x0: number; y0: number; x1: number; y1: number }[] = []
    const surface = slideRef.current?.querySelector('.slide-surface')
    if (surface) {
      const selected = new Set(st.frames)
      for (const gr of surface.querySelectorAll<HTMLElement>(':scope > .gr[data-id]')) {
        if (selected.has(gr.dataset.id!)) continue
        const spans = Array.from(gr.querySelectorAll<HTMLElement>('span')).filter((s) => s.textContent?.trim())
        const targets = spans.length ? spans : [gr]
        let ox0 = Infinity
        let oy0 = Infinity
        let ox1 = -Infinity
        let oy1 = -Infinity
        for (const t of targets) {
          const r = t.getBoundingClientRect()
          if (r.width < 1 || r.height < 1) continue
          ox0 = Math.min(ox0, r.left - vpRect.left + sx)
          oy0 = Math.min(oy0, r.top - vpRect.top + sy)
          ox1 = Math.max(ox1, r.right - vpRect.left + sx)
          oy1 = Math.max(oy1, r.bottom - vpRect.top + sy)
        }
        if (ox0 < ox1 && oy0 < oy1) obstacles.push({ x0: ox0 - 4, y0: oy0 - 4, x1: ox1 + 4, y1: oy1 + 4 })
      }
    }
    const overlapArea = (cx: number, cy: number) => {
      let area = 0
      for (const o of obstacles) {
        const iw = Math.min(cx + w, o.x1) - Math.max(cx, o.x0)
        const ih = Math.min(cy + h, o.y1) - Math.max(cy, o.y0)
        if (iw > 0 && ih > 0) area += iw * ih
      }
      return area
    }

    const mid = isMobile ? (Math.max(sx, x0) + Math.min(sx + view.w, x1)) / 2 : (x0 + x1) / 2
    const centeredX = clampX(mid - w / 2)
    // Candidate positions for a given side: centered first, then shifted horizontally past any
    // blocking text box while still pointing at the selected box.
    const pickOnSide = (cy: number): { x: number; area: number } => {
      const cArea = overlapArea(centeredX, cy)
      if (cArea === 0) return { x: centeredX, area: 0 }
      let best = { x: centeredX, area: cArea, dist: 0 }
      const tries: number[] = []
      for (const o of obstacles) {
        if (cy + h <= o.y0 || cy >= o.y1) continue
        tries.push(clampX(o.x1 + 8), clampX(o.x0 - 8 - w))
      }
      for (const tx of tries) {
        // Must still overlap the selected shape horizontally so the caret attaches to it cleanly.
        if (Math.min(tx + w, x1) - Math.max(tx, x0) < 28) continue
        const a = overlapArea(tx, cy)
        const d = Math.abs(tx - centeredX)
        if (a < best.area || (a === best.area && d < best.dist)) best = { x: tx, area: a, dist: d }
      }
      return { x: best.x, area: best.area }
    }

    const clearSide = (cy: number, above: boolean) => {
      const first = pickOnSide(cy)
      if (!isMobile || first.area === 0) return { ...first, y: cy }
      // Keep the menu close to the frame, but make room for writing beside it.
      let best = { ...first, y: cy }
      for (const o of obstacles) {
        const y = above ? o.y0 - h - 4 : o.y1 + 4
        const distance = above ? cy - y : y - cy
        if (distance <= 0 || distance > 44 || y < sy + 6 || y + h > sy + view.h - 6) continue
        const next = pickOnSide(y)
        if (next.area < best.area || (next.area === best.area && distance < Math.abs(best.y - cy))) best = { ...next, y }
      }
      return best
    }

    let x = centeredX
    let y: number
    let side: string
    if (canAbove) {
      const above = clearSide(upAbove, true)
      if (above.area === 0 || !canBelow) {
        ;[x, y, side] = [above.x, above.y, 'above']
      } else {
        const below = clearSide(downBelow, false)
        ;[x, y, side] = below.area < above.area ? [below.x, below.y, 'below'] : [above.x, above.y, 'above']
      }
    } else if (canBelow) {
      const below = clearSide(downBelow, false)
      ;[x, y, side] = [below.x, below.y, 'below']
    } else {
      ;[x, y, side] = [centeredX, Math.max(sy + 6, Math.min(y0 + 12, sy + view.h - h - 6)), 'over']
    }

    // Aim the caret at the selected shape: centered on `mid` when the menu is centered, or
    // centered on the menu itself (within the shape's span and clear of resize handles) when the
    // menu shifted sideways to avoid another text box.
    const overlapLo = Math.max(x + 16, x0 + 18)
    const overlapHi = Math.min(x + w - 16, x1 - 18)
    const shifted = Math.abs(x - centeredX) > 12
    let targetX = shifted ? x + w / 2 : mid
    if (overlapLo <= overlapHi) {
      targetX = Math.max(overlapLo, Math.min(overlapHi, targetX))
      if (shifted && Math.abs(targetX - mid) < 16) {
        if (mid + 18 <= overlapHi) targetX = mid + 18
        else if (mid - 18 >= overlapLo) targetX = mid - 18
      }
    }
    const arrowX = Math.max(16, Math.min(w - 16, targetX - x))

    m.style.left = `${x}px`
    m.style.top = `${y}px`
    m.style.setProperty('--arrow-x', `${arrowX}px`)
    m.dataset.side = side
    m.style.visibility = 'visible'
  }
  useLayoutEffect(() => placeEditMenu.current())

  // The input sits at the caret, so an input method's window opens there.
  const inputStyle: React.CSSProperties = caret && text ? { left: left + (text.x + caret[0]) * px, top: top + (text.y + caret[1]) * px, height: caret[2] * px, fontSize: Math.max(10, caret[2] * px * 0.7) } : {}

  return (
    <div
      className="sc-viewport"
      onScroll={editMenu ? () => placeEditMenu.current() : undefined}
      ref={(el) => {
        viewport.current = el
        if (viewportRef) viewportRef.current = el
      }}
    >
      <div ref={stageRef} className="sc-stage" style={{ width: stageW, height: stageH }} onMouseDown={onMouseDown} onPointerDown={isMobile ? onPointerDown : undefined} onContextMenu={onContext}>
        <div
          className="sc-slide"
          ref={(el) => {
            slideRef.current = el
            if (wrapperRef) wrapperRef.current = el
          }}
          // A phone's slide is a whole number of points: past the scaled drawing's last fraction
          // of a pixel, the white behind it showed as a line down one side.
          style={isMobile ? { left: Math.round(left), top: Math.round(top), width: Math.floor(sw), height: Math.floor(sh) } : { left, top, width: sw, height: sh }}
        >
          <div className="slide-surface" style={{ width: engine.width, height: engine.height, transform: `scale(${px})` }} dangerouslySetInnerHTML={{ __html: html }} />
        </div>
        <div className="sc-overlay" style={{ left, top, width: engine.width, height: engine.height, transform: `scale(${px})` }}>
          {boxes.map((b) => (
            <div
              key={b.id}
              className={`sc-box ${st.editing === b.id ? 'editing' : ''}`}
              style={{ left: b.x + moveOffset.dx, top: b.y + moveOffset.dy, width: b.w, height: b.h, rotate: `${b.rot}deg`, borderWidth: 1.5 / px }}
            >
              {boxes.length === 1 && !st.editing && !isMobile && (
                <>
                  {HANDLES.map((h) => (
                    <div key={h} className="sc-handle" data-handle={h} style={{ ...handlePlace(h, b.w, b.h), width: 9 / px, height: 9 / px, margin: `${-5 / px}px 0 0 ${-5 / px}px`, borderWidth: 1.5 / px, cursor: `${cursorFor(h, b.rot)}` }} />
                  ))}
                  <div className="sc-rotate" data-handle="rot" style={{ top: -26 / px, width: 11 / px, height: 11 / px, marginLeft: -6 / px, borderWidth: 1.5 / px }} />
                </>
              )}
              {boxes.length === 1 && !st.editing && isMobile && <FingerHandles box={b} px={px} room={roomAround(b)} />}
            </div>
          ))}
          {spelling?.slide === engine.slides[st.active]?.id && (!drag || drag.kind === 'text' || drag.kind === 'marquee') && (
            <div className="sc-spelling" style={{ ['--sc-px' as string]: 1 / px }}>
              {spelling.boxes.map((b) => (
                <div key={b.frame} style={{ position: 'absolute', left: b.x, top: b.y, width: b.w, height: b.h, rotate: `${b.rot}deg`, transformOrigin: '50% 50%' }}>
                  {b.rects.map((r, i) => (
                    <div key={i} className="sc-squiggle" style={{ left: r[1], top: r[2], width: r[3], height: r[4] }} />
                  ))}
                </div>
              ))}
            </div>
          )}
          {text && (
            <div style={{ position: 'absolute', left: text.x, top: text.y, width: text.w, height: text.h, rotate: `${text.rot}deg`, transformOrigin: '50% 50%' }}>
              {text.rects.map((r, i) => (
                <div key={i} className="sc-text-sel" style={{ left: r[0], top: r[1], width: r[2], height: r[3] }} />
              ))}
              {caret && <div key={engine.tick} className="sc-caret" style={{ left: caret[0], top: caret[1], height: caret[2], width: 1.5 / px }} />}
            </div>
          )}
          {peerBoxes.map(({ peers, moves, item: b }) => (
            <PeerBox
              key={`${peers[0].client}:${b.id}`}
              peers={peers}
              moves={moves}
              scale={1 / px}
              named={peers.filter((p) => !typing.has(p.client))}
              style={{ left: b.x, top: b.y, width: b.w, height: b.h, rotate: `${b.rot}deg` }}
            />
          ))}
          {remote.map(({ place: { peer }, o: { text: t } }) =>
            t?.rects.length ? (
              <div key={peer.client} style={{ position: 'absolute', left: t.x, top: t.y, width: t.w, height: t.h, rotate: `${t.rot}deg`, transformOrigin: '50% 50%' }}>
                {t.rects.map((r, i) => (
                  <PeerSelection key={i} peer={peer} style={{ left: r[0], top: r[1], width: r[2], height: r[3] }} />
                ))}
              </div>
            ) : null,
          )}
          {peerCarets.map(({ peers, moves, item: { t, caret } }) => (
            <div key={peers[0].client} style={{ position: 'absolute', left: t.x, top: t.y, width: t.w, height: t.h, rotate: `${t.rot}deg`, transformOrigin: '50% 50%' }}>
              <PeerCaret peers={peers} moves={moves} scale={1 / px} style={{ left: caret[0], top: caret[1], height: caret[2] }} />
            </div>
          ))}
          {drag?.kind === 'marquee' && (
            <div className="sc-marquee" style={{ left: Math.min(drag.x0, drag.x1), top: Math.min(drag.y0, drag.y1), width: Math.abs(drag.x1 - drag.x0), height: Math.abs(drag.y1 - drag.y0) }} />
          )}
        </div>
        {frameOverlay && overFrame && (
          <div className="sc-frame-overlay" style={{ left: left + overFrame.x * px, top: top + overFrame.y * px, width: overFrame.width * px, height: overFrame.height * px, rotate: `${overFrame.rotation}deg` }}>
            {frameOverlay.node}
          </div>
        )}
        <textarea
          ref={inputRef}
          className="sc-input"
          data-engine-input=""
          aria-label="Slide"
          autoCapitalize="off"
          autoComplete="off"
          autoCorrect="off"
          spellCheck={false}
          style={inputStyle}
          onKeyDown={onKeyDown}
          onBeforeInput={onBeforeInput}
          onInput={() => {
            const input = inputRef.current!
            if (composing.current || !input.value) return
            const v = input.value
            input.value = ''
            typeText(v)
          }}
          onCompositionStart={() => {
            composing.current = true
            inputRef.current?.classList.add('composing')
          }}
          onCompositionEnd={(e) => {
            composing.current = false
            const input = inputRef.current!
            input.classList.remove('composing')
            const v = e.data || input.value
            input.value = ''
            if (v) typeText(v)
          }}
          onCopy={(e) => onCopy(e, false)}
          onCut={(e) => onCopy(e, true)}
          onPaste={onPaste}
        />
      </div>
      {caption && Math.abs(scale - 1) < 0.001 && (
        <div className="sc-caption" style={{ top: Math.round(top + sh) }}>
          {caption}
        </div>
      )}
      {editMenu && (
        // Placed once it's measured (above); hidden until then.
        <div ref={editMenuRef} className="sc-edit-menu" role="menu" style={{ visibility: 'hidden' }} onMouseDown={(e) => e.preventDefault()} onPointerDown={(e) => e.stopPropagation()}>
          {splitOverflow && menuPage === 1 && (
            <button type="button" role="menuitem" className="sc-edit-more" aria-label="Back" onClick={() => setMenuPage(0)}>
              <ChevronLeft size={16} />
            </button>
          )}
          {shownActions.map((a) => (
            <button key={a.label} type="button" role="menuitem" onClick={a.run}>
              {a.label}
            </button>
          ))}
          {splitOverflow && menuPage === 0 && (
            <button type="button" role="menuitem" className="sc-edit-more" aria-label="More" onClick={() => setMenuPage(1)}>
              <ChevronRight size={16} />
            </button>
          )}
        </div>
      )}
      {menu && (
        <PopoverMenu
          anchor={menu}
          items={menu.items}
          onClose={() => {
            setMenu(null)
            inputRef.current?.focus({ preventScroll: true })
          }}
        />
      )}
    </div>
  )
}

/** ⌘B, ⌘I and ⌘U: turn the style on unless the frame's text already has it. */
export function toggleText(engine: SlidesEngine, key: 'b' | 'i' | 'u') {
  const id = engine.state.editing ?? engine.state.frames[0]
  const el = engine.elements.find((x) => x.id === id)
  const s = el?.textStyle
  const field = key === 'b' ? 'bold' : key === 'i' ? 'italic' : 'underline'
  engine.run({ cmd: 'textStyle', patch: { [field]: !s?.[field] } })
}

/**
 * The slide a key turns to, or null when it isn't for turning slides. Page Up and Page Down
 * always turn; the arrow keys, Home and End only when no object is picked (the arrows move a picked one).
 */
function slideKey(e: React.KeyboardEvent, active: number, count: number, picked: boolean): number | null {
  if (e.shiftKey || e.altKey || e.ctrlKey || e.metaKey) return null
  switch (e.key) {
    case 'PageDown':
      return active + 1
    case 'PageUp':
      return active - 1
  }
  if (picked) return null
  switch (e.key) {
    case 'ArrowRight':
    case 'ArrowDown':
      return active + 1
    case 'ArrowLeft':
    case 'ArrowUp':
      return active - 1
    case 'Home':
      return 0
    case 'End':
      return count - 1
  }
  return null
}

function isPicture(engine: SlidesEngine, id: string) {
  return engine.elements.find((x) => x.id === id)?.type === 'image'
}

/**
 * A picked frame's handles for a finger: 12-point dots, each with a 44-point target that leans
 * out of the frame, so the middle of a small frame is still there to drag. Every side has its
 * middle handle while the side keeps it clear of the corners' dots (a one-line text box's left
 * and right ones set how wide its text runs); one that's too short is hidden rather than
 * removed: WebKit sends a touch's moves to the element it started on, and a removed one never
 * passes them on.
 */
function FingerHandles({ box: b, px, room }: { box: Box; px: number; room: Room }) {
  const k = 1 / px
  const knob = knobPlace(room)
  const shown = (h: HandleName) => h.length === 2 || (h === 'n' || h === 's' ? b.w : b.h) * px >= SIDE_MIN
  const target = (ox: number, oy: number): React.CSSProperties => ({ width: TARGET * k, height: TARGET * k, translate: `calc(-50% + ${ox * LEAN * k}px) calc(-50% + ${oy * LEAN * k}px)` })
  // The knob and the stem that ties it to the frame's edge, in the frame's own pixels.
  const at = knob.side === 'above' ? { left: b.w / 2, top: -knob.stem * k } : knob.side === 'right' ? { left: b.w + knob.stem * k, top: 0 } : knob.side === 'left' ? { left: -knob.stem * k, top: 0 } : { left: b.w / 2, top: b.h + knob.stem * k }
  const stem: React.CSSProperties =
    knob.side === 'above' || knob.side === 'below'
      ? { left: b.w / 2, top: knob.side === 'above' ? -knob.stem * k : b.h, width: 1.5 * k, height: knob.stem * k, marginLeft: -0.75 * k }
      : { left: knob.side === 'right' ? b.w : -knob.stem * k, top: 0, width: knob.stem * k, height: 1.5 * k, marginTop: -0.75 * k }
  return (
    <>
      <div className="sc-rotate-stem" style={stem} />
      {FINGER_ORDER.map((h) => (
        <div key={h} className={`sc-handle sc-finger ${shown(h) ? '' : 'sc-off'}`} data-handle={h} style={{ ...handlePlace(h, b.w, b.h), width: 12 * k, height: 12 * k, margin: `${-6 * k}px 0 0 ${-6 * k}px`, borderWidth: 2 * k }}>
          <i className="sc-target" style={target(h.includes('w') ? -1 : h.includes('e') ? 1 : 0, h.includes('n') ? -1 : h.includes('s') ? 1 : 0)} />
        </div>
      ))}
      <div className="sc-rotate sc-finger" data-handle="rot" style={{ ...at, width: 14 * k, height: 14 * k, margin: `${-7 * k}px 0 0 ${-7 * k}px`, borderWidth: 2 * k }}>
        <i className="sc-target" style={target(knob.side === 'right' ? 0.5 : knob.side === 'left' ? -0.5 : 0, knob.side === 'below' ? 0.5 : knob.side === 'above' ? -0.5 : 0)} />
      </div>
    </>
  )
}

/** Points between a picked frame's edges and the view's edges. */
interface Room {
  above: number
  below: number
  left: number
  right: number
}

/** The sides' handles first, so on a short side, where the targets overlap, a corner's stays on top. */
const FINGER_ORDER: HandleName[] = ['n', 'e', 's', 'w', 'nw', 'ne', 'se', 'sw']
/** A side's middle handle needs this many points along the side, to stay clear of the corners' dots. */
const SIDE_MIN = 30
/** The rotation knob's stem: up to this long, and no shorter than this, which clears the edge's middle handle. */
const STEM = 30
const STEM_MIN = 22
/** The knob's radius and a margin from the view's edge. */
const KNOB_CLEAR = 10

/**
 * Where the rotation knob goes: above the frame, on a stem as long as the room allows; when a
 * frame runs up to the view's top (a title), out to its right or left side, beside the slide's
 * text rather than on it; under it only when there's no other room, as for a frame that fills
 * the view.
 */
function knobPlace(room: Room): { side: 'above' | 'right' | 'left' | 'below'; stem: number } {
  const fit = (r: number) => Math.min(STEM, r - KNOB_CLEAR)
  if (fit(room.above) >= STEM_MIN) return { side: 'above', stem: fit(room.above) }
  if (fit(room.right) >= STEM_MIN) return { side: 'right', stem: fit(room.right) }
  if (fit(room.left) >= STEM_MIN) return { side: 'left', stem: fit(room.left) }
  return { side: 'below', stem: Math.max(STEM_MIN, Math.min(STEM, room.below - KNOB_CLEAR)) }
}

/** The angle in degrees from the middle of `b` to `p`. */
function angleFrom(b: Box, p: { x: number; y: number }) {
  return (Math.atan2(p.y - (b.y + b.h / 2), p.x - (b.x + b.w / 2)) * 180) / Math.PI
}

/** A handle's place on a box `w` by `h`. */
function handlePlace(h: HandleName, w: number, hh: number): React.CSSProperties {
  const x = h.includes('w') ? 0 : h.includes('e') ? w : w / 2
  const y = h.includes('n') ? 0 : h.includes('s') ? hh : hh / 2
  return { left: x, top: y }
}

function cursorFor(h: HandleName, rot: number) {
  const order: HandleName[] = ['n', 'ne', 'e', 'se', 's', 'sw', 'w', 'nw']
  const cursors = ['ns-resize', 'nesw-resize', 'ew-resize', 'nwse-resize']
  const i = (order.indexOf(h) + Math.round(rot / 45) + 8) % 8
  return cursors[i % 4]
}

/**
 * A box resized by dragging handle `h` by (`dx`, `dy`) slide pixels, measured along the box's
 * own (possibly rotated) axes; the opposite edge or corner stays put. `keep` keeps proportions.
 */
function resized(b: Box, h: HandleName, dx: number, dy: number, keep: boolean): Box {
  const a = (-b.rot * Math.PI) / 180
  const lx = dx * Math.cos(a) - dy * Math.sin(a)
  const ly = dx * Math.sin(a) + dy * Math.cos(a)
  let w = b.w
  let hh = b.h
  if (h.includes('e')) w = b.w + lx
  if (h.includes('w')) w = b.w - lx
  if (h.includes('s')) hh = b.h + ly
  if (h.includes('n')) hh = b.h - ly
  w = Math.max(4, w)
  hh = Math.max(4, hh)
  if (keep && (h.length === 2 || keep)) {
    const k = Math.max(w / b.w, hh / b.h)
    if (h.length === 2) {
      w = b.w * k
      hh = b.h * k
    }
  }
  // Keep the opposite corner fixed, in slide coordinates.
  const fx = h.includes('w') ? 1 : h.includes('e') ? 0 : 0.5
  const fy = h.includes('n') ? 1 : h.includes('s') ? 0 : 0.5
  const rot = (b.rot * Math.PI) / 180
  const anchor = (bw: number, bh: number, x: number, y: number) => {
    const cx = x + bw / 2
    const cy = y + bh / 2
    const ox = fx * bw - bw / 2
    const oy = fy * bh - bh / 2
    return { x: cx + ox * Math.cos(rot) - oy * Math.sin(rot), y: cy + ox * Math.sin(rot) + oy * Math.cos(rot) }
  }
  const fixed = anchor(b.w, b.h, b.x, b.y)
  const moved = anchor(w, hh, b.x, b.y)
  return { ...b, x: b.x + fixed.x - moved.x, y: b.y + fixed.y - moved.y, w, h: hh }
}
