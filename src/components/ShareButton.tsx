import { Users } from 'lucide-react'
import { lazy, useEffect, useRef } from 'react'
import type { PeerAvatar as PeerAvatarType } from '../collab/cursors'
import { SHAREABLE, useCollab } from '../collab/state'
import { isTauri } from '../lib/platform'
import { useSharePanel } from '../state/modals'
import { useWorkspace } from '../state/workspace'
import { LazyBoundary } from './LazyBoundary'

const SharePanel = lazy(() => import('./Share').then((m) => ({ default: m.SharePanel })))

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

export function ShareButton() {
  const activeId = useWorkspace((s) => s.activeId)
  const kind = useWorkspace((s) => s.tabs.find((t) => t.id === s.activeId)?.kind)
  const state = useCollab((s) => s[activeId])
  const openFor = useSharePanel((s) => s.tabId)
  const button = useRef<HTMLButtonElement>(null)
  const on = state?.status === 'live' || state?.status === 'connecting'
  // Pre-warm PeerAvatar as soon as sharing starts so joining peers render with zero flicker/race.
  useEffect(() => {
    if (on && !loadedAvatar) void loadAvatar().catch(() => {})
  }, [on])
  if (!kind || (!SHAREABLE.has(kind) && !state)) return null
  const live = on && !state.private
  const peers = on ? state.peers : []
  const label = live ? (state.role === 'host' ? (state.internet ? 'Shared' : 'Shared on your network') : 'Editing a shared document') : isTauri ? 'Share' : 'Share on your network'
  const waiting = live ? (state.waiting?.length ?? 0) : 0
  const Avatar = loadedAvatar ?? LazyPeerAvatar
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
        onClick={() => useSharePanel.setState({ tabId: openFor === activeId ? null : activeId })}
      >
        {peers.length ? (
          <LazyBoundary fallback={<Users size={14} />}>
            <span className="share-stack">
              {peers.slice(0, 3).map((p) => (
                <Avatar key={p.client} peer={p} />
              ))}
            </span>
          </LazyBoundary>
        ) : (
          <Users size={14} />
        )}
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
