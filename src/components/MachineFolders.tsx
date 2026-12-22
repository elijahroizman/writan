// The folders of one of the person's other computers, in the sidebar. Loaded when one is unfolded.

import { Folder } from 'lucide-react'
import { useEffect, useState } from 'react'
import { displayPath, type Machine, machineFolders, type RemoteFolder } from '../lib/remote'
import { retryServer, useServers } from '../lib/servers'
import { useFolder } from '../state/folder'
import { ServerTrouble } from './Servers'

/** A computer's shared folders; clicking one opens it in the folder sidebar. */
export function MachineFolders({ machine, root }: { machine: Machine; root: string | null }) {
  const rev = useFolder((s) => s.rev)
  const [folders, setFolders] = useState<RemoteFolder[] | null>(null)
  const [error, setError] = useState(false)
  const [busy, setBusy] = useState(false)
  const server = useServers((s) => s.states[machine.id])
  // Look again once it's back.
  const online = server?.state === 'online'
  useEffect(() => {
    let live = true
    setError(false)
    machineFolders(machine.id).then(
      (f) => live && setFolders(f),
      () => live && setError(true),
    )
    return () => {
      live = false
    }
  }, [machine.id, rev, online])
  const retry = async () => {
    setBusy(true)
    await retryServer(machine.id).catch(() => {})
    setBusy(false)
  }
  if (machine.kind === 'ssh' && (error || server?.state === 'offline' || server?.state === 'signIn')) {
    return <ServerTrouble name={machine.name} error={server?.error} busy={busy} onRetry={() => void retry()} />
  }
  if (error) return <p className="explorer-empty faint">Can’t reach {machine.name}.</p>
  if (!folders) return <p className="explorer-empty faint">Looking…</p>
  if (!folders.length) return <p className="explorer-empty faint">{machine.name} shares no folders.</p>
  return (
    <div role="group">
      {folders.map((f) => (
        <button
          key={f.path}
          type="button"
          role="treeitem"
          className={`explorer-row dir ${root === f.path ? 'active' : ''}`}
          style={{ paddingLeft: 8 + 16 + 18 }}
          title={displayPath(f.path)}
          onClick={() => useFolder.getState().open(f.path)}
        >
          <Folder size={14} />
          <span className="explorer-name">{f.name}</span>
        </button>
      ))}
    </div>
  )
}
