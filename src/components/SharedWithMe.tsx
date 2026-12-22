// Home's list of documents others share with this person (collab/shared.ts), and the dialog while one
// opens. Nothing is asked of anyone until one is clicked, so the list doesn't say who's online.

import { MoreHorizontal } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { forgetShared, loadSharedWithMe, OVER, reasonFor, useSharedWithMe, type SharedDocument } from '../collab/shared'
import { askName } from '../state/name'
import { cancelWarm, scheduleWarm, warmEditor } from './editorLoader'
import { Button, IconButton, KindIcon, Modal, PopoverMenu, Spinner } from './ui'
import './sharedWithMe.css'

const open = (d: SharedDocument) => useSharedWithMe.setState({ opening: d })

export function SharedWithMe() {
  const documents = useSharedWithMe((s) => s.documents)
  const error = useSharedWithMe((s) => s.error)
  const opening = useSharedWithMe((s) => s.opening)
  const [menu, setMenu] = useState<{ x: number; y: number; align?: 'end'; document: SharedDocument; opener: HTMLElement } | null>(null)
  const list = useRef<HTMLUListElement>(null)
  useEffect(() => {
    void loadSharedWithMe()
  }, [])
  // The next one's More takes the focus the removed one had.
  const remove = (d: SharedDocument) => {
    const at = documents.indexOf(d)
    void forgetShared(d.id).then(() =>
      requestAnimationFrame(() => {
        const more = list.current?.querySelectorAll<HTMLElement>('.shared-more')
        ;(more?.[at] ?? more?.[at - 1])?.focus()
      }),
    )
  }
  return (
    <>
      {(documents.length > 0 || error) && (
        <section className="home-recents home-shared" aria-labelledby="home-shared-title">
          <div className="home-recents-header">
            <h2 id="home-shared-title">Shared with me</h2>
          </div>
          {error && <p className="shared-error">{error}</p>}
          <ul className="shared-list" ref={list}>
            {documents.map((d) => (
              <li
                key={d.id}
                onContextMenu={(e) => {
                  const opener = (e.target as HTMLElement).closest('button')
                  if (!opener) return
                  e.preventDefault()
                  setMenu({ x: e.clientX, y: e.clientY, document: d, opener })
                }}
              >
                <button
                  type="button"
                  className="shared-row"
                  onPointerEnter={() => scheduleWarm(d.kind, 100)}
                  onPointerLeave={cancelWarm}
                  onPointerDown={() => warmEditor(d.kind)}
                  onClick={() => open(d)}
                >
                  <KindIcon kind={d.kind} size={14} />
                  <span className="shared-title">{d.title}</span>
                  <span className="shared-name">{d.name}</span>
                </button>
                <IconButton
                  label="More"
                  aria-label={`More for ${d.title}`}
                  size="sm"
                  className="shared-more"
                  aria-haspopup="menu"
                  aria-expanded={menu?.document.id === d.id}
                  onClick={(e) => {
                    const rect = e.currentTarget.getBoundingClientRect()
                    setMenu({ x: rect.right, y: rect.bottom + 4, align: 'end', document: d, opener: e.currentTarget })
                  }}
                >
                  <MoreHorizontal size={15} />
                </IconButton>
              </li>
            ))}
          </ul>
        </section>
      )}
      {menu && (
        <PopoverMenu
          anchor={menu}
          opener={menu.opener}
          onClose={() => setMenu(null)}
          items={[
            { label: 'Open', onSelect: () => open(menu.document) },
            { label: 'Remove from list', separatorBefore: true, onSelect: () => remove(menu.document) },
          ]}
        />
      )}
      {opening && <Opening key={opening.id} document={opening} />}
    </>
  )
}

/** Why a document can't be opened now, in one sentence, from the host's answer or its silence. */
function why(err: unknown, name: string): string {
  switch (reasonFor(err)) {
    case 'no-session':
      return `${name} stopped sharing this document.`
    case 'removed':
      return `${name} removed you from this document.`
    case 'paused':
      return `${name} doesn’t have this document open right now.`
    case 'no-seat':
      return `You need a new code from ${name} to open this document.`
    case 'version':
      return `You and ${name} have different versions of Writan, and need the same one to edit together.`
    case 'busy':
      return 'Too many people are joining right now. Try again in a minute.'
  }
  // This app's own reasons are errors. What's left is a connection that didn't happen.
  if (err instanceof Error) return err.message
  return `Couldn’t reach ${name}’s computer. It may be offline, Writan may be closed there, or ${name} may have stopped sharing.`
}

/** Shown from the click until the document opens in a tab, or why it can't. */
function Opening({ document }: { document: SharedDocument }) {
  const [failed, setFailed] = useState<unknown>(null)
  const [tries, setTries] = useState(0)
  const dialog = useRef<HTMLDivElement>(null)
  const close = () => useSharedWithMe.setState({ opening: null })
  useEffect(() => {
    let cancelled = false
    let done = false
    void (async () => {
      const who = await askName('The people in the document see it.')
      if (cancelled) return
      if (!who) return close()
      const { openShared } = await import('../collab/session')
      try {
        await openShared(document, who, () => cancelled)
        done = true
        if (!cancelled) close()
      } catch (err) {
        done = true
        if (!cancelled) setFailed(err ?? 'failed')
      }
    })()
    return () => {
      cancelled = true
      if (!done) void import('../collab/transport').then((m) => m.cancelJoins())
    }
  }, [document, tries])
  useEffect(() => {
    dialog.current?.focus({ preventScroll: true })
  }, [failed])
  const reason = reasonFor(failed)
  const over = !!reason && (OVER.includes(reason) || reason === 'no-seat')
  return (
    <Modal placement="top" dim="light" layer="picker" closeOnEscape onClose={close}>
      <div ref={dialog} tabIndex={-1} className="dialog shared-opening" role="dialog" aria-modal="true" aria-labelledby="shared-opening-title" aria-describedby={failed ? 'shared-opening-why' : undefined}>
        <div className="dialog-text">
          <h2 id="shared-opening-title">{failed ? `Couldn’t open ${document.title}` : `Opening ${document.title}…`}</h2>
          {!!failed && <p id="shared-opening-why">{why(failed, document.name)}</p>}
        </div>
        <div className="dialog-actions">
          {failed ? (
            <>
              <Button
                variant="quiet"
                onClick={() => {
                  close()
                  void forgetShared(document.id)
                }}
              >
                Remove from list
              </Button>
              <Button onClick={close}>Close</Button>
              {!over && (
                <Button
                  variant="primary"
                  onClick={() => {
                    setFailed(null)
                    setTries((n) => n + 1)
                  }}
                >
                  Try again
                </Button>
              )}
            </>
          ) : (
            <>
              <Spinner size={14} />
              <Button onClick={close}>Cancel</Button>
            </>
          )}
        </div>
      </div>
    </Modal>
  )
}
