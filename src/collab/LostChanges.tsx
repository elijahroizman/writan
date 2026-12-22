// A change of this person's that someone else's beat: they changed the same cell, the same words
// or the same shape at the same moment, and the two couldn't merge. The note stays in the top right
// corner until it's dismissed or the change is put back over theirs, which is a new change undo
// takes back. A Word paragraph that's gone (someone joined it to another) can't be put back, so
// its text can be copied instead.

import { Button } from '../components/ui'
import { stripExtension } from '../lib/kinds'
import { useWorkspace } from '../state/workspace'
import { dismissLost, restoreLost, useLost } from './session'
import { lostDetail, useUndoLeft } from './state'

/** The notes for every shared tab's lost changes, or one tab's. */
export function LostNotes({ tabId }: { tabId?: string }) {
  const all = useLost()
  const tabs = useWorkspace((s) => s.tabs)
  const entries = Object.entries(all).filter(([id]) => !tabId || id === tabId)
  const titleOf = (id: string) => {
    const title = tabs.find((t) => t.id === id)?.title
    return title ? stripExtension(title) : null
  }
  return (
    <>
      {entries.flatMap(([id, list]) =>
        list.map((l) => {
          const title = tabId ? null : titleOf(id)
          return (
            <div key={`${id}:${l.id}`} className="arrival lost-change" role="alert">
              <span className="arrival-text">
                <span className="arrival-who">
                  <strong>Your change didn’t go in</strong>
                </span>
                <span className="lost-detail">{lostDetail(l)}</span>
                {title && <span className="arrival-doc">{title}</span>}
              </span>
              <span className="join-request-actions">
                <Button onClick={() => dismissLost(id, l.id)}>Dismiss</Button>
                {l.restore ? (
                  <Button variant="primary" title="Put your change back over theirs" onClick={() => restoreLost(id, l.id)}>
                    Put back
                  </Button>
                ) : l.text ? (
                  <Button
                    variant="primary"
                    title="Copy the text you wrote"
                    onClick={() => {
                      void navigator.clipboard?.writeText(l.text ?? '').catch(() => {})
                      dismissLost(id, l.id)
                    }}
                  >
                    Copy text
                  </Button>
                ) : null}
              </span>
            </div>
          )
        }),
      )}
    </>
  )
}

/** Says so when undo or redo leaves a change as it is, since someone else changed the same thing
 * after, in every tab or one. */
export function UndoNotes({ tabId }: { tabId?: string }) {
  const notes = useUndoLeft()
  return (
    <div className="arrivals-notes" role="status" aria-live="polite">
      {Object.entries(notes)
        .filter(([id]) => !tabId || id === tabId)
        .map(([, n]) => (
          <div key={n.id} className="arrival undo-left">
            <span className="arrival-text">
              <span className="arrival-who">
                <strong>{n.title}</strong>
              </span>
              <span className="lost-detail">{n.detail}</span>
            </span>
          </div>
        ))}
    </div>
  )
}

/** The corner with one tab's lost changes, for the web build, which has no other corner notes. */
export function LostChanges({ tabId }: { tabId: string }) {
  const has = useLost((s) => (s[tabId]?.length ?? 0) > 0)
  const undoLeft = useUndoLeft((s) => !!s[tabId])
  if (!has && !undoLeft) return null
  return (
    <div className="arrivals">
      <LostNotes tabId={tabId} />
      <UndoNotes tabId={tabId} />
    </div>
  )
}
