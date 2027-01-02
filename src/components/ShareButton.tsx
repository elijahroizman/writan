import { Users } from 'lucide-react'
import { lazy, useEffect, useRef } from 'react'
import type { PeerAvatar as PeerAvatarType } from '../collab/cursors'
import { SHAREABLE, useCollab } from '../collab/state'
import { isTauri } from '../lib/platform'
import { useSharePanel } from '../state/modals'
import { useWorkspace } from '../state/workspace'
import { LazyBoundary } from './LazyBoundary'
import { preloadable } from '../lib/preloadable'

// Loaded when the pointer comes near the button, so the panel opens at once (lib/preloadable.tsx).
const SharePanel = preloadable(() => import('./Share').then((m) => ({ default: m.SharePanel })))

let loadedAvatar: typeof PeerAvatarType | null = null
let avatarPromise: Promise<{ default: typeof PeerAvatarType }> | null = null
const loadAvatar = () =>
  (avatarPromise ??= import('../collab/cursors')
    .then((m) => {
      loadedAvatar = m.PeerAvatar
      return { default: m.PeerAvatar }
    })
    .catch((err) => {
      avatarPromise = null
      throw err
    }))
const LazyPeerAvatar = lazy(loadAvatar)

/** Whether the tab in front can be shared, or is shared. */
export function canShare(tabId: string) {
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  return !!tab && (SHAREABLE.has(tab.kind) || !!useCollab.getState()[tabId])
}

/** The title bar's Share button: a text button that opens the Share panel. */
export function ShareButton() {
  const activeId = useWorkspace((s) => s.activeId)
  const kind = useWorkspace((s) => s.tabs.find((t) => t.id === s.activeId)?.kind)
  const state = useCollab((s) => s[activeId])
  const openFor = useSharePanel((s) => s.tabId)
  const button = useRef<HTMLButtonElement>(null)
  const on = state?.status === 'live' || state?.status === 'connecting'
  // It starts sharing as it opens, so it opens only for a click, not for coming back to the tab.
  useEffect(() => {
    const { tabId } = useSharePanel.getState()
    if (tabId && tabId !== activeId) useSharePanel.setState({ tabId: null })
  }, [activeId])
  // Pre-warm PeerAvatar as soon as sharing starts so joining peers render with zero flicker/race.
  useEffect(() => {
    if (on && !loadedAvatar) void loadAvatar().catch(() => {})
  }, [on])
  if (!kind || (!SHAREABLE.has(kind) && !state)) return null
  const live = on && !state.private
  const peers = on ? state.peers : []
  const label = live ? (state.role === 'host' ? (state.internet ? 'Shared' : 'Shared on your network') : 'Editing a shared document') : isTauri ? 'Share' : 'Share on your network'
  const waiting = live ? (state.waiting?.length ?? 0) : 0
  return (
    <>
      <button
        ref={button}
        type="button"
        className={`share-btn ${live ? 'live' : ''}`}
        aria-haspopup="dialog"
        aria-expanded={openFor === activeId}
        aria-label={label}
        title={label}
        onPointerEnter={() => void SharePanel.preload().catch(() => {})}
        onFocus={() => void SharePanel.preload().catch(() => {})}
        onClick={() => useSharePanel.setState({ tabId: openFor === activeId ? null : activeId })}
      >
        Share
        {live && (!peers.length || waiting > 0) && <span className="share-btn-dot" />}
      </button>
      {openFor === activeId && (
        <LazyBoundary>
          <SharePanel tabId={activeId} anchor={button} />
        </LazyBoundary>
      )}
    </>
  )
}

/** Who's in the document in front, each in a circle. They open the Share panel, which lists everyone. */
export function ShareFaces() {
  const activeId = useWorkspace((s) => s.activeId)
  const state = useCollab((s) => s[activeId])
  const on = state?.status === 'live' || state?.status === 'connecting'
  const peers = on ? state.peers : []
  if (!peers.length) return null
  const Avatar = loadedAvatar ?? LazyPeerAvatar
  const label = peers.map((p) => p.name).join(', ')
  return (
    <button type="button" className="share-faces" aria-label={label} title={label} onClick={() => useSharePanel.setState({ tabId: activeId })}>
      <LazyBoundary fallback={<Users size={14} />}>
        <span className="share-stack">
          {peers.slice(0, 3).map((p) => (
            <Avatar key={p.client} peer={p} />
          ))}
        </span>
      </LazyBoundary>
    </button>
  )
}
