// Layers drawn over a page: the text selection, links and form fields, the selected
// annotation's handles, live drawing, the new-text box and search highlights. Positions are in
// points and scale with the page through the `--u` (CSS pixels per point) variable.

import type { PdfAnnotationObject, PdfInkAnnoObject } from '@embedpdf/models'
import { PdfAnnotationSubtype } from '@embedpdf/models'
import { Download, Paperclip } from 'lucide-react'
import type { CSSProperties } from 'react'
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import { Button } from '../../../components/ui'
import { matchIds, type Annot, type AttachedFile, type Box, type Match, type PageInfo } from '../engine/protocol'
import type { DocStore } from '../engine/store'
import { idBoxes, rangeBoxes, textOf, type PageText } from '../text/model'
import type { TextSelection } from '../text/selection'
import { useFieldSpelling } from '../../../lib/fieldSpelling'
import { isWebLink } from '../../../lib/platform'
import { resizeScale } from './layout'

export const pos = (b: Box): CSSProperties => ({
  left: `calc(var(--u) * ${b.x}px)`,
  top: `calc(var(--u) * ${b.y}px)`,
  width: `calc(var(--u) * ${b.w}px)`,
  height: `calc(var(--u) * ${b.h}px)`,
})

// ── Text

/**
 * The page's text in reading order (text/model.ts), once it has been read. `recognized` changes
 * when text recognized on a scanned page is added.
 */
export function usePageText(store: DocStore, index: number, page: PageInfo): PageText | null {
  const [text, setText] = useState<PageText | null>(() => store.textOf(index) ?? null)
  const indexRef = useRef(index)
  indexRef.current = index
  const ocrRev = useSyncExternalStore(
    (cb) => store.subscribeKey(page.key, cb),
    () => store.ocrRev(page.key),
  )
  useEffect(() => {
    // A page scrolled away before its text came stops waiting, which drops the request from the
    // worker's queue if nothing else wants it.
    const job = new AbortController()
    store
      .getText(indexRef.current, job.signal)
      .then((t) => !job.signal.aborted && setText(t))
      .catch(() => {})
    return () => job.abort()
  }, [store, page.key, page.rotation, ocrRev])
  return text
}

/**
 * The page's part of the text selection, drawn over the glyphs it covers, and the page's text for
 * screen readers. Presses on it start a selection (TextSelection.attach).
 */
export const TextLayer = memo(function TextLayer({ store, index, page, selection }: { store: DocStore; index: number; page: PageInfo; selection: TextSelection }) {
  const text = usePageText(store, index, page)
  const range = useSyncExternalStore(selection.subscribe, () => {
    const r = selection.rangeOn(index)
    return r ? `${r[0]}:${r[1]}` : ''
  })
  const boxes = useMemo(() => {
    if (!text || !range) return []
    const [start, end] = range.split(':').map(Number)
    return rangeBoxes(text, start, end)
  }, [text, range])
  const spoken = useMemo(() => (text ? textOf(text) : ''), [text])
  return (
    <div className="text-layer" data-key={page.key} data-ready={text ? '' : undefined}>
      {boxes.map((b, i) => (
        <div key={i} className="text-selected" style={pos(b)} />
      ))}
      <div className="page-text">{spoken}</div>
    </div>
  )
})

// ── Annotations, links and form fields

/** Annotation types that can be picked with the arrow tool. */
const MOVABLE = new Set<number>([PdfAnnotationSubtype.INK, PdfAnnotationSubtype.STAMP, PdfAnnotationSubtype.FREETEXT, PdfAnnotationSubtype.SQUARE, PdfAnnotationSubtype.CIRCLE, PdfAnnotationSubtype.TEXT])
const MARKUP = new Set<number>([PdfAnnotationSubtype.HIGHLIGHT, PdfAnnotationSubtype.UNDERLINE, PdfAnnotationSubtype.STRIKEOUT, PdfAnnotationSubtype.SQUIGGLY])
const SELECTABLE = new Set<number>([...MOVABLE, ...MARKUP, PdfAnnotationSubtype.LINE, PdfAnnotationSubtype.POLYGON, PdfAnnotationSubtype.POLYLINE, PdfAnnotationSubtype.CARET])
const RESIZABLE = new Set<number>([PdfAnnotationSubtype.INK, PdfAnnotationSubtype.STAMP, PdfAnnotationSubtype.FREETEXT, PdfAnnotationSubtype.SQUARE, PdfAnnotationSubtype.CIRCLE])

