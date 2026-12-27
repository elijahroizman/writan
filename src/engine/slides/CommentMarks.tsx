// The marks of a slide's comments over the slide being edited, as PowerPoint has them: the initials of who
// wrote each, beside what it's on, and the words it's on highlighted. They're not on thumbnails, in the
// slideshow or on paper.

import { memo, useEffect, useMemo, useRef, useState } from 'react'
import { PeekCard, type PeekBox } from '../../editors/comments'
import { initialsOf } from '../../lib/initials'
import type { Element, SlideComment, SlidesEngine } from './engine'

export interface CommentMarksProps {
  picked: string | null
  onPick: (id: string) => void
  /** Puts a mark somewhere else, in slide pixels from the corner of what it's on. */
  onMove: (id: string, x: number, y: number) => void
}

const SIZE = 24

function find(els: readonly Element[], id: string): Element | undefined {
  for (const el of els) {
    const hit = el.id === id ? el : el.children && find(el.children, id)
    if (hit) return hit
  }
}

interface Mark {
  comment: SlideComment
  /** Its corner, and that of what it's on, in slide pixels. */
  x: number
  y: number
  from: { x: number; y: number }
}

/** Where each comment's mark goes. Ones in the same place sit side by side. */
function place(list: readonly SlideComment[], elements: readonly Element[], px: number, width: number, height: number): Mark[] {
  const size = SIZE / px
  const taken: { x: number; y: number }[] = []
  return list.map((comment) => {
    const on = comment.frame ? find(elements, comment.frame) : undefined
    const from = on ? { x: on.x, y: on.y } : { x: 0, y: 0 }
    const at = comment.at ?? (on ? [on.width - size / 2, -size / 2] : [size / 4, size / 4])
    // One on a shape past the slide's edge still shows.
    let x = Math.max(0, Math.min(from.x + at[0], width - size))
    const y = Math.max(0, Math.min(from.y + at[1], height - size))
    const step = x > width / 2 ? -size : size
    while (taken.some((t) => Math.abs(t.x - x) < size * 0.9 && Math.abs(t.y - y) < size * 0.9)) x += step
    taken.push({ x, y })
    return { comment, x, y, from }
  })
}

export const CommentMarks = memo(function CommentMarks({ engine, slide, list, elements, px, left, top, revision, picked, onPick, onMove }: CommentMarksProps & {
  engine: SlidesEngine
  slide: string
  list: readonly SlideComment[]
  elements: readonly Element[]
  /** Screen pixels to a slide pixel, and where the slide is in the stage. */
  px: number
  left: number
  top: number
  revision: number
}) {
  const [drag, setDrag] = useState<{ id: string; dx: number; dy: number } | null>(null)
  const [peek, setPeek] = useState<{ id: string; at: PeekBox } | null>(null)
  const timer = useRef(0)
  useEffect(() => () => window.clearTimeout(timer.current), [])
  useEffect(() => {
    window.clearTimeout(timer.current)
    setPeek(null)
  }, [slide, px])
  const words = useMemo(
    () => (list.some((c) => c.range && !c.lost && !c.resolved) ? engine.commentedWords() : []),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [engine, list, revision, slide],
  )
  // A resolved one shows only while it's picked.
  const marks = place(list.filter((c) => !c.resolved || c.id === picked), elements, px, engine.width, engine.height)
  const peeked = peek && !drag ? list.find((c) => c.id === peek.id) : undefined
  const press = (e: React.PointerEvent<HTMLButtonElement>, m: Mark) => {
    if (e.button !== 0) return
    e.preventDefault()
    const { clientX: x0, clientY: y0, currentTarget: el, pointerId } = e
    el.setPointerCapture(pointerId)
    window.clearTimeout(timer.current)
    setPeek(null)
    let to: { dx: number; dy: number } | null = null
    const move = (ev: PointerEvent) => {
      const [dx, dy] = [ev.clientX - x0, ev.clientY - y0]
      if (!to && Math.hypot(dx, dy) <= 3) return
      to = { dx: dx / px, dy: dy / px }
      setDrag({ id: m.comment.id, ...to })
    }
    const end = (ev: PointerEvent) => {
      el.removeEventListener('pointermove', move)
      el.removeEventListener('pointerup', end)
      el.removeEventListener('pointercancel', end)
      setDrag(null)
      if (ev.type === 'pointercancel') return
      if (to) onMove(m.comment.id, m.x + to.dx - m.from.x, m.y + to.dy - m.from.y)
      else onPick(m.comment.id)
    }
    el.addEventListener('pointermove', move)
    el.addEventListener('pointerup', end)
    el.addEventListener('pointercancel', end)
  }
  return (
    <>
      <div className="sc-overlay" style={{ left, top, width: engine.width, height: engine.height, transform: `scale(${px})` }}>
        {words.map((b) => (
          <div key={b.rects[0]?.[0] ?? b.id} style={{ position: 'absolute', left: b.x, top: b.y, width: b.w, height: b.h, rotate: `${b.rot}deg`, transformOrigin: '50% 50%' }}>
            {b.rects.map(([i, x, y, w, h], n) => (
              <div key={n} className={`sc-commented ${list[i]?.id === picked ? 'picked' : ''}`} style={{ left: x, top: y, width: w, height: h }} />
            ))}
          </div>
        ))}
      </div>
      {marks.map((m) => {
        const { id, author, text } = m.comment
        const moved = drag?.id === id ? drag : { dx: 0, dy: 0 }
        return (
          <button
            key={id}
            type="button"
            tabIndex={-1}
            className={`sc-comment comment-avatar ${id === picked ? 'picked' : ''}`}
            aria-label={`Comment by ${author || 'someone'}: ${text}`}
            style={{ left: left + (m.x + moved.dx) * px, top: top + (m.y + moved.dy) * px, width: SIZE, height: SIZE }}
            // The slide's own clicks, menu and keyboard aren't for it.
            onMouseDown={(e) => {
              e.preventDefault()
              e.stopPropagation()
            }}
            onContextMenu={(e) => {
              e.preventDefault()
              e.stopPropagation()
            }}
            onPointerDown={(e) => press(e, m)}
            onPointerEnter={(e) => {
              const r = e.currentTarget.getBoundingClientRect()
              const at = { left: r.left, top: r.top, bottom: r.bottom }
              window.clearTimeout(timer.current)
              timer.current = window.setTimeout(() => setPeek({ id, at }), 350)
            }}
            onPointerLeave={() => {
              window.clearTimeout(timer.current)
              setPeek(null)
            }}
          >
            {initialsOf(author)}
          </button>
        )
      })}
      {peek && peeked && <PeekCard thread={peeked} at={peek.at} />}
    </>
  )
})
