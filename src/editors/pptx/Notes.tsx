import { ChevronDown, StickyNote } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import type { SlideInfo } from './types'

/**
 * Speaker notes for the slide on screen, under the canvas as in PowerPoint. Typing is saved
 * shortly after it pauses (one undo step per pause) and when the box loses focus.
 */
export function NotesPane({
  slide,
  onChange,
  placeholder = 'Click to add speaker notes',
  compact = false,
}: {
  slide: SlideInfo
  onChange: (notes: string) => void
  placeholder?: string
  /** On a phone, start with a single-line preview. */
  compact?: boolean
}) {
  const [text, setText] = useState(slide.notes ?? '')
  const [expanded, setExpanded] = useState(false)
  const previewRef = useRef<HTMLButtonElement>(null)
  const pending = useRef<string | null>(null)
  const timer = useRef(0)
  const save = useRef(onChange)
  save.current = onChange
  // What the deck holds now; the cleanup below runs with the first render's closure.
  const saved = useRef(slide.notes ?? '')
  saved.current = slide.notes ?? ''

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

  // Another slide, or an undo: show what the deck holds, unless there's typing still to save.
  useEffect(() => {
    if (pending.current === null) setText(slide.notes ?? '')
  }, [slide.notes, slide.id])

  // Save before switching slides; the pending text belongs to this one.
  useEffect(() => () => flush(), [slide.id]) // eslint-disable-line react-hooks/exhaustive-deps

  return (
    <div className={`notes-pane${compact ? ' notes-phone' : ''}`} data-expanded={compact && expanded ? '' : undefined}>
      {compact && expanded && (
        <div className="notes-head">
          <span className="notes-label">Speaker notes</span>
          <button
            type="button"
            className="notes-toggle"
            aria-label="Close speaker notes"
            onClick={() => {
              flush()
              setExpanded(false)
              requestAnimationFrame(() => previewRef.current?.focus({ preventScroll: true }))
            }}
          >
            Done
          </button>
        </div>
      )}
      {compact && !expanded ? (
        <button ref={previewRef} type="button" className="notes-preview" aria-label="Show speaker notes" onClick={() => setExpanded(true)}>
          <StickyNote size={16} aria-hidden="true" />
          <strong>Notes</strong>
          <span>{text.trim()}</span>
          <ChevronDown size={14} aria-hidden="true" />
        </button>
      ) : (
        <textarea
          aria-label="Speaker notes"
          placeholder={placeholder}
          value={text}
          spellCheck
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
      )}
    </div>
  )
}
