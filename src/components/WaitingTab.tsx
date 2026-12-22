// What a tab shows while its file can't be opened from its server: the server is away, or edits
// kept from the last run can't be put back.

import { useState } from 'react'
import { withNetworkHint } from '../collab/network'
import { parseRemotePath, useRemote } from '../lib/remote'
import { retryServer } from '../lib/servers'
import type { DocTab } from '../state/workspace'
import { leaveKeptEdits, retryWaiting } from '../state/workspace'
import { Button, CenterState } from './ui'

export function WaitingTab({ tab }: { tab: DocTab }) {
  const id = parseRemotePath(tab.path ?? '')?.id ?? ''
  const server = useRemote((s) => s.status?.machines.find((m) => m.id === id)?.name) ?? id
  const [trying, setTrying] = useState(false)
  const { state, edits, message } = tab.waiting!

  const retry = async () => {
    setTrying(true)
    // What went wrong comes back with the next try to open it.
    await retryServer(id).catch(() => {})
    await retryWaiting(tab.id)
    setTrying(false)
  }

  if (state === 'connecting' || trying) {
    return (
      <CenterState spinner title={`Connecting to ${server}…`}>
        {edits && <p className="muted">Your unsaved edits to “{tab.title}” are kept on this computer.</p>}
      </CenterState>
    )
  }
  if (state === 'offline') {
    return (
      <CenterState title={`Waiting for ${server}`}>
        <p className="muted">
          {edits
            ? `Your unsaved edits to “${tab.title}” are kept on this computer. They come back when ${server} can be reached.`
            : `“${tab.title}” opens when ${server} can be reached.`}
        </p>
        {message && <p className="faint waiting-detail">{withNetworkHint(message)}</p>}
        <Button variant="primary" onClick={() => void retry()}>
          Retry
        </Button>
      </CenterState>
    )
  }
  return (
    <CenterState title="Your unsaved edits couldn’t be put back">
      <p className="muted">
        {state === 'gone'
          ? `${server} no longer has the version of “${tab.title}” they were made on.`
          : message}{' '}
        They’re still kept on this computer. Keep them to try again the next time Writan opens, or discard them. Either way, “{tab.title}” opens as it is now on {server}.
      </p>
      <div className="waiting-actions">
        <Button variant="danger" onClick={() => leaveKeptEdits(tab.id, true)}>
          Discard edits
        </Button>
        {state === 'failed' && <Button onClick={() => void retry()}>Retry</Button>}
        <Button variant="primary" onClick={() => leaveKeptEdits(tab.id, false)}>
          Keep edits
        </Button>
      </div>
    </CenterState>
  )
}
