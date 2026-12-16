import { Check, X } from 'lucide-react'
import { useEffect, useState } from 'react'
import { displayName } from '../../collab/state'
import { Button, Hint, IconButton, Switch, TextField } from '../../components/ui'
import { BlockRow, Count } from '../blocks'
import type { Revision } from '../../engine/word/engine'
import { useDocxEditor, useWordSelector } from '../../engine/word/react'
import { authorName } from './Comments'

const NONE: Revision[] = []
const SHOWN = 50
const NAME_KEY = 'workspace.authorName'

const LABEL: Record<Revision['kind'], string> = {
  insertion: 'Inserted',
  deletion: 'Deleted',
  movedFrom: 'Moved from',
  movedTo: 'Moved to',
  formatting: 'Formatted',
  paragraph: 'Paragraph mark',
  row: 'Table row',
}

/** The name tracked changes are made under: the one comments use, else the one others see when sharing. */
export function trackAuthor(): string {
  return authorName() || displayName()
}

/**
 * Track changes: recording edits as tracked changes (the document's setting), showing them
 * with or without their marks, and the document's changes, each to go to, accept or reject.
 */
export function TrackedChanges() {
  const editor = useDocxEditor()
  const changes = useWordSelector((e) => e.revisions(), NONE)
  const tracking = useWordSelector((e) => e.state.tracking, false)
  const markup = useWordSelector((e) => e.state.markup, true)
  const [name, setName] = useState(trackAuthor)
  const [shown, setShown] = useState(SHOWN)
  const [unpaired, setUnpaired] = useState<Revision>()
  useEffect(() => {
    if (editor && name.trim()) editor.setAuthor(name.trim())
  }, [editor, name])
  if (!editor) return null
  const resolve = (accept: boolean, index?: number) => {
    setUnpaired(undefined)
    if (index === undefined) editor.resolveRevisions(accept)
    else if (editor.resolveRevision(index, accept) === 0) {
      const change = changes[index]
      if (change.kind === 'movedFrom' || change.kind === 'movedTo') setUnpaired(change)
    }
    editor.focus()
  }
  const go = (index: number) => {
    if (editor.selectRevision(index)) editor.focus()
  }
  return (
    <>
      <BlockRow end={<Switch label="Track changes" checked={tracking} onChange={(on) => editor.setTracking(on, name.trim())} />}>
        Track changes <Count n={changes.length} />
      </BlockRow>
      {tracking && !trackAuthor() && (
        <TextField
          value={name}
          placeholder="Your name"
          aria-label="Your name for tracked changes"
          onChange={(e) => {
            setName(e.currentTarget.value)
            if (e.currentTarget.value.trim()) localStorage.setItem(NAME_KEY, e.currentTarget.value.trim())
          }}
        />
      )}
      {changes.length > 0 && (
        <>
          <BlockRow end={<Switch label="Show markup" checked={markup} onChange={(show) => editor.showMarkup(show)} />}>Show markup</BlockRow>
          <div className="row">
            <Button style={{ flex: 1 }} onClick={() => resolve(true)} title="Keep every change and remove its mark">
              <Check size={14} /> Accept all
            </Button>
            <Button style={{ flex: 1 }} onClick={() => resolve(false)} title="Put the original text back">
              <X size={14} /> Reject all
            </Button>
          </div>
          <ul className="revision-list" aria-label="Tracked changes">
            {changes.slice(0, shown).map((r, i) => (
              <li key={i} className={`revision ${r.kind}`}>
                <button type="button" className="revision-go" onClick={() => go(i)} title="Show on the page">
                  <span className="revision-dot" style={{ background: r.color }} aria-hidden />
                  <span className="revision-kind">{LABEL[r.kind]}</span>
                  {r.author && <span className="revision-author">{r.author}</span>}
                  {r.text && <span className="revision-text" title={r.text}>{r.text}</span>}
                </button>
                <span className="revision-actions">
                  <IconButton label={`Accept ${LABEL[r.kind].toLowerCase()} change`} size="sm" onClick={() => resolve(true, i)}>
                    <Check size={12} />
                  </IconButton>
                  <IconButton label={`Reject ${LABEL[r.kind].toLowerCase()} change`} size="sm" onClick={() => resolve(false, i)}>
                    <X size={12} />
                  </IconButton>
                </span>
              </li>
            ))}
          </ul>
          {unpaired && changes.includes(unpaired) && <Hint>Writan couldn't match both ends of this move. It remains unchanged.</Hint>}
          {changes.length > shown && <Button onClick={() => setShown(shown + SHOWN)}>Show {Math.min(SHOWN, changes.length - shown)} more</Button>}
        </>
      )}
    </>
  )
}
