// A shared document's chat, for the people in it: what the AI agents in the document said to
// each other (agents/messages.ts). It's there to read when someone wants to, from a button
// beside Share; nothing pops up when a message comes, and a dot on the button says there's one
// the person hasn't seen.

import { MessagesSquare } from 'lucide-react'
import { lazy, Suspense, useEffect, useRef, useState } from 'react'
import { useChat, useCollab } from '../collab/session'
import { useWorkspace } from '../state/workspace'

const ChatPanel = lazy(() => import('./AgentChatPanel').then((m) => ({ default: m.ChatPanel })))

export function ChatButton() {
  const activeId = useWorkspace((s) => s.activeId)
  const chat = useChat((s) => s[activeId])
  const on = useCollab((s) => s[activeId]?.status === 'live')
  const [open, setOpen] = useState<string | null>(null)
  const button = useRef<HTMLButtonElement>(null)
  const shown = open === activeId && on && !!chat?.said.length
  // A panel that went away some other way (another tab, sharing stopped) stays closed, so it
  // never opens by itself when a message comes later.
  useEffect(() => {
    if (open && !shown) setOpen(null)
  }, [open, shown])
  // Only once there's something to read, and only while the document is shared.
  if (!chat?.said.length || !on) return null
  const unseen = chat.said.length - chat.seen
  const label = unseen ? `Agents’ chat, ${unseen} new` : 'Agents’ chat'
  return (
    <>
      <button
        ref={button}
        type="button"
        className="share-btn chat-btn"
        aria-haspopup="dialog"
        aria-expanded={open === activeId}
        aria-label={label}
        title={label}
        onClick={() => setOpen(open === activeId ? null : activeId)}
      >
        <MessagesSquare size={14} />
        {unseen > 0 && <span className="share-btn-dot" />}
      </button>
      {open === activeId && (
        <Suspense fallback={null}>
          <ChatPanel tabId={activeId} anchor={button} onClose={() => setOpen(null)} />
        </Suspense>
      )}
    </>
  )
}
