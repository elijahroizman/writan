// The slide being edited: drawn from the engine, with the selected frames' boxes and handles
// over it. Click picks a frame (shift or ⌘ adds), dragging moves it, handles resize and rotate
// it, dragging on empty slide picks what's inside, and a double-click (or typing on a picked
// text frame) edits its text, with the caret and selection drawn inside the frame.

import type { ReactNode } from 'react'
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { PeerBox, PeerCaret, PeerSelection, together } from '../../collab/cursors'
import { usePlaces } from '../../collab/state'
import type { MenuEntry } from '../../components/ui'
import { PopoverMenu } from '../../components/ui'
import { canAutoFocusEditor, registerActiveEditorFocus } from '../../lib/editorFocus'
import { isMac } from '../../lib/platform'
import { pastesPlain, putRich, richIn, type RichPara } from '../../lib/richText'
import { spellingMenu } from '../../lib/spelling'
import { isPainting, paintSelection, usePainter, usePainting } from '../painter'
import { useEngineSelector } from '../selector'
import { useDarkPage } from '../pageColors'
import { useCaretBlink } from '../caretBlink'
import { SLIDES_CLIPBOARD } from '../shapeClipboard'
import { textKey } from '../textKeys'
import { cursorFor, handlePlace, HANDLES, resized, turnedTo, type HandleName } from '../frame'
import { usePhotos } from './photos'
import type { Adjusting, Box, Element, LinePreview, LineSites, SelectedText, SlideComment, SlidesEngine } from './engine'
import { CommentMarks, type CommentMarksProps } from './CommentMarks'
import { DESIGNS } from './engine'
import type { SlideSpelling } from './spelling'
import { slideWordAt, watchSlideSpelling } from './spelling'
import './slides.css'

export { SLIDES_CLIPBOARD }

/** What copied text is on the clipboard as for another slide, whose boxes it follows where it says nothing itself. */
const SLIDE_TEXT_CLIPBOARD = 'application/x-writan-slide-text'

interface Props {
  engine: SlidesEngine
  /** Zoom relative to fitting the slide in the view (1 fits). */
  scale: number
  /** Space around the slide when it fits. */
  padding?: number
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
  /** What the marks of the slide's comments do. Without it there are none. */
  comments?: CommentMarksProps
  /** More over the slide, given where it is and how many screen pixels a slide pixel takes. */
  over?: (at: { left: number; top: number; px: number }) => ReactNode
}

const NO_COMMENTS: SlideComment[] = []
const NO_ELEMENTS: Element[] = []

type Drag =
  | { kind: 'move'; ids: string[]; x0: number; y0: number; dx: number; dy: number; moved: boolean; lines: LinePreview[] }
  | { kind: 'end'; id: string; side: 0 | 1; shapes: LineSites[]; over: LineSites | null; at: { x: number; y: number; to: [string, number] | null } | null; next: LinePreview | null }
  | { kind: 'resize'; box: Box; handle: HandleName; x0: number; y0: number; next: Box; keep: boolean }
  | { kind: 'rotate'; box: Box; rot: number }
  | { kind: 'adjust'; id: string; handle: number; next: Adjusting | null }
  | { kind: 'marquee'; x0: number; y0: number; x1: number; y1: number; additive: boolean }
  | { kind: 'text'; x0: number; y0: number; moved: boolean }

/** Whether the format painter has a shape's or a table's look, not only text's. */
const paintsShapes = () => {
  const { shape, table } = JSON.parse(usePainter.getState().copied.slides?.look ?? '{}')
  return !!(shape || table)
}

