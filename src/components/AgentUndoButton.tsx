// The title bar's button for undoing AI agents' edits (collab/agentEdits.ts). It shows once an agent
// has edited the document in front, and stays after the agent leaves.

import { Undo2 } from 'lucide-react'
import { useRef } from 'react'
import { useAgentEdits, useAgentUndo } from '../collab/agentEdits'
import { preloadable } from '../lib/preloadable'
import { LazyBoundary } from './LazyBoundary'
import { IconButton } from './ui'

const AgentUndoPanel = preloadable(() => import('./AgentUndoPanel').then((m) => ({ default: m.AgentUndoPanel })))

export function AgentUndoButton({ tabId }: { tabId: string }) {
  const agents = useAgentEdits((s) => s[tabId])
  const open = useAgentUndo((s) => s.tabId === tabId)
  const button = useRef<HTMLSpanElement>(null)
  if (!agents?.length) return null
  const label = agents.length === 1 ? `Undo ${agents[0].name}’s edits` : 'Undo agents’ edits'
  return (
    <span ref={button} className="agent-undo">
      <IconButton
        label={label}
        aria-haspopup="dialog"
        aria-expanded={open}
        onPointerEnter={() => void AgentUndoPanel.preload().catch(() => {})}
        onFocus={() => void AgentUndoPanel.preload().catch(() => {})}
        onClick={() => useAgentUndo.setState({ tabId: open ? null : tabId, asked: false })}
      >
        <Undo2 size={15} />
      </IconButton>
      {open && (
        <LazyBoundary>
          <AgentUndoPanel tabId={tabId} anchor={button} />
        </LazyBoundary>
      )}
    </span>
  )
}
