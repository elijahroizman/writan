// The card beside a selected mark: its comment and the replies, which can be changed, answered and
// deleted there, and the file it holds.

import { Download, Lock, Paperclip, Pencil, Trash2 } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from 'react'
import { Button, IconButton } from '../../../components/ui'
import { useFieldSpelling } from '../../../lib/fieldSpelling'
import { when } from '../../../lib/when'
import type { Annot, Box, PageInfo } from '../engine/protocol'
import { canRemove, isEditable, isStatus, noteRemoval, noteText, rootOf, takesReplies, threadOf } from '../notes'
import type { AnnotationActions } from './layers'

const NOTE_WIDTH = 260
/** Less room than this under the mark's top, and the card goes up from its bottom instead. */
const NOTE_ROOM = 280

/** When a comment was last changed. It's briefer than the whole date, which the tooltip has, so the name fits beside it. */
function NoteDate({ date }: { date: unknown }) {
  if (!(date instanceof Date) || !Number.isFinite(date.getTime())) return null
  return (
    <time className="annot-note-date" dateTime={date.toISOString()} title={date.toLocaleString(undefined, { dateStyle: 'full', timeStyle: 'short' })}>
      {when(date)}
    </time>
  )
}

/** Kept on the page (which cuts off what goes past its edges), right of the mark when there's room, else left of it. */
function place(b: Box, page: PageInfo, unit: number): CSSProperties {
  const pageW = page.width * unit
  const pageH = page.height * unit
  const width = Math.min(NOTE_WIDTH, Math.max(120, pageW - 16))
  let left = (b.x + b.w) * unit + 8
  if (left + width > pageW - 8) left = b.x * unit - 8 - width
  left = Math.max(8, Math.min(left, pageW - 8 - width))
  const top = Math.max(8, Math.min(b.y * unit, pageH - 48))
  const bottom = Math.max(8, Math.min(pageH - (b.y + b.h) * unit, pageH - 48))
  const [below, above] = [pageH - top - 8, pageH - bottom - 8]
  return below < NOTE_ROOM && above > below ? { left, bottom, width, maxHeight: above } : { left, top, width, maxHeight: Math.max(40, below) }
}

/** What's being written in the card: a new reply, or a comment being changed, by its id. */
type Writing = 'reply' | { edit: string } | null

