import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import type { SlideInfo } from './types'

/**
 * Speaker notes for the slide on screen, under the canvas as in PowerPoint. Typing is saved
 * shortly after it pauses (one undo step per pause) and when the box loses focus.
 */
export function NotesPane({
  slide,
  onChange,
  mobile = false,
}: {
  slide: SlideInfo
  onChange: (notes: string) => void
  mobile?: boolean
}) {
  const [text, setText] = useState(slide.notes ?? '')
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

  // A phone's notes under the filmstrip are as tall as what they hold (pptx.css caps them), so a
  // line of notes doesn't take more room than the slide. --notes-text is that height.
  const area = useRef<HTMLTextAreaElement>(null)
  useLayoutEffect(() => {
    const el = area.current
    if (!mobile || !el) return
    const measure = () => {
      // Its scroll height while it's shorter than its text is the text's height, padding included.
      el.style.height = '0px'
      const height = el.scrollHeight
      el.style.removeProperty('height')
      el.closest<HTMLElement>('.notes-phone')?.style.setProperty('--notes-text', `${height}px`)
    }
    measure()
    let width = el.clientWidth
    const observer = new ResizeObserver(() => {
      if (el.clientWidth === width) return
      width = el.clientWidth
      measure()
    })
    observer.observe(el)
    // The font arrives after the first measure in a fresh web view.
    void document.fonts?.ready.then(measure)
    return () => observer.disconnect()
  }, [mobile, text])

  return (
    <div className={`notes-pane${mobile ? ' notes-phone' : ''}`} data-empty={!text.trim() || undefined}>
      <textarea
        ref={area}
        aria-label="Speaker notes"
        placeholder={mobile ? 'Add speaker notes' : 'Click to add speaker notes'}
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
    </div>
  )
}

export function NotesDialog({ slide, onChange, onClose }: { slide: SlideInfo; onChange: (notes: string) => void; onClose: () => void }) {
  const ref = useRef<HTMLDialogElement>(null)
  const titleId = useId()
  useLayoutEffect(() => {
    const dialog = ref.current!
    dialog.showModal()
    return () => dialog.close()
  }, [])

  return (
    <dialog
      ref={ref}
      className="deck-notes-dialog"
      aria-labelledby={titleId}
      onCancel={(e) => {
        e.preventDefault()
        onClose()
      }}
    >
      <header>
        <h2 id={titleId}>Speaker notes</h2>
        <button type="button" onClick={onClose}>Done</button>
      </header>
      <NotesPane slide={slide} onChange={onChange} mobile />
    </dialog>
  )
}