export const SlideCanvas = memo(function SlideCanvas({ engine, scale, padding = 40, active, onContextMenu, viewportRef, wrapperRef, onPixelScale, onOpenFrame, frameOverlay, comments, over }: Props) {
  const viewport = useRef<HTMLDivElement | null>(null)
  const slideRef = useRef<HTMLDivElement | null>(null)
  const inputRef = useRef<HTMLTextAreaElement>(null)
  const [view, setView] = useState({ w: 800, h: 600 })
  const [drag, setDrag] = useState<Drag | null>(null)
  const dragRef = useRef<Drag | null>(null)
  dragRef.current = drag
  const composing = useRef(false)
  const [spelling, setSpelling] = useState<SlideSpelling | null>(null)
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuEntry[] } | null>(null)

  const overlayId = frameOverlay?.id ?? null
  const canvasState = useEngineSelector(
    engine,
    (e) => {
      const s = e.state
      const slide = e.slideAt(s.active)
      const over = overlayId ? (e.elements.find((x) => x.id === overlayId) ?? null) : null
      return {
        active: s.active,
        slideId: slide?.id ?? null,
        slideRev: slide?.revision ?? 0,
        paintVersion: e.paintVersion,
        frames: s.frames,
        editing: s.editing,
        boxes: s.boxes,
        handles: s.handles,
        text: s.text,
        comments: (slide && 'comments' in slide && slide.comments) || NO_COMMENTS,
        // Only for where their marks go.
        elements: slide && 'comments' in slide && slide.comments ? e.elements : NO_ELEMENTS,
        overFrame: over ? { x: over.x, y: over.y, width: over.width, height: over.height, rotation: over.rotation } : null,
      }
    },
    null,
  )!
  const caretRef = useRef<HTMLDivElement>(null)
  const showCaret = useCaretBlink(caretRef, inputRef, canvasState.text)
  // A click or key that leaves the caret where it is renders nothing.
  useEffect(() => engine.subscribe(showCaret), [engine, showCaret])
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
  const top = (stageH - sh) / 2
  useEffect(() => {
    onPixelScale?.(px)
  }, [px, onPixelScale])

  useEffect(() => {
    if (!active) return
    const focus = () => inputRef.current?.focus({ preventScroll: true })
    if (canAutoFocusEditor()) focus()
    return registerActiveEditorFocus(focus)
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
  // With a dark page, a light slide is drawn in its colors (engine/pageColors.ts).
  useDarkPage()
  const { html: drawn, paper } = engine.screenHtml(canvasState.active)
  const html = engine.photos.html(drawn)
  usePhotos(engine.photos, slideRef, html, px)
  // Going from slide to slide, the next one that way is likely to be next.
  const cameFrom = useRef(canvasState.active)
  useEffect(() => {
    engine.photos.editorPixels = px * window.devicePixelRatio
    const step = Math.sign(canvasState.active - cameFrom.current)
    cameFrom.current = canvasState.active
    if (!step) return
    const id = window.setTimeout(() => engine.preparePhotos(canvasState.active + step), 0)
    return () => window.clearTimeout(id)
  }, [engine, canvasState.active, px])
  // In a tab that's not showing, only the slide's own photos stay.
  useEffect(() => {
    if (!active) engine.photos.trim(0)
  }, [engine, active])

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
      const redrawn = drag?.kind === 'move' ? drag.lines.some((l) => l.id === el.dataset.id) : drag?.kind === 'end' && !!drag.next && drag.id === el.dataset.id
      el.style.visibility = redrawn ? 'hidden' : ''
    }
  }, [drag, html])

  const run = <T,>(cmd: Record<string, unknown> & { cmd: string }) => engine.run<T>(cmd)

  // ── Pointer
  const onMouseDown = (e: React.MouseEvent) => {
    if (e.button !== 0) return
    e.preventDefault()
    inputRef.current?.focus({ preventScroll: true })
    const p = toSlide(e.clientX, e.clientY)
    const target = e.target as HTMLElement
    const adjust = target.closest<HTMLElement>('[data-adjust]')?.dataset.adjust
    if (adjust && st.boxes.length === 1) {
      if (!engine.commandsHere) void engine.loadCommands().catch(() => {})
      setDrag({ kind: 'adjust', id: st.boxes[0].id, handle: Number(adjust), next: null })
      return
    }
    const end = target.closest<HTMLElement>('[data-end]')?.dataset.end
    if (end && st.boxes.length === 1) {
      if (!engine.commandsHere) void engine.loadCommands().catch(() => {})
      setDrag({ kind: 'end', id: st.boxes[0].id, side: end === '1' ? 1 : 0, shapes: engine.lineSites(), over: null, at: null, next: null })
      return
    }
    const handle = target.closest<HTMLElement>('[data-handle]')?.dataset.handle as HandleName | 'rot' | undefined
    if (handle && st.boxes.length === 1) {
      const box = st.boxes[0]
      if (handle === 'rot') setDrag({ kind: 'rotate', box, rot: box.rot })
      else setDrag({ kind: 'resize', box, handle, x0: p.x, y0: p.y, next: box, keep: false })
      return
    }
    const additive = e.shiftKey || (isMac ? e.metaKey : e.ctrlKey)
    // PowerPoint's equations are in a shape's text.
    const opensEquation = (id: string) => run<boolean>({ cmd: 'pickEquation', id: Number(id), x: p.x, y: p.y }) && !!onOpenFrame?.(id)
    if (st.editing) {
      const inEditing = engine.doc.frameAt(p.x, p.y) === st.editing
      if (inEditing && !(isPainting(engine) && paintsShapes())) {
        if (e.detail === 2 && opensEquation(st.editing)) return
        run({ cmd: 'textClick', x: p.x, y: p.y, extend: e.shiftKey, count: e.detail })
        setDrag({ kind: 'text', x0: p.x, y0: p.y, moved: false })
        return
      }
    }
    if (isPainting(engine)) {
      // Text's formatting goes on what's dragged over in a shape, or the word clicked there, and a
      // shape's on the whole shape, or on all that a drag on the slide goes around.
      const hit = run<string | null>({ cmd: 'press', x: p.x, y: p.y, additive: false })
      const text = !!hit && !paintsShapes() && run<boolean>({ cmd: 'beginEdit', id: Number(hit), x: p.x, y: p.y })
      if (text) setDrag({ kind: 'text', x0: p.x, y0: p.y, moved: false })
      else if (hit) paintSelection(engine)
      else setDrag({ kind: 'marquee', x0: p.x, y0: p.y, x1: p.x, y1: p.y, additive: false })
      return
    }
    const hit = run<string | null>({ cmd: 'press', x: p.x, y: p.y, additive })
    if (hit && e.detail >= 2) {
      const el = engine.elements.find((x) => x.id === hit)
      if (!additive && el?.mathTag && onOpenFrame?.(hit)) return
      if (el && (el.type === 'text' || el.type === 'shape' || el.type === 'table')) {
        if (!additive && opensEquation(hit)) return
        run({ cmd: 'beginEdit', id: Number(hit), x: p.x, y: p.y })
        return
      }
      if (!additive && onOpenFrame?.(hit)) return
    }
    if (hit && !additive) setDrag({ kind: 'move', ids: engine.state.frames, x0: p.x, y0: p.y, dx: 0, dy: 0, moved: false, lines: [] })
    else if (!hit) setDrag({ kind: 'marquee', x0: p.x, y0: p.y, x1: p.x, y1: p.y, additive })
  }

  useEffect(() => {
    if (!drag) return
    let raf = 0
    let pending: { clientX: number; clientY: number; shiftKey: boolean } | null = null
    // What letting go reads, which may be before the next render.
    const set = (next: Drag) => {
      dragRef.current = next
      setDrag(next)
    }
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
          const moved = d.moved || Math.hypot(dx, dy) * px > 3
          set({ ...d, dx, dy, moved, lines: moved ? engine.linesFollowing(d.ids, dx, dy) : [] })
          break
        }
        case 'resize':
          set({ ...d, next: resized(d.box, d.handle, p.x - d.x0, p.y - d.y0, ev.shiftKey || isPicture(engine, d.box.id)) })
          break
        case 'rotate': {
          set({ ...d, rot: turnedTo(d.box, p.x, p.y, ev.shiftKey) })
          break
        }
        case 'end': {
          const { over, site } = siteAt(d.shapes, p.x, p.y, 14 / px)
          const [x, y] = over && site !== null ? over[2][site] : [p.x, p.y]
          const to: [string, number] | null = over && site !== null ? [over[0], site] : null
          set({ ...d, over, at: { x, y, to }, next: engine.lineDragged(d.id, d.side, x, y, to) })
          break
        }
        case 'adjust':
          set({ ...d, next: engine.adjusting(d.handle, p.x, p.y) })
          break
        case 'marquee':
          set({ ...d, x1: p.x, y1: p.y })
          break
        case 'text':
          // Until it moves, a double-click keeps the word it picked.
          if (!d.moved && Math.hypot(p.x - d.x0, p.y - d.y0) * px <= 3) break
          if (!d.moved) set({ ...d, moved: true })
          run({ cmd: 'textDrag', x: p.x, y: p.y })
          break
      }
    }
    const move = (e: MouseEvent) => {
      pending = { clientX: e.clientX, clientY: e.clientY, shiftKey: e.shiftKey }
      if (!raf) raf = requestAnimationFrame(flush)
    }
    const up = (e: MouseEvent) => {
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
      else if (d.kind === 'resize' && d.next !== d.box) run({ cmd: 'setBox', id: Number(d.box.id), x: d.next.x, y: d.next.y, w: d.next.w, h: d.next.h, rot: d.box.rot })
      else if (d.kind === 'rotate') run({ cmd: 'setBox', id: Number(d.box.id), x: d.box.x, y: d.box.y, w: d.box.w, h: d.box.h, rot: d.rot })
      else if (d.kind === 'end' && d.at) run({ cmd: 'lineEnd', id: Number(d.id), side: d.side, x: d.at.x, y: d.at.y, to: d.at.to && [Number(d.at.to[0]), d.at.to[1]] })
      else if (d.kind === 'adjust' && d.next) run({ cmd: 'adjust', id: Number(d.id), values: d.next.values })
      else if (d.kind === 'marquee' && (Math.abs(d.x1 - d.x0) > 2 || Math.abs(d.y1 - d.y0) > 2)) run({ cmd: 'selectIn', x0: d.x0, y0: d.y0, x1: d.x1, y1: d.y1, additive: d.additive })
      else if (d.kind === 'text' && d.moved) {
        const p = toSlide(e.clientX, e.clientY)
        run({ cmd: 'textDrag', x: p.x, y: p.y })
      }
      if (d.kind === 'marquee' || d.kind === 'text') paintSelection(engine)
    }
    window.addEventListener('mousemove', move)
    window.addEventListener('mouseup', up)
    return () => {
      if (raf) cancelAnimationFrame(raf)
      window.removeEventListener('mousemove', move)
      window.removeEventListener('mouseup', up)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [drag !== null, px])

  const onContext = (e: React.MouseEvent) => {
    e.preventDefault()
    const at = toSlide(e.clientX, e.clientY)
    const word = spelling?.slide === engine.slideAt(st.active)?.id ? slideWordAt(spelling, at.x, at.y) : null
    if (word) {
      const { clientX: x, clientY: y } = e
      const anchor = [word.path, word.start]
      const focus = [word.path, word.end]
      const slide = engine.slideAt(st.active)?.id
      // Only while the same whole word is still where it was: typing may have changed it since.
      const letter = (c: string | undefined) => !!c && /[\p{L}\p{M}\p{N}]/u.test(c)
      const stillThere = () =>
        engine.slideAt(engine.state.active)?.id === slide &&
        (JSON.parse(engine.doc.slideText()) as { frame: string; path: number[]; text: string }[]).some(
          (t) =>
            t.frame === word.frame &&
            t.path.join() === word.path.join() &&
            t.text.slice(word.start, word.end) === word.word &&
            !letter(t.text[word.start - 1]) &&
            !letter(t.text[word.end]),
        )
      if (!stillThere()) return
      // The word is selected, as other apps do. A word in a group can't be, as its text isn't
      // edited in place, and the correction replaces the word wherever it is.
      run({ cmd: 'selectText', id: Number(word.frame), anchor, focus })
      void spellingMenu(word.word, (w) => stillThere() && run({ cmd: 'replaceText', id: Number(word.frame), anchor, focus, text: w })).then(
        (items) => items.length && setMenu({ x, y, items }),
      )
      return
    }
    if (!st.editing) {
      const p = toSlide(e.clientX, e.clientY)
      const hit = engine.doc.frameAt(p.x, p.y)
      if (hit && !st.frames.includes(hit)) run({ cmd: 'press', x: p.x, y: p.y, additive: false })
      else if (!hit) run({ cmd: 'selectFrames', ids: [] })
      if (hit && !engine.doc.selectedEquation()) run({ cmd: 'pickEquation', id: Number(hit), x: p.x, y: p.y })
    } else {
      const p = toSlide(e.clientX, e.clientY)
      run({ cmd: 'pickEquation', id: Number(st.editing), x: p.x, y: p.y })
    }
    onContextMenu?.(e.clientX, e.clientY)
  }

  // ── Keyboard
  const onKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (composing.current || e.nativeEvent.isComposing) return
    const mod = isMac ? e.metaKey : e.ctrlKey
    if (st.editing) {
      const does = textKey(e)
      if (does) run(does)
      else {
        const k = e.key.toLowerCase()
        if (!mod || e.altKey) return
        if (!undoKey(engine, e)) {
          if (k !== 'b' && k !== 'i' && k !== 'u') return
          toggleText(engine, k)
        }
      }
      e.preventDefault()
      e.stopPropagation()
      return
    }
    // Objects.
    const nudge = e.shiftKey ? 10 : 1
    // Through the slides, or the layouts and masters.
    const [first, count] = engine.onDesigns ? [DESIGNS, engine.designs.length] : [0, engine.slides.length]
    const turn = slideKey(e, st.active - first, count, st.frames.length > 0)
    if (turn !== null) {
      if (turn >= 0 && turn < count && turn + first !== st.active) run({ cmd: 'setActive', index: turn + first })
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
        else if (!undoKey(engine, e)) return
      }
    }
    e.preventDefault()
    e.stopPropagation()
  }

  // Typed text never enters the field (see the Word editor's Pages.tsx). React's onBeforeInput
  // has no inputType, so this is a native listener.
  const onBeforeInput = (ev: InputEvent) => {
    if (ev.inputType === 'historyUndo' || ev.inputType === 'historyRedo') {
      ev.preventDefault()
      run({ cmd: ev.inputType === 'historyUndo' ? 'undo' : 'redo' })
      return
    }
    if (composing.current || ev.isComposing || (ev.inputType !== 'insertText' && ev.inputType !== 'insertReplacementText')) return
    const text = ev.data ?? ev.dataTransfer?.getData('text/plain') ?? ''
    ev.preventDefault()
    if (!text) return
    typeText(text)
  }
  const beforeInputRef = useRef(onBeforeInput)
  beforeInputRef.current = onBeforeInput
  useEffect(() => {
    const input = inputRef.current
    if (!input) return
    const listener = (e: InputEvent) => beforeInputRef.current(e)
    input.addEventListener('beforeinput', listener)
    return () => input.removeEventListener('beforeinput', listener)
  }, [])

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
    /** Puts the text on it with its formatting too. */
    const rich = () => {
      const copied = JSON.parse(engine.doc.copyRich() || 'null') as { rich: RichPara[]; text: unknown } | null
      if (!copied) return
      putRich(e.clipboardData, copied.rich)
      e.clipboardData.setData(SLIDE_TEXT_CLIPBOARD, JSON.stringify(copied.text))
    }
    if (st.editing) {
      const text = engine.doc.copyText()
      if (!text) return
      e.preventDefault()
      e.clipboardData.setData('text/plain', text)
      rich()
      if (cut) run({ cmd: 'backspace', word: false })
      return
    }
    if (!st.frames.length) return
    const frames = engine.doc.copyFrames()
    e.preventDefault()
    if (frames === '[]') return
    e.clipboardData.setData(SLIDES_CLIPBOARD, frames)
    const text = engine.elements.filter((x) => st.frames.includes(x.id)).map((x) => x.text).join('\n')
    e.clipboardData.setData('text/plain', text)
    engine.copied = { frames, text }
    rich()
    if (cut) run({ cmd: 'delete' })
  }

  const onPaste = (e: React.ClipboardEvent) => {
    const text = e.clipboardData.getData('text/plain')
    const plain = pastesPlain() && !!text
    const frames = e.clipboardData.getData(SLIDES_CLIPBOARD)
    if (frames && !st.editing && !plain) {
      e.preventDefault()
      void engine.pasteFrames(frames)
      return
    }
    const rich = plain ? null : richIn(e.clipboardData)
    if (rich) {
      e.preventDefault()
      const own = e.clipboardData.getData(SLIDE_TEXT_CLIPBOARD)
      run({ cmd: 'pasteRich', rich, text: own ? JSON.parse(own) : null })
      return
    }
    if (!text) return
    e.preventDefault()
    run({ cmd: 'pasteText', text: text.replace(/\r\n?/g, '\n') })
  }

  // ── Overlay
  const boxes = drag?.kind === 'resize' ? st.boxes.map((b) => (b.id === drag.box.id ? drag.next : b)) : drag?.kind === 'rotate' ? st.boxes.map((b) => (b.id === drag.box.id ? { ...b, rot: drag.rot } : b)) : st.boxes
  const moveOffset = drag?.kind === 'move' && drag.moved ? { dx: drag.dx, dy: drag.dy } : { dx: 0, dy: 0 }
  const adjusting = drag?.kind === 'adjust' ? drag.next : null
  const only = boxes.length === 1 ? engine.elements.find((x) => x.id === boxes[0].id) : null
  // A line has a handle at each end instead of a box's.
  const line = only?.type === 'connector' && /^line$|Connector/.test(only.preset ?? '') ? only : null
  const lines = drag?.kind === 'move' ? drag.lines : drag?.kind === 'end' && drag.next ? [drag.next] : []
  const text = st.text
  const caret = text?.caret
  const overFrame = frameOverlay && canvasState.overFrame
  // Everyone else on this slide. People who picked the same frame share its outline.
  const slideRev = canvasState.slideRev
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

  // The input sits at the caret, so an input method's window opens there.
  const at = caret && text ? turned(text, caret[0], caret[1]) : null
  const inputStyle: React.CSSProperties = caret && at ? { left: left + at.x * px, top: top + at.y * px, height: caret[2] * px, fontSize: Math.max(10, caret[2] * px * 0.7) } : {}

  return (
    <div
      className={`sc-viewport ${usePainting(engine, active)}`}
      ref={(el) => {
        viewport.current = el
        if (viewportRef) viewportRef.current = el
      }}
    >
      <div
        className="sc-stage"
        data-page-colors={paper ? '' : undefined}
        style={{ width: stageW, height: stageH, ...(paper ? { ['--slide-paper' as string]: paper } : {}) }}
        onMouseDown={onMouseDown}
        onContextMenu={onContext}
      >
        <div
          className="sc-slide"
          ref={(el) => {
            slideRef.current = el
            if (wrapperRef) wrapperRef.current = el
          }}
          style={{ left, top, width: sw, height: sh }}
        >
          <div className="slide-surface" style={{ width: engine.width, height: engine.height, transform: `scale(${px})` }} dangerouslySetInnerHTML={{ __html: html }} />
        </div>
        <div className="sc-overlay" style={{ left, top, width: engine.width, height: engine.height, transform: `scale(${px})` }}>
          {boxes.map((b) => (
            <div
              key={b.id}
              className={`sc-box ${st.editing === b.id ? 'editing' : ''}`}
              style={{ left: b.x + moveOffset.dx, top: b.y + moveOffset.dy, width: b.w, height: b.h, rotate: `${b.rot}deg`, borderWidth: 1.5 / px, ...(line && { borderColor: 'transparent' }) }}
            >
              {boxes.length === 1 && !st.editing && drag?.kind !== 'end' && (
                <>
                  {line &&
                    ([0, 1] as const).map((side) => (
                      <div
                        key={side}
                        className={`sc-handle end ${line.attached?.[side] ? 'attached' : ''}`}
                        data-end={side}
                        style={{ left: (side === 1) !== line.flipHorizontal ? b.w : 0, top: (side === 1) !== line.flipVertical ? b.h : 0, width: 9 / px, height: 9 / px, margin: `${-5 / px}px 0 0 ${-5 / px}px`, borderWidth: 1.5 / px }}
                      />
                    ))}
                  {!line && HANDLES.map((h) => (
                    <div key={h} className="sc-handle" data-handle={h} style={{ ...handlePlace(h, b.w, b.h), width: 9 / px, height: 9 / px, margin: `${-5 / px}px 0 0 ${-5 / px}px`, borderWidth: 1.5 / px, cursor: `${cursorFor(h, b.rot)}` }} />
                  ))}
                  {!line && <div className="sc-rotate" data-handle="rot" style={{ top: -26 / px, width: 11 / px, height: 11 / px, marginLeft: -6 / px, borderWidth: 1.5 / px }} />}
                  {drag?.kind !== 'resize' && (
                    <div className="sc-adjusts" style={{ scale: `${only?.flipHorizontal ? -1 : 1} ${only?.flipVertical ? -1 : 1}` }}>
                      {adjusting && (
                        <svg>
                          <path d={adjusting.path} strokeWidth={1.5 / px} />
                        </svg>
                      )}
                      {(adjusting?.handles ?? st.handles).map(([x, y], i) => (
                        <div key={i} className="sc-handle adjust" data-adjust={i} style={{ left: x, top: y, width: 9 / px, height: 9 / px, margin: `${-5 / px}px 0 0 ${-5 / px}px`, borderWidth: 1.5 / px }} />
                      ))}
                    </div>
                  )}
                </>
              )}
            </div>
          ))}
          {lines.map((l) => (
            <div key={l.id} className="sc-adjusts" data-line={l.id} style={{ inset: 'auto', left: l.x, top: l.y, width: l.w, height: l.h, rotate: `${l.rot}deg`, scale: `${l.flipH ? -1 : 1} ${l.flipV ? -1 : 1}` }}>
              <svg>
                <path d={l.path} strokeWidth={1.5 / px} />
              </svg>
            </div>
          ))}
          {drag?.kind === 'end' &&
            drag.over?.[2].map(([x, y], i) => (
              <div key={i} className={`sc-site ${drag.at?.to?.[1] === i ? 'on' : ''}`} style={{ left: x, top: y, width: 8 / px, height: 8 / px, margin: `${-4 / px}px 0 0 ${-4 / px}px` }} />
            ))}
          {spelling?.slide === canvasState.slideId && (!drag || drag.kind === 'text' || drag.kind === 'marquee') && (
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
              {caret && <div ref={caretRef} className="sc-caret" style={{ left: caret[0], top: caret[1], height: caret[2], width: 1.5 / px }} />}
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
        {comments && canvasState.slideId && canvasState.comments.length > 0 && (
          <CommentMarks {...comments} engine={engine} slide={canvasState.slideId} list={canvasState.comments} elements={canvasState.elements} px={px} left={left} top={top} revision={slideRev} />
        )}
        {over?.({ left, top, px })}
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
          onInput={(e) => {
            const input = inputRef.current!
            // An emoji in WebKitGTK is a composition without a start (see the Word editor's Pages.tsx).
            if (composing.current || (e.nativeEvent as InputEvent).isComposing || !input.value) return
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
})

/** Undoes or redoes if that's what the key does. */
export function undoKey(engine: SlidesEngine, e: Pick<KeyboardEvent, 'key' | 'metaKey' | 'ctrlKey' | 'shiftKey' | 'altKey'>): boolean {
  if (!(isMac ? e.metaKey : e.ctrlKey) || e.altKey) return false
  const k = e.key.toLowerCase()
  if (k !== 'z' && (k !== 'y' || isMac)) return false
  engine.run({ cmd: k === 'y' || e.shiftKey ? 'redo' : 'undo' })
  return true
}

/** ⌘B, ⌘I and ⌘U: turn the style on unless the selected text already has it. */
export function toggleText(engine: SlidesEngine, key: 'b' | 'i' | 'u') {
  const s = JSON.parse(engine.doc.selectedText()) as SelectedText | null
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

/** The front shape at a point or not further than `near` from it, and which of its sites is that near. */
function siteAt(shapes: LineSites[], x: number, y: number, near: number): { over: LineSites | null; site: number | null } {
  const over = shapes.findLast(([, b, sites]) => {
    const a = (-b.rot * Math.PI) / 180
    const [dx, dy] = [x - b.x - b.w / 2, y - b.y - b.h / 2]
    const inside = Math.abs(dx * Math.cos(a) - dy * Math.sin(a)) <= b.w / 2 + near && Math.abs(dx * Math.sin(a) + dy * Math.cos(a)) <= b.h / 2 + near
    return inside || sites.some((s) => Math.hypot(s[0] - x, s[1] - y) <= near)
  })
  if (!over) return { over: null, site: null }
  const far = over[2].map((s) => Math.hypot(s[0] - x, s[1] - y))
  const least = Math.min(...far)
  return { over, site: least <= near ? far.indexOf(least) : null }
}

function isPicture(engine: SlidesEngine, id: string) {
  return engine.elements.find((x) => x.id === id)?.type === 'image'
}

/** Where on the slide the point (`x`, `y`) of a turned box is. */
function turned(b: { x: number; y: number; w: number; h: number; rot: number }, x: number, y: number) {
  const a = (b.rot * Math.PI) / 180
  const dx = x - b.w / 2
  const dy = y - b.h / 2
  return { x: b.x + b.w / 2 + dx * Math.cos(a) - dy * Math.sin(a), y: b.y + b.h / 2 + dx * Math.sin(a) + dy * Math.cos(a) }
}