export function NotePopup({ annot, annots, index, page, unit, actions }: { annot: Annot; annots: Annot[]; index: number; page: PageInfo; unit: number; actions: AnnotationActions }) {
  const [writing, setWriting] = useState<Writing>(null)
  const card = useRef<HTMLDivElement>(null)
  const signer = useRef('')
  // Kept while a page is taken out or moved: what's written goes on the page it's on then.
  const at = useRef(index)
  at.current = index
  // A mark that can't be moved has no box around it to take the focus.
  useEffect(() => {
    if (document.activeElement === document.body) card.current?.focus({ preventScroll: true })
  }, [])
  // A reply shows its whole conversation, from the mark it replies to.
  const root = rootOf(annots, annot)
  const entries = threadOf(annots, root).filter(noteText)
  const file = root.file
  if (!entries.length && !file) return null

  const mayChange = actions.mayChange(page.key, root.id)
  /** The button that opened the box has the focus again once the box closes, or else the card. */
  const done = (label?: string) => {
    setWriting(null)
    requestAnimationFrame(() => {
      if (document.activeElement !== document.body) return
      const button = label && card.current?.querySelector<HTMLElement>(`[data-opens="${CSS.escape(label)}"]`)
      ;(button || card.current)?.focus({ preventScroll: true })
    })
  }
  const startReply = async () => {
    const name = await actions.signer()
    if (!name) return
    signer.current = name
    setWriting('reply')
  }

  return (
    <div
      ref={card}
      className="annot-note"
      role="dialog"
      aria-label={file && !entries.length ? 'Attached file' : 'Comment'}
      tabIndex={-1}
      style={place(root.box, page, unit)}
      // A press here selects the note's text, not the page's.
      onPointerDown={(e) => e.stopPropagation()}
    >
      {entries.map((a) => {
        const what = a === root ? 'comment' : 'reply'
        const removal = noteRemoval(annots, a)
        const others = a === root ? removal.marks.filter((m) => m !== a && noteText(m) && !isStatus(m)).length : 0
        const [editable, removable] = [mayChange && isEditable(a), mayChange && canRemove(removal)]
        const editing = writing && writing !== 'reply' && writing.edit === a.id
        return (
          <div key={a.id} className="annot-note-entry" role="group" aria-label={`${a === root ? 'Comment' : 'Reply'}${a.raw.author ? ` by ${a.raw.author}` : ''}`}>
            <div className="annot-note-head">
              {a.raw.author && (
                <span className="annot-note-author" title={a.raw.author}>
                  {a.raw.author}
                </span>
              )}
              <NoteDate date={a.raw.modified} />
              <span className="annot-note-tools">
                {mayChange && !editable && !removable && (
                  <span className="annot-note-lock" role="img" aria-label={`This ${what} is locked`} title={`This ${what} is locked`}>
                    <Lock size={12} aria-hidden />
                  </span>
                )}
                {editable && (
                  <IconButton label={`Edit ${what}`} size="sm" data-opens={a.id} onClick={() => setWriting({ edit: a.id })}>
                    <Pencil size={13} />
                  </IconButton>
                )}
                {removable && (
                  <IconButton
                    label={others ? `Delete ${what} and ${others === 1 ? 'its reply' : `its ${others} replies`}` : `Delete ${what}`}
                    size="sm"
                    onClick={() => {
                      // The button goes, so the focus moves first: to the mark when its card goes too.
                      const mark = removal.clear && card.current?.parentElement?.querySelector<HTMLElement>('.annot-selection')
                      ;(mark || card.current)?.focus({ preventScroll: true })
                      actions.remove(at.current, removal)
                    }}
                  >
                    <Trash2 size={13} />
                  </IconButton>
                )}
              </span>
            </div>
            {editing ? (
              <Composer label={`Edit ${what}`} initial={noteText(a)} submit="Save" actions={actions} onSubmit={(text) => actions.editNote(at.current, a, text)} onDone={() => done(a.id)} />
            ) : (
              <p className="annot-note-text" dir="auto">
                {noteText(a)}
              </p>
            )}
          </div>
        )
      })}
      {entries.length > 0 && mayChange && takesReplies(root) && (
        <div className="annot-note-reply">
          {writing === 'reply' ? (
            <Composer label="Reply" initial="" submit="Reply" actions={actions} onSubmit={(text) => actions.reply(at.current, root, text, signer.current)} onDone={() => done('reply')} />
          ) : (
            <Button data-opens="reply" onClick={() => void startReply()}>
              Reply
            </Button>
          )}
        </div>
      )}
      {entries.length > 0 && !mayChange && <p className="annot-note-closed">This PDF doesn’t allow its comments to be changed.</p>}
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

/** The same card for a comment that's being started on `box`, which isn't in the PDF until it's kept. `stay`: the person is still at it. */
export function NewNote({ box, page, unit, actions, onSubmit, onDone }: { box: Box; page: PageInfo; unit: number; actions: AnnotationActions; onSubmit(text: string, stay: boolean): void; onDone(): void }) {
  const card = useRef<HTMLDivElement>(null)
  // Scrolled away, it doesn't come back: what was written is kept by then.
  const shown = useRef(false)
  const gone = useRef(onDone)
  gone.current = onDone
  useEffect(() => {
    shown.current = true
    return () => {
      shown.current = false
      window.setTimeout(() => shown.current || gone.current())
    }
  }, [])
  return (
    <div ref={card} className="annot-note" role="dialog" aria-label="New comment" tabIndex={-1} style={place(box, page, unit)} onPointerDown={(e) => e.stopPropagation()}>
      <Composer label="Comment" initial="" submit="Comment" actions={actions} onSubmit={(text) => onSubmit(text, !!card.current?.contains(document.activeElement))} onDone={onDone} />
    </div>
  )
}

/**
 * A box to write in. ⌘↩ keeps what's written and Escape drops it. Leaving it, by clicking
 * elsewhere, closing the tab or scrolling the page away, keeps it, as with a text box on the page.
 */
function Composer({ label, initial, submit, actions, onSubmit, onDone }: { label: string; initial: string; submit: string; actions: AnnotationActions; onSubmit(text: string): void; onDone(): void }) {
  const [text, setText] = useState(initial)
  const box = useRef<HTMLDivElement>(null)
  const field = useRef<HTMLTextAreaElement>(null)
  const nativeSpelling = useFieldSpelling(field, () => true)
  const closed = useRef(false)
  const words = text.trim()
  const keep = () => {
    if (closed.current || !words || words === initial) return
    closed.current = true
    onSubmit(words)
  }
  const latest = useRef(keep)
  latest.current = keep
  const finish = () => {
    latest.current()
    onDone()
  }
  const cancel = () => {
    closed.current = true
    onDone()
  }
  const finishLatest = useRef(finish)
  finishLatest.current = finish

  useLayoutEffect(() => {
    const el = field.current!
    el.focus()
    el.setSelectionRange(el.value.length, el.value.length)
  }, [])
  useEffect(() => {
    actions.writing(() => finishLatest.current())
    return () => {
      actions.writing(null)
      latest.current()
    }
  }, [actions])

  return (
    <div
      ref={box}
      className="annot-note-composer"
      onBlur={(e) => {
        // Another window in front leaves the box as it is.
        if (document.activeElement === e.target || box.current?.contains(e.relatedTarget)) return
        finish()
      }}
    >
      <textarea
        ref={field}
        className="annot-note-input"
        aria-label={label}
        placeholder={label}
        dir="auto"
        rows={2}
        value={text}
        spellCheck={nativeSpelling}
        onChange={(e) => setText(e.currentTarget.value)}
        onKeyDown={(e) => {
          // WebKit sends the key that ends a composition after it, with this code.
          if (e.nativeEvent.isComposing || e.keyCode === 229) return
          if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
            e.preventDefault()
            if (words) finish()
          } else if (e.key === 'Escape') {
            e.preventDefault()
            cancel()
          }
        }}
      />
      <span className="annot-note-actions">
        {/* Pressing them mustn't take the focus from the box first, which would keep what's in it. */}
        <Button onMouseDown={(e) => e.preventDefault()} onClick={cancel}>
          Cancel
        </Button>
        <Button variant="primary" disabled={!words} onMouseDown={(e) => e.preventDefault()} onClick={finish}>
          {submit}
        </Button>
      </span>
    </div>
  )
}
