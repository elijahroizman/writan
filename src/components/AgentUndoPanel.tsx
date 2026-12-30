// The panel for undoing AI agents' edits: for each agent, its last edit or all of them. What it
// did shows in the panel, since some edits can stay (someone changed the same thing after).

import './share.css'
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { agentEditsLeft, type AgentEdits, loadAgentUndo, undoAgentEdits, type Undone, useAgentEdits, useAgentUndo } from '../collab/agentEdits'
import { PeerAvatar } from '../collab/cursors'
import { keyLabel } from '../lib/keys'
import { Button } from './ui'

/** What undoing did, in words. */
function said(name: string, { changed, kept }: Undone): string {
  const stays = kept ? `Some of ${name}’s edits stay, because they were changed after ${name} made them.` : ''
  if (changed) return [`Undone. ${keyLabel('Mod+Z')} brings them back.`, stays].filter(Boolean).join(' ')
  return stays || 'Nothing left to undo.'
}

export function AgentUndoPanel({ tabId, anchor }: { tabId: string; anchor: React.RefObject<HTMLElement | null> }) {
  const agents = useAgentEdits((s) => s[tabId]) ?? []
  const asked = useAgentUndo((s) => s.asked)
  const panel = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState({ x: 0, y: 0 })
  const [note, setNote] = useState<string | null>(null)
  // Read again after each undo.
  const [turn, setTurn] = useState(0)
  useEffect(() => void loadAgentUndo(tabId)?.then(() => setTurn((n) => n + 1)), [tabId])
  const left = useMemo(() => new Map(agents.map((a) => [a.name, agentEditsLeft(tabId, a)])), [agents, tabId, turn])

  useLayoutEffect(() => {
    const place = () => {
      const rect = anchor.current?.getBoundingClientRect()
      const el = panel.current
      if (rect && el) setPos({ x: Math.max(8, Math.min(rect.right - el.offsetWidth, window.innerWidth - el.offsetWidth - 8)), y: rect.bottom + 8 })
    }
    place()
    window.addEventListener('resize', place)
    return () => window.removeEventListener('resize', place)
  }, [anchor])

  useEffect(() => {
    const close = () => useAgentUndo.setState({ tabId: null })
    // Opened by undoing while typing, it leaves the caret where it is.
    if (!useAgentUndo.getState().asked) panel.current?.focus({ preventScroll: true })
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && close()
    const onDown = (e: PointerEvent) => {
      const target = e.target as Node
      if (!panel.current?.contains(target) && !anchor.current?.contains(target)) close()
    }
    window.addEventListener('keydown', onKey)
    window.addEventListener('pointerdown', onDown, true)
    return () => {
      window.removeEventListener('keydown', onKey)
      window.removeEventListener('pointerdown', onDown, true)
    }
  }, [anchor])

  const run = (a: AgentEdits, which: 'last' | 'all') => {
    setNote(said(a.name, undoAgentEdits(tabId, a, which)))
    setTurn((n) => n + 1)
  }

  return createPortal(
    <div ref={panel} className="share-panel agent-undo-panel" role="dialog" aria-labelledby="agent-undo-title" tabIndex={-1} style={{ left: pos.x, top: pos.y }}>
      <header className="share-head">
        <h2 id="agent-undo-title">Undo agents’ edits</h2>
        <p>{asked && !note ? 'You have no edits of your own left to undo. Undoing an agent’s keeps everyone else’s.' : 'Your own edits stay, and so do everyone else’s.'}</p>
      </header>
      <div className="share-sec">
        {agents.map((a) => {
          const none = !left.get(a.name)?.changed
          return (
            <div key={a.name} className="share-ask">
              <PeerAvatar peer={{ client: a.clients[0], name: a.name, agent: a.agent, color: a.color }} />
              <span className="share-ask-name">{a.name}</span>
              <Button disabled={none} aria-label={`Undo ${a.name}’s last edit`} onClick={() => run(a, 'last')}>
                Last edit
              </Button>
              <Button disabled={none} aria-label={`Undo all of ${a.name}’s edits`} onClick={() => run(a, 'all')}>
                All edits
              </Button>
            </div>
          )
        })}
      </div>
      <p className="agent-undo-note" role="status">
        {note}
      </p>
    </div>,
    document.body,
  )
}