export interface AnnotationActions {
  select(sel: { key: number; id: string } | null): void
  update(index: number, before: PdfAnnotationObject, after: PdfAnnotationObject): void
  remove(index: number, annot: Annot): void
  setField(index: number, annot: Annot, value: { text: string } | { checked: boolean } | { option: number; selected?: boolean }): void
  /** A signature field was clicked. */
  signField(index: number, annot: Annot): void
  openLink(link: NonNullable<Annot['link']>): void
  /** Open a file a mark holds (in a new tab, or saved when Writan can't open it), or save it. */
  openFile(file: AttachedFile): void
  saveFile(file: AttachedFile): void
}

export const AnnotationLayer = memo(function AnnotationLayer({
  store,
  index,
  page,
  rev,
  unit,
  interactive,
  selectable,
  selectedId,
  actions,
}: {
  store: DocStore
  index: number
  page: PageInfo
  rev: number
  unit: number
  /** Links and form fields respond (off while drawing or adding text). */
  interactive: boolean
  /** Annotations can be picked (arrow tool). */
  selectable: boolean
  selectedId: string | null
  actions: AnnotationActions
}) {
  const [annots, setAnnots] = useState<Annot[] | null>(null)
  const layerRef = useRef<HTMLDivElement>(null)
  const indexRef = useRef(index)
  indexRef.current = index
  const liveRev = useSyncExternalStore(
    (cb) => store.subscribeKey(page.key, cb),
    () => store.annotRev(page.key),
  )

  useEffect(() => {
    const job = new AbortController()
    store
      .getAnnotations(indexRef.current, job.signal)
      .then((a) => !job.signal.aborted && setAnnots(a))
      .catch(() => {})
    return () => job.abort()
  }, [store, page.key, page.rotation, rev, liveRev])

  // Highlights sit on text, so a plain click (not a drag that selects text) picks them.
  useEffect(() => {
    const pageEl = layerRef.current?.parentElement
    if (!pageEl || !selectable || !annots) return
    let down: { x: number; y: number } | null = null
    const onDown = (e: PointerEvent) => {
      down = { x: e.clientX, y: e.clientY }
    }
    const onClick = (e: MouseEvent) => {
      // A second or third click selects the text under the highlight (a word, a line).
      if (!down || e.detail > 1 || Math.hypot(e.clientX - down.x, e.clientY - down.y) > 4) return
      if ((e.target as HTMLElement).closest('.annot-hit, .annot-selection, .annot-note, a, input, select, textarea, button')) return
      // Shift-click extended the text selection.
      if (e.shiftKey) return
      const r = pageEl.getBoundingClientRect()
      const x = (e.clientX - r.left) / unit
      const y = (e.clientY - r.top) / unit
      const hit = annots.find((a) => MARKUP.has(a.type) && markupBoxes(a).some((b) => x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h))
      if (hit) {
        actions.select({ key: page.key, id: hit.id })
      } else if (selectedId) actions.select(null)
    }
    pageEl.addEventListener('pointerdown', onDown)
    pageEl.addEventListener('click', onClick)
    return () => {
      pageEl.removeEventListener('pointerdown', onDown)
      pageEl.removeEventListener('click', onClick)
    }
  }, [annots, selectable, unit, page.key, selectedId, actions])

  const selected = selectedId ? annots?.find((a) => a.id === selectedId) : undefined

  return (
    <div ref={layerRef} className={`annot-layer ${interactive ? '' : 'inert'}`}>
      {annots?.map((a) => {
        if (a.link) {
          return (
            <a
              key={a.id}
              className="annot-link"
              style={pos(a.box)}
              // Only web links get a real href: a middle-click or drag mustn't reach file: or javascript:.
              href={a.link.url === undefined ? `#page=${(a.link.page ?? 0) + 1}` : isWebLink(a.link.url) ? a.link.url : '#'}
              title={a.link.url}
              onClick={(e) => {
                e.preventDefault()
                actions.openLink(a.link!)
              }}
            />
          )
        }
        if (a.field) {
          // A signature field with a signature already on it lets clicks through to that picture.
          if (a.field.kind === 'signature' && annots.some((o) => o.type === PdfAnnotationSubtype.STAMP && covers(o.box, a.box))) return null
          return <FormField key={a.id} annot={a} unit={unit} onChange={(value) => actions.setField(indexRef.current, a, value)} onSign={() => actions.signField(indexRef.current, a)} />
        }
        if (selectable && (MOVABLE.has(a.type) || a.file || (SELECTABLE.has(a.type) && !MARKUP.has(a.type) && noteText(a))) && a.id !== selectedId) {
          return (
            <div
              key={a.id}
              className="annot-hit"
              style={pos(a.box)}
              title={a.file ? a.file.name : noteText(a) || undefined}
              onPointerDown={(e) => {
                e.preventDefault()
                e.stopPropagation()
                actions.select({ key: page.key, id: a.id })
              }}
            />
          )
        }
        return null
      })}
      {selectable && selected && SELECTABLE.has(selected.type) && (
        <SelectionBox
          // A new box (after a move) starts a fresh drag.
          key={`${selected.id}:${selected.box.x}:${selected.box.y}:${selected.box.w}:${selected.box.h}`}
          annot={selected}
          unit={unit}
          page={page}
          onChange={(after) => actions.update(indexRef.current, selected.raw, after)}
          onDelete={() => actions.remove(indexRef.current, selected)}
        />
      )}
      {selectable && selected && annots && <NotePopup key={selected.id} annot={selected} annots={annots} page={page} unit={unit} actions={actions} />}
    </div>
  )
})

