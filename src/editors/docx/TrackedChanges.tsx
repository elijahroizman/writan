import { Check, X } from 'lucide-react'
import { useState } from 'react'
import { Button, Hint, IconButton, LinkButton, Switch } from '../../components/ui'
import { BlockRow, Count } from '../blocks'
import type { Revision, WordEngine } from '../../engine/word/engine'
import { useDocxEditor, useWordSelector } from '../../engine/word/react'
import { askName, personName, useName } from '../../state/name'
import { Restriction } from './Restriction'
import { useCommands } from './useCommands'

const NONE: Revision[] = []
const SHOWN = 50

const LABEL: Record<Revision['kind'], string> = {
  insertion: 'Inserted',
  deletion: 'Deleted',
  movedFrom: 'Moved from',
  movedTo: 'Moved to',
  formatting: 'Formatted',
  paragraph: 'Paragraph mark',
  row: 'Table row',
  column: 'Table columns',
  cells: 'Table cells',
}

export const TRACKING_NEEDS_NAME = 'Your tracked changes are signed with it.'

export function TrackSwitch({ editor, count }: { editor: WordEngine; count?: number }) {
  const tracking = useWordSelector((e) => e.state.tracking, false)
  const restricted = useWordSelector((e) => !!e.state.restriction, false)
  return (
    <BlockRow end={<Switch label="Track changes" checked={tracking} disabled={restricted} onChange={(on) => editor.setTracking(on, personName())} />}>
      Track changes <Count n={count} />
    </BlockRow>
  )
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
  const restricted = useWordSelector((e) => !!e.state.restriction, false)
  const name = useName((s) => s.name)
  const [shown, setShown] = useState(SHOWN)
  const [unpaired, setUnpaired] = useState<Revision>()
  const ready = useCommands('Writan couldn’t accept or reject the change')
  if (!editor) return null
  const resolve = (accept: boolean, index?: number) => {
    setUnpaired(undefined)
    const change = index === undefined ? undefined : changes[index]
    void ready(() => {
      if (index === undefined || !change) editor.resolveRevisions(accept)
      // (Someone else's change can have come in while the code loaded.)
      else if (editor.revisions()[index]?.id === change.id && editor.resolveRevision(index, accept) === 0) {
        if (change.kind === 'movedFrom' || change.kind === 'movedTo') setUnpaired(change)
      }
      editor.focus()
    })
  }
  const go = (index: number) => {
    if (editor.selectRevision(index)) editor.focus()
  }
  return (
    <>
      <TrackSwitch editor={editor} count={changes.length} />
      {restricted && <Restriction />}
      {tracking && !name && (
        <Hint>
          Your changes are signed “Author”. <LinkButton onClick={() => void askName(TRACKING_NEEDS_NAME)}>Add your name</LinkButton>
        </Hint>
      )}
      {/* The code that settles them loads as the pointer gets here, so it's there for the click. */}
      {changes.length > 0 && (
        <div style={{ display: 'contents' }} onMouseEnter={() => void editor.loadCommands().catch(() => {})}>
          <BlockRow end={<Switch label="Show markup" checked={markup} onChange={(show) => editor.showMarkup(show)} />}>Show markup</BlockRow>
          <div className="row">
            <Button style={{ flex: 1 }} disabled={restricted} onClick={() => resolve(true)} title="Keep every change and remove its mark">
              <Check size={14} /> Accept all
            </Button>
            <Button style={{ flex: 1 }} disabled={restricted} onClick={() => resolve(false)} title="Put the original text back">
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
                  <IconButton label={`Accept ${LABEL[r.kind].toLowerCase()} change`} size="sm" disabled={restricted} onClick={() => resolve(true, i)}>
                    <Check size={12} />
                  </IconButton>
                  <IconButton label={`Reject ${LABEL[r.kind].toLowerCase()} change`} size="sm" disabled={restricted} onClick={() => resolve(false, i)}>
                    <X size={12} />
                  </IconButton>
                </span>
              </li>
            ))}
          </ul>
          {unpaired && changes.includes(unpaired) && <Hint>Writan couldn't match both ends of this move. It remains unchanged.</Hint>}
          {changes.length > shown && <Button onClick={() => setShown(shown + SHOWN)}>Show {Math.min(SHOWN, changes.length - shown)} more</Button>}
        </div>
      )}
    </>
  )
}
