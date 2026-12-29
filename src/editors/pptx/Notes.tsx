import { useEffect, useRef, useState, type MutableRefObject } from 'react'
import { useFieldSpelling } from '../../lib/fieldSpelling'
import type { SlideInfo } from './types'

/**
 * Speaker notes for the slide on screen, under the canvas as in PowerPoint. Typing is saved
 * shortly after it pauses (one undo step per pause), when the box loses focus, and when `finish`
 * is called. `found` is what Find looks for when it's in these notes: they scroll to it.
 */
export function NotesPane({ slide, onChange, finish, found }: { slide: Pick<SlideInfo, 'id' | 'notes'>; onChange: (notes: string) => void; finish?: MutableRefObject<() => void>; found?: { query: string } | null }) {
  const [text, setText] = useState(slide.notes ?? '')
  const pending = useRef<string | null>(null)
  const timer = useRef(0)
  const save = useRef(onChange)
  save.current = onChange
  // What the deck holds now; the cleanup below runs with the first render's closure.
  const saved = useRef(slide.notes ?? '')
  saved.current = slide.notes ?? ''
  const box = useRef<HTMLTextAreaElement>(null)
  const nativeSpelling = useFieldSpelling(box, undefined, text)

  const flush = () => {
    window.clearTimeout(timer.current)
    if (pending.current === null) return
    const value = pending.current
    pending.current = null
    if (value !== saved.current) {
      saved.current = value
      save.current(value)
    }
  }

  if (finish) finish.current = flush

  // Another slide, or an undo: show what the deck holds, unless there's typing still to save.
  useEffect(() => {
    if (pending.current === null) setText(slide.notes ?? '')
  }, [slide.notes, slide.id])

  // Save before switching slides; the pending text belongs to this one.
  useEffect(() => () => flush(), [slide.id]) // eslint-disable-line react-hooks/exhaustive-deps

  // Without focusing the notes, which would take the keyboard from the find box. A copy with the text up to there is
  // as tall as where it ends.
  useEffect(() => {
    const el = box.current
    const at = el && found ? el.value.toLowerCase().indexOf(found.query.toLowerCase()) : -1
    if (!el || !found || at < 0) return
    const copy = el.cloneNode() as HTMLTextAreaElement
    copy.value = el.value.slice(0, at + found.query.length)
    copy.style.cssText = `position: absolute; visibility: hidden; height: 0; width: ${el.offsetWidth}px`
    el.after(copy)
    el.scrollTop = copy.scrollHeight - el.clientHeight
    copy.remove()
  }, [found])

  return (
    <div className="notes-pane" data-found={found ? '' : undefined}>
      <div className="notes-head" aria-hidden>
        Notes
      </div>
      <textarea
        aria-label="Speaker notes"
        placeholder="Click to add speaker notes"
        ref={box}
        value={text}
        spellCheck={nativeSpelling}
        onChange={(e) => {
          setText(e.currentTarget.value)
          pending.current = e.currentTarget.value
          window.clearTimeout(timer.current)
          timer.current = window.setTimeout(flush, 600)
        }}
        onBlur={flush}
        // The slide editor listens on the window for Delete, ⌘Z and the like.
        onKeyDown={(e) => {
          if (e.key === 'Escape') e.currentTarget.blur()
          e.stopPropagation()
        }}
      />
    </div>
  )
}