/** What a mark says (/Contents). A text box's is the text on the page, so it has none here. */
const noteText = (a: Annot) => (a.type === PdfAnnotationSubtype.FREETEXT || a.field || a.link ? '' : (a.raw.contents ?? '').trim())

const NOTE_WIDTH = 260

function noteDate(d: unknown): string {
  const date = d instanceof Date ? d : null
  return date && Number.isFinite(date.getTime()) ? date.toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' }) : ''
}

/**
 * Beside the selected mark: what it says, who wrote it and when, with the replies to it, and the
 * file it holds. Kept on the page (which cuts off what goes past its edges), right of the mark
 * when there's room, else left of it.
 */
function NotePopup({ annot, annots, page, unit, actions }: { annot: Annot; annots: Annot[]; page: PageInfo; unit: number; actions: AnnotationActions }) {
  // A reply shows its whole conversation, from the mark it replies to.
  const byId = new Map(annots.map((a) => [a.id, a]))
  let root = annot
  for (let i = 0; i < 32 && root.raw.inReplyToId && byId.has(root.raw.inReplyToId); i++) root = byId.get(root.raw.inReplyToId)!
  const thread = [root]
  for (let i = 0; i < thread.length && thread.length < 200; i++) {
    for (const a of annots) if (a.raw.inReplyToId === thread[i].id && a.type !== PdfAnnotationSubtype.POPUP && !thread.includes(a)) thread.push(a)
  }
  const entries = thread.filter((a) => noteText(a))
  const file = root.file
  if (!entries.length && !file) return null
  const pageW = page.width * unit
  const pageH = page.height * unit
  const width = Math.min(NOTE_WIDTH, Math.max(120, pageW - 16))
  const b = root.box
  let left = (b.x + b.w) * unit + 8
  if (left + width > pageW - 8) left = b.x * unit - 8 - width
  left = Math.max(8, Math.min(left, pageW - 8 - width))
  const top = Math.max(8, Math.min(b.y * unit, pageH - 48))
  return (
    <div
      className="annot-note"
      role="note"
      aria-label={file && !entries.length ? 'Attached file' : 'Comment'}
      style={{ left, top, width, maxHeight: Math.max(40, pageH - top - 8) }}
      // A press here selects the note's text, not the page's.
      onPointerDown={(e) => e.stopPropagation()}
    >
      {entries.map((a) => (
        <div key={a.id} className="annot-note-entry">
          {(a.raw.author || a.raw.modified) && (
            <div className="annot-note-head">
              {a.raw.author && <span className="annot-note-author">{a.raw.author}</span>}
              <span className="annot-note-date">{noteDate(a.raw.modified)}</span>
            </div>
          )}
          <p className="annot-note-text">{noteText(a)}</p>
        </div>
      ))}
      {file && (
        <div className="annot-note-file">
          <span className="annot-note-file-name" title={file.description || file.name}>
            <Paperclip size={13} aria-hidden /> {file.name}
          </span>
          <span className="annot-note-actions">
            <Button onClick={() => actions.openFile(file)}>Open</Button>
            <Button onClick={() => actions.saveFile(file)} title={`Save ${file.name}…`}>
              <Download size={13} /> Save…
            </Button>
          </span>
        </div>
      )}
    </div>
  )
}

