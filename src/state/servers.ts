// What decides whether the code for servers (lib/servers.ts, state/serverTabs.ts, components/Servers.tsx)
// is loaded: someone has one, or is adding one. Until then it's not part of starting up.

import { create } from 'zustand'
import { useRemote } from '../lib/remote'

export const useServersOn = create<{ on: boolean; adding: boolean }>(() => ({ on: false, adding: false }))

/** Opens Add a server. */
export const showAddServer = () => useServersOn.setState({ on: true, adding: true })

/** Turns them on once the list of computers has a server. Returns the undo. */
export function watchForServers(): () => void {
  const look = () => {
    if (useRemote.getState().status?.machines.some((m) => m.kind === 'ssh')) useServersOn.setState({ on: true })
  }
  look()
  return useRemote.subscribe(look)
}
