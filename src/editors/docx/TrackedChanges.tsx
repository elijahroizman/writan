import { Check, X } from 'lucide-react'
import { useEffect, useState } from 'react'
import { displayName } from '../../collab/session'
import { Button, Hint, IconButton, Section, Switch, TextField } from '../../components/ui'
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
 * with or without their marks, and the body's changes, each to go to, accept or reject.
 */
export function TrackedChangesSection() {
  const editor = useDocxEditor()
  const changes = useWordSelector((e) => e.revisions(), NONE)
  const tracking = useWordSelector((e) => e.state.tracking, false)
  const markup = useWordSelector((e) => e.state.markup, true)
  const [name, setName] = useState(trackAuthor)
  useEffect(() => {
    if (editor && name.trim()) editor.setAuthor(name.trim())
  }, [editor, name])
  if (!editor) return null
  const resolve = (accept: boolean, index?: number) => {
    if (index === undefined) editor.resolveRevisions(accept)
    else editor.resolveRevision(index, accept)
    editor.focus()
  }
  const go = (index: number) => {
    if (editor.selectRevision(index)) editor.focus()
  }
  return (
    <Section title={changes.length ? `Track changes · ${changes.length}` : 'Track changes'} collapsible defaultOpen={tracking || changes.length > 0}>
      <div className="revision-toggle">
        <span>Track changes</span>
        <Switch label="Track changes" checked={tracking} onChange={(on) => editor.setTracking(on, name.trim())} />
      </div>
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
          <div className="revision-toggle">
            <span>Show markup</span>
            <Switch label="Show markup" checked={markup} onChange={(show) => editor.showMarkup(show)} />
          </div>
          <div className="row">
            <Button style={{ flex: 1 }} onClick={() => resolve(true)} title="Keep every change and remove its mark">
              <Check size={14} /> Accept all
            </Button>
            <Button style={{ flex: 1 }} onClick={() => resolve(false)} title="Put the original text back">
              <X size={14} /> Reject all
            </Button>
          </div>
          <ul className="revision-list" aria-label="Tracked changes">
            {changes.slice(0, SHOWN).map((r, i) => (
              <li key={i} className={`revision ${r.kind}`}>
                <button type="button" className="revision-go" onClick={() => go(i)} title="Show on the page">
                  <span className="revision-dot" style={{ background: r.color }} aria-hidden />
                  <span className="revision-kind">{LABEL[r.kind]}</span>
                  {r.author && <span className="revision-author">{r.author}</span>}
                  {r.text && <span className="revision-text" title={r.text}>{r.text}</span>}
                </button>
                {r.kind !== 'movedFrom' && r.kind !== 'movedTo' && <span className="revision-actions">
                  <IconButton label={`Accept ${LABEL[r.kind].toLowerCase()} change`} size="sm" onClick={() => resolve(true, i)}>
                    <Check size={12} />
                  </IconButton>
                  <IconButton label={`Reject ${LABEL[r.kind].toLowerCase()} change`} size="sm" onClick={() => resolve(false, i)}>
                    <X size={12} />
                  </IconButton>
                </span>}
              </li>
            ))}
          </ul>
          {changes.length > SHOWN && <Hint tone="faint">and {changes.length - SHOWN} more</Hint>}
        </>
      )}
      <Hint tone="faint" as="p">
        {tracking ? 'Edits are marked for others to accept or reject.' : changes.length ? 'Undo reverses accepting or rejecting.' : 'Turn on to mark your edits for review.'}
      </Hint>
    </Section>
  )
}
