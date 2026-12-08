import { create } from 'zustand'

/** Whether agents can connect, and where. */
export interface AgentsStatus {
  state: 'off' | 'starting' | 'on' | 'error'
  /** The MCP URL every agent on this computer uses. */
  local: string | null
  message: string | null
}

export const useAgentsStatus = create<AgentsStatus>(() => ({ state: 'off', local: null, message: null }))

type Invoke = typeof import('@tauri-apps/api/core').invoke
let native: Promise<unknown> = Promise.resolve()

/** Changes the background MCP server one call at a time, in the order the page asked, so a quick
 * switch can't be undone by an earlier call that finishes later. */
export function inOrder<T>(job: (invoke: Invoke) => Promise<T>): Promise<T> {
  const run = native.then(async () => job((await import('@tauri-apps/api/core')).invoke))
  native = run.catch(() => {})
  return run
}