/** Whether picture `a` signs field `b`: mostly inside it, and not a small mark (a check). */
function covers(a: Box, b: Box) {
  const w = Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x)
  const h = Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y)
  return w > 0 && h > 0 && w * h > 0.5 * a.w * a.h && a.w * a.h > 0.2 * b.w * b.h
}

function markupBoxes(a: Annot): Box[] {
  const rects = (a.raw as { segmentRects?: { origin: { x: number; y: number }; size: { width: number; height: number } }[] }).segmentRects
  return rects?.length ? rects.map((r) => ({ x: r.origin.x, y: r.origin.y, w: r.size.width, h: r.size.height })) : [a.box]
}

/** Outline with a resize handle; drag to move, Delete to remove. */
function SelectionBox({ annot, unit, page, onChange, onDelete }: { annot: Annot; unit: number; page: PageInfo; onChange(after: PdfAnnotationObject): void; onDelete(): void }) {
  const [drag, setDrag] = useState<{ dx: number; dy: number; sw: number; sh: number } | null>(null)
  const ref = useRef<HTMLDivElement>(null)
  const movable = MOVABLE.has(annot.type)
  const resizable = RESIZABLE.has(annot.type)
  const b = annot.box
  const box = drag ? { x: b.x + drag.dx, y: b.y + drag.dy, w: Math.max(4, b.w * drag.sw), h: Math.max(4, b.h * drag.sh) } : b

  useEffect(() => {
    ref.current?.focus({ preventScroll: true })
  }, [])

  const start = (e: React.PointerEvent, mode: 'move' | 'resize') => {
    if (e.button !== 0) return
    e.preventDefault()
    e.stopPropagation()
    const el = e.currentTarget as HTMLElement
    el.setPointerCapture(e.pointerId)
    const sx = e.clientX
    const sy = e.clientY
    let last = { dx: 0, dy: 0, sw: 1, sh: 1 }
    const keepRatio = annot.type === PdfAnnotationSubtype.STAMP || annot.type === PdfAnnotationSubtype.INK
    const move = (ev: PointerEvent) => {
      if (!(unit > 0)) return
      const dx = (ev.clientX - sx) / unit
      const dy = (ev.clientY - sy) / unit
      if (mode === 'move') {
        last = { dx: clamp(dx, -b.x, page.width - b.x - b.w), dy: clamp(dy, -b.y, page.height - b.y - b.h), sw: 1, sh: 1 }
      } else {
        const scale = resizeScale(b, page, dx, dy, keepRatio)
        if (!scale) return
        last = { dx: 0, dy: 0, ...scale }
      }
      setDrag(last)
    }
    const up = () => {
      el.removeEventListener('pointermove', move)
      el.removeEventListener('pointerup', up)
      el.removeEventListener('pointercancel', up)
      if (last.dx || last.dy || last.sw !== 1 || last.sh !== 1) onChange(transformAnnot(annot.raw, b, last))
      else setDrag(null)
    }
    el.addEventListener('pointermove', move)
    el.addEventListener('pointerup', up)
    el.addEventListener('pointercancel', up)
  }

  return (
    <div
      ref={ref}
      className={`annot-selection ${movable ? 'movable' : ''}`}
      style={pos(box)}
      tabIndex={-1}
      onPointerDown={movable ? (e) => start(e, 'move') : undefined}
      onKeyDown={(e) => {
        if (e.key === 'Backspace' || e.key === 'Delete') {
          e.preventDefault()
          onDelete()
        }
      }}
    >
      {resizable && <div className="annot-handle" onPointerDown={(e) => start(e, 'resize')} />}
    </div>
  )
}

