// What decides whether the code for servers (lib/servers.ts, state/serverTabs.ts, components/Servers.tsx)
// is loaded: someone has one, or is adding one. Until then it's not part of starting up.

import { create } from 'zustand'
import { useRemote } from '../lib/remote'

/** `from`: the computer whose documents Open from another computer shows, while it's open. */
export const useServersOn = create<{ on: boolean; adding: boolean; from: string | null }>(() => ({ on: false, adding: false, from: null }))

/** Opens Add a server. */
export const showAddServer = () => useServersOn.setState({ on: true, adding: true, from: null })

/** The computer opened from last, for this browser only. */
const LAST = 'workspace.computer'

/** Opens Open from another computer, at `id` or the one used last. Without any, there's one to add first. */
export function openFrom(id = localStorage.getItem(LAST)) {
  const machines = useRemote.getState().status?.machines ?? []
  const machine = machines.find((m) => m.id === id) ?? machines[0]
  if (!machine) return showAddServer()
  localStorage.setItem(LAST, machine.id)
  useServersOn.setState({ from: machine.id })
}

/** Turns them on once the list of computers has a server. Returns the undo. */
export function watchForServers(): () => void {
  const look = () => {
    if (useRemote.getState().status?.machines.some((m) => m.kind === 'ssh')) useServersOn.setState({ on: true })
  }
  look()
  return useRemote.subscribe(look)
}
