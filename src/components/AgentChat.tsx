// A shared document's agents and their chat, for the people in it: who's working in it, and what
// the AI agents said to each other (agents/messages.ts). It takes the inspector's place when the
// faces in the title bar are clicked; nothing pops up when a message comes, and a dot on the faces
// says there's one the person hasn't seen.

import { lazy, useEffect } from 'react'
import { create } from 'zustand'
import { useChat, useCollab } from '../collab/state'

export const AgentsPanel = lazy(() => import('./AgentChatPanel').then((m) => ({ default: m.AgentsPanel })))

/** The tab whose agents view is shown in place of its inspector, if any. */
export const useAgentsView = create<{ tabId: string | null }>(() => ({ tabId: null }))

export function toggleAgentsView(tabId: string) {
  useAgentsView.setState((s) => ({ tabId: s.tabId === tabId ? null : tabId }))
}

/** Whether a tab has a chat to show: only once there's something to read, and only while it's shared. */
export function useHasChat(tabId: string) {
  const said = useChat((s) => s[tabId]?.said.length ?? 0)
  const live = useCollab((s) => s[tabId]?.status === 'live')
  return said > 0 && live
}

/** Whether the tab's agents view is showing. It goes away by itself when sharing stops. */
export function useAgentsShown(tabId: string) {
  const asked = useAgentsView((s) => s.tabId === tabId)
  const has = useHasChat(tabId)
  // Gone some other way (sharing stopped): it stays closed, so it never opens by itself later.
  useEffect(() => {
    if (asked && !has) useAgentsView.setState({ tabId: null })
  }, [asked, has])
  return has && asked
}

/** How many of the tab's chat messages the person hasn't seen. */
export function useUnseen(tabId: string) {
  return useChat((s) => (s[tabId] ? s[tabId].said.length - s[tabId].seen : 0))
}