const clamp = (v: number, lo: number, hi: number) => Math.min(Math.max(v, lo), Math.max(lo, hi))

/** Move/scale an annotation (and an ink drawing's points) by a drag. */
function transformAnnot(raw: PdfAnnotationObject, b: Box, t: { dx: number; dy: number; sw: number; sh: number }): PdfAnnotationObject {
  const map = (p: { x: number; y: number }) => ({ x: b.x + t.dx + (p.x - b.x) * t.sw, y: b.y + t.dy + (p.y - b.y) * t.sh })
  const rect = { origin: map({ x: b.x, y: b.y }), size: { width: b.w * t.sw, height: b.h * t.sh } }
  if (raw.type === PdfAnnotationSubtype.INK) {
    const ink = raw as PdfInkAnnoObject
    return { ...ink, rect, inkList: ink.inkList.map((s) => ({ points: s.points.map(map) })) }
  }
  return { ...raw, rect }
}

function FormField({
  annot,
  unit,
  onChange,
  onSign,
}: {
  annot: Annot
  unit: number
  onChange(value: { text: string } | { checked: boolean } | { option: number; selected?: boolean }): void
  onSign(): void
}) {
  const f = annot.field!
  const [focused, setFocused] = useState(false)
  const text = useRef<HTMLInputElement & HTMLTextAreaElement>(null)
  /** What the field showed when it was clicked. */
  const atFocus = useRef('')
  /** The answer given here that the page hasn't been read with yet. */
  const sent = useRef<string | null>(null)
  useEffect(() => {
    sent.current = null
  }, [annot])
  const nativeSpelling = useFieldSpelling(text, () => !f.password)
  // Once typed in, a field keeps its text whatever `defaultValue` says: show an answer given on another page.
  useEffect(() => {
    const el = text.current
    if (el && el !== document.activeElement) el.value = f.value
  }, [f.value])
  if (f.readOnly || f.kind === 'button' || f.kind === 'other') return null
  const style = pos(annot.box)
  if (f.kind === 'signature') {
    return (
      <button type="button" className="form-field sign" style={style} data-annot={annot.id} aria-label={`Sign ${f.name}`} title="Sign here" onClick={onSign}>
        <span style={{ fontSize: Math.max(9, Math.min(13, annot.box.h * 0.4)) * unit }}>Sign here</span>
      </button>
    )
  }
  if (f.kind === 'checkbox' || f.kind === 'radio') {
    return (
      <button
        type="button"
        className="form-field toggle"
        style={style}
        data-annot={annot.id}
        aria-label={f.name}
        aria-pressed={f.checked}
        onClick={() => onChange({ checked: f.kind === 'radio' ? true : !f.checked })}
      />
    )
  }
  if (f.multiple) {
    // Picking an option turns it on or off. The page shows which ones are on, and so do the check marks.
    return (
      <select
        className="form-field choice"
        style={style}
        data-annot={annot.id}
        aria-label={f.name}
        value={-1}
        onChange={(e) => {
          const option = Number(e.currentTarget.value)
          onChange({ option, selected: !f.options[option].selected })
        }}
      >
        <option value={-1} hidden />
        {f.options.map((o, i) => (
          <option key={i} value={i}>
            {o.selected ? `✓ ${o.label}` : o.label}
          </option>
        ))}
      </select>
    )
  }
  if (f.kind === 'combo' || f.kind === 'list') {
    const selected = f.options.findIndex((o) => o.selected)
    return (
      <select className="form-field choice" style={style} data-annot={annot.id} aria-label={f.name} value={selected} onChange={(e) => onChange({ option: Number(e.currentTarget.value) })}>
        {selected === -1 && <option value={-1} />}
        {f.options.map((o, i) => (
          <option key={i} value={i}>
            {o.label}
          </option>
        ))}
      </select>
    )
  }
  const fontSize = (f.fontSize > 0 ? f.fontSize : Math.min(12, annot.box.h * 0.7)) * unit
  const props = {
    className: `form-field text ${focused ? 'editing' : ''}`,
    'data-annot': annot.id,
    style: { ...style, fontSize },
    'aria-label': f.name,
    defaultValue: f.value,
    maxLength: f.maxLength,
    ref: text,
    spellCheck: nativeSpelling && !f.password,
    onFocus: (e: React.FocusEvent<HTMLInputElement | HTMLTextAreaElement>) => {
      atFocus.current = e.currentTarget.value
      setFocused(true)
    },
    onBlur: (e: React.FocusEvent<HTMLInputElement | HTMLTextAreaElement>) => {
      setFocused(false)
      const { value } = e.currentTarget
      // Left as it was: an answer given on another page meanwhile stays.
      const now = sent.current ?? f.value
      if (value === atFocus.current) e.currentTarget.value = now
      else if (value !== now) {
        sent.current = value
        onChange({ text: value })
      }
    },
    onKeyDown: (e: React.KeyboardEvent<HTMLInputElement | HTMLTextAreaElement>) => {
      if (e.key === 'Enter' && !f.multiline) e.currentTarget.blur()
      if (e.key === 'Escape') {
        e.currentTarget.value = sent.current ?? f.value
        e.currentTarget.blur()
      }
    },
  }
  return f.multiline ? <textarea {...props} /> : <input type={f.password ? 'password' : 'text'} {...props} />
}

