// Home's list of documents others share with this person, and the dialog while one opens. It loads
// once there's something to list (Home.tsx). Nothing is asked of anyone until one is clicked, so the
// list doesn't say who's online.

import { MoreHorizontal } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { OVER, reasonFor, removeShared } from '../collab/shared'
import { hasOpenModal } from '../lib/editorFocus'
import { askName, useName } from '../state/name'
import { useSharedWithMe, type SharedDocument } from '../state/sharedWithMe'
import { cancelWarm, scheduleWarm, warmEditor } from './editorLoader'
import { Button, IconButton, KindIcon, Modal, PopoverMenu, Spinner } from './ui'
import './sharedWithMe.css'

/** How many show before Show all, so Recent stays in sight. */
const FIRST = 5

/** Takes a document off the list. Why it couldn't, or null once it's gone. */
const removing = (d: SharedDocument) => removeShared(d.id).then(() => null, (err: Error) => `${d.title} is still in the list. ${err.message}`)

export function SharedWithMe() {
  const documents = useSharedWithMe((s) => s.documents)
  const error = useSharedWithMe((s) => s.error)
  const [opening, setOpening] = useState<SharedDocument | null>(null)
  const [all, setAll] = useState(false)
  /** Why the last one couldn't be taken off. */
  const [stuck, setStuck] = useState<string | null>(null)
  const [menu, setMenu] = useState<{ x: number; y: number; align?: 'end'; document: SharedDocument; opener: HTMLElement } | null>(null)
  const list = useRef<HTMLUListElement>(null)
  const shown = all ? documents : documents.slice(0, FIRST)

  /** Puts the focus on a document's row, or once it's gone on the one in its place. */
  const focusRow = (id: string, at: number) =>
    requestAnimationFrame(() => {
      // Another one opened meanwhile, and has it.
      if (hasOpenModal()) return
      const rows = [...(list.current?.querySelectorAll<HTMLElement>('.shared-row') ?? [])]
      ;(rows.find((r) => r.dataset.id === id) ?? rows[at] ?? rows[at - 1])?.focus()
    })
  const remove = async (d: SharedDocument) => {
    const at = documents.indexOf(d)
    setStuck(await removing(d))
    focusRow(d.id, at)
  }
  return (
    <>
      <section className="home-recents home-shared" aria-labelledby="home-shared-title">
        <div className="home-recents-header">
          <h2 id="home-shared-title">Shared with me</h2>
          {documents.length > FIRST && (
            <button type="button" className="shared-all" aria-expanded={all} aria-controls="shared-list" onClick={() => setAll(!all)}>
              {all ? 'Show fewer' : `Show all ${documents.length}`}
            </button>
          )}
        </div>
        {(error ?? stuck) && (
          <p className="shared-error" role="alert">
            {error ?? stuck}
          </p>
        )}
        <ul className="shared-list" id="shared-list" ref={list}>
          {shown.map((d) => (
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
                data-id={d.id}
                onPointerEnter={() => scheduleWarm(d.kind, 100)}
                onPointerLeave={cancelWarm}
                onPointerDown={() => warmEditor(d.kind)}
                onClick={() => setOpening(d)}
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
      {menu && (
        <PopoverMenu
          anchor={menu}
          opener={menu.opener}
          onClose={() => setMenu(null)}
          items={[
            { label: 'Open', onSelect: () => setOpening(menu.document) },
            { label: 'Remove from list', separatorBefore: true, onSelect: () => void remove(menu.document) },
          ]}
        />
      )}
      {opening && (
        <Opening
          key={opening.id}
          document={opening}
          onOpened={() => setOpening(null)}
          onClose={() => {
            setOpening(null)
            focusRow(opening.id, documents.findIndex((d) => d.id === opening.id))
          }}
        />
      )}
    </>
  )
}

/** Why a document can't be opened now, from the host's answer, its silence, or this computer. */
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
  // This computer's own reasons are errors. What's left is a connection that didn't happen.
  if (err instanceof Error) return err.message
  return `Couldn’t reach ${name}’s computer. It may be offline, Writan may be closed there, or ${name} may have stopped sharing.`
}

/** Moves the focus among the dialog's own buttons, for Tab and Shift+Tab, also from outside it. */
function tabWithin(dialog: HTMLElement, back: boolean) {
  const buttons = [...dialog.querySelectorAll('button')].filter((b) => !b.disabled)
  // -1 while none of them has it: Tab goes to the first, Shift+Tab to the last.
  const at = buttons.indexOf(document.activeElement as HTMLButtonElement)
  buttons[back ? (at <= 0 ? buttons.length - 1 : at - 1) : (at + 1) % buttons.length]?.focus()
}

/** Shown from the click until the document opens in a tab, or why it can't. */
function Opening({ document: shared, onOpened, onClose }: { document: SharedDocument; onOpened: () => void; onClose: () => void }) {
  const [failed, setFailed] = useState<unknown>(null)
  const [tries, setTries] = useState(0)
  const [stuck, setStuck] = useState<string | null>(null)
  const dialog = useRef<HTMLDivElement>(null)
  const done = useRef({ onOpened, onClose })
  done.current = { onOpened, onClose }
  useEffect(() => {
    let cancelled = false
    let over = false
    void (async () => {
      const who = await askName('The people in the document see it.')
      if (cancelled) return
      if (!who) return done.current.onClose()
      const { openShared } = await import('../collab/session')
      try {
        await openShared(shared, who, () => cancelled)
        over = true
        if (!cancelled) done.current.onOpened()
      } catch (err) {
        over = true
        if (!cancelled) setFailed(err ?? 'failed')
      }
    })()
    return () => {
      cancelled = true
      if (!over) void import('../collab/transport').then((m) => m.cancelJoins())
    }
  }, [shared, tries])
  useEffect(() => {
    dialog.current?.focus({ preventScroll: true })
  }, [failed])
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // The question for their name is over this, and has its own.
      if (e.key !== 'Tab' || !dialog.current || useName.getState().asking) return
      e.preventDefault()
      tabWithin(dialog.current, e.shiftKey)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])
  const reason = reasonFor(failed)
  const final = !!reason && (OVER.includes(reason) || reason === 'no-seat')
  return (
    <Modal placement="top" dim="light" layer="picker" closeOnEscape onClose={onClose}>
      <div ref={dialog} tabIndex={-1} className="dialog shared-opening" role="dialog" aria-modal="true" aria-labelledby="shared-opening-title" aria-describedby={failed ? 'shared-opening-why' : undefined}>
        <div className="dialog-text">
          <h2 id="shared-opening-title">{failed ? `Couldn’t open ${shared.title}` : `Opening ${shared.title}…`}</h2>
          {!!failed && <p id="shared-opening-why">{why(failed, shared.name)}</p>}
          {stuck && (
            <p className="shared-stuck" role="alert">
              {stuck}
            </p>
          )}
        </div>
        <div className="dialog-actions">
          {failed ? (
            <>
              <Button
                variant="quiet"
                onClick={() =>
                  void removing(shared).then((why) => {
                    setStuck(why)
                    if (!why) onClose()
                  })
                }
              >
                Remove from list
              </Button>
              <Button onClick={onClose}>Close</Button>
              {!final && (
                <Button
                  variant="primary"
                  onClick={() => {
                    setFailed(null)
                    setStuck(null)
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
              <Button onClick={onClose}>Cancel</Button>
            </>
          )}
        </div>
      </div>
    </Modal>
  )
}
