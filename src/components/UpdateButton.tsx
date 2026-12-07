// The title bar's update button. Its panel (UpdatePanel.tsx) and the updater behind it load the
// first time the panel opens, so they stay out of the start-up bundle.

import { CircleArrowUp } from 'lucide-react'
import { useRef } from 'react'
import { displayVersion } from '../lib/versions'
import { toggleUpdatePanel, useUpdate, type UpdatePhase } from '../state/update'
import { LazyBoundary } from './LazyBoundary'
import { preloadable } from '../lib/preloadable'
import { Spinner } from './ui'

// Loaded when the pointer comes near the button, so the panel opens at once (lib/preloadable.tsx).
const UpdatePanel = preloadable(() => import('./UpdatePanel'))

export function buttonLabel(phase: UpdatePhase): string {
  switch (phase) {
    case 'checking':
      return 'Checking…'
    case 'downloading':
      return 'Downloading…'
    case 'installing':
      return 'Updating…'
    case 'ready':
      return 'Update'
    default:
      return 'Check for updates'
  }
}

export function UpdateButton() {
  const phase = useUpdate((s) => s.phase)
  const open = useUpdate((s) => s.open)
  const version = useUpdate((s) => s.version)
  const button = useRef<HTMLButtonElement>(null)

  const busy = phase === 'checking' || phase === 'downloading' || phase === 'installing'
  const title = phase === 'ready' && version ? `Writan ${displayVersion(version)} is ready to install` : busy ? buttonLabel(phase) : 'Check for updates'

  return (
    <>
      <button
        ref={button}
        type="button"
        className={`update-btn ${phase === 'ready' ? 'ready' : ''}`}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={title}
        title={title}
        onPointerEnter={() => void UpdatePanel.preload().catch(() => {})}
        onFocus={() => void UpdatePanel.preload().catch(() => {})}
        onClick={() => toggleUpdatePanel()}
      >
        {busy ? <Spinner size={14} /> : <CircleArrowUp size={14} />}
      </button>
      {open && (
        <LazyBoundary>
          <UpdatePanel anchor={button} />
        </LazyBoundary>
      )}
    </>
  )
}