// ── Drawing

export type Stroke = { x: number; y: number }[]

/** Captures freehand strokes on a page (draw tool). */
export function DrawLayer({ unit, color, width, strokes, onStroke }: { unit: number; color: string; width: number; strokes: Stroke[]; onStroke(stroke: Stroke): void }) {
  const [live, setLive] = useState<Stroke | null>(null)
  const ref = useRef<HTMLDivElement>(null)
  return (
    <div
      ref={ref}
      className="tool-layer draw"
      onPointerDown={(e) => {
        if (e.button !== 0) return
        e.preventDefault()
        const el = e.currentTarget
        el.setPointerCapture(e.pointerId)
        const r = el.getBoundingClientRect()
        const at = (ev: { clientX: number; clientY: number }) => ({ x: (ev.clientX - r.left) / unit, y: (ev.clientY - r.top) / unit })
        const stroke: Stroke = [at(e)]
        setLive([...stroke])
        const move = (ev: PointerEvent) => {
          const events = ev.getCoalescedEvents?.() ?? [ev]
          for (const c of events.length ? events : [ev]) stroke.push(at(c))
          setLive([...stroke])
        }
        const up = () => {
          el.removeEventListener('pointermove', move)
          el.removeEventListener('pointerup', up)
          el.removeEventListener('pointercancel', up)
          setLive(null)
          if (stroke.length === 1) stroke.push({ x: stroke[0].x + 0.01, y: stroke[0].y })
          onStroke(stroke)
        }
        el.addEventListener('pointermove', move)
        el.addEventListener('pointerup', up)
        el.addEventListener('pointercancel', up)
      }}
    >
      <InkPreview strokes={live ? [...strokes, live] : strokes} color={color} width={width} />
    </div>
  )
}

/** Strokes not yet written into the PDF, drawn in SVG (in points) so they track zoom for free. */
export function InkPreview({ strokes, color, width }: { strokes: Stroke[]; color: string; width: number }) {
  if (!strokes.length) return null
  return (
    <svg className="ink-preview" style={{ width: '100%', height: '100%' }}>
      <g style={{ transform: 'scale(var(--u))' }}>
        {strokes.map((s, i) => (
          <polyline key={i} points={s.map((p) => `${p.x},${p.y}`).join(' ')} fill="none" stroke={color} strokeWidth={width} strokeLinecap="round" strokeLinejoin="round" />
        ))}
      </g>
    </svg>
  )
}

/** Click to start a text box (text tool). */
export function TextToolLayer({ unit, onPlace }: { unit: number; onPlace(x: number, y: number): void }) {
  return (
    <div
      className="tool-layer text"
      onPointerDown={(e) => {
        if (e.button !== 0) return
        e.preventDefault()
        const r = e.currentTarget.getBoundingClientRect()
        onPlace((e.clientX - r.left) / unit, (e.clientY - r.top) / unit)
      }}
    />
  )
}

/** The text box being typed; becomes a FreeText annotation when it loses focus. */
export function TextDraft({ x, y, unit, fontSize, color, onDone }: { x: number; y: number; unit: number; fontSize: number; color: string; onDone(text: string, box: Box): void }) {
  const ref = useRef<HTMLDivElement>(null)
  const done = useRef(false)
  useLayoutEffect(() => {
    const el = ref.current!
    // Focus after the click that placed it has finished.
    requestAnimationFrame(() => el.focus())
  }, [])
  const finish = () => {
    if (done.current) return
    done.current = true
    const el = ref.current!
    const text = el.innerText.replace(/\n$/, '')
    const pad = 2
    onDone(text, { x, y: y - (fontSize * 1.2) / 2, w: el.offsetWidth / unit + pad, h: el.offsetHeight / unit + pad })
  }
  return (
    <div
      ref={ref}
      className="text-draft"
      contentEditable
      suppressContentEditableWarning
      spellCheck={false}
      style={{
        left: `calc(var(--u) * ${x}px)`,
        top: `calc(var(--u) * ${y - (fontSize * 1.2) / 2}px)`,
        fontSize: `calc(var(--u) * ${fontSize}px)`,
        color,
      }}
      onPointerDown={(e) => e.stopPropagation()}
      onBlur={finish}
      onKeyDown={(e) => {
        if (e.key === 'Escape' || (e.key === 'Enter' && (e.metaKey || e.ctrlKey))) {
          e.preventDefault()
          ref.current!.blur()
        }
      }}
    />
  )
}

// ── Search

/** Search matches on a page, over the glyphs they cover once the page's text has come. */
export function SearchLayer({ store, index, page, matches, current }: { store: DocStore; index: number; page: PageInfo; matches: Match[]; current: number }) {
  const text = usePageText(store, index, page)
  const boxes = useMemo(
    () =>
      matches.map((m) => {
        if (!text) return m.boxes
        const own = idBoxes(text, matchIds(m))
        return own.length ? own : m.boxes
      }),
    [text, matches],
  )
  return (
    <div className="search-layer">
      {boxes.map((match, i) =>
        match.map((b, j) => <div key={`${i}-${j}`} className={`search-hit ${i === current ? 'current' : ''}`} style={pos({ x: b.x - 1, y: b.y - 1, w: b.w + 2, h: b.h + 2 })} />),
      )}
    </div>
  )
}
