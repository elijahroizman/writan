// A changed frontend: Writan's interface rebuilt from its source and loaded in place of its own
// (src-tauri/src/frontend.rs). This is the page's side: what's in use, and the reload when it
// changes. Agents' tools for it are in collab/agents/frontend.ts.

import { isTauri, listen } from './platform'

export interface FrontendStatus {
  /** The installed Writan's version, which a changed frontend has to be built for. */
  version: string
  /** The commit the installed Writan was built from, when known. */
  commit: string | null
  /** This page came from the trusted folder. */
  inUse: boolean
  /** The folder the person trusted, in use or not. */
  folder: string | null
  /** The interfaces folder: where agents keep changed interfaces, each in its own folder. */
  interfacesDir: string
  /** It didn't start, so Writan uses its own until the folder changes. */
  waiting: boolean
  /** Why Writan isn't using it, or what went wrong. */
  note: string | null
  /** Errors from the page in use, when it's the changed one. */
  errors: string[]
}

const invoke = async <T>(cmd: string, args?: Record<string, unknown>) => (await import('@tauri-apps/api/core')).invoke<T>(cmd, args)

export const frontendStatus = () => invoke<FrontendStatus>('frontend_status')

/** Whether Writan can use an agent's built folder, which has to be in the interfaces folder: rejects with why not. */
export const checkFrontend = (folder: string) => invoke<void>('frontend_check', { folder })

/** Uses the built folder. Ask the person first when an agent asked for it. Reload after. */
export const loadFrontend = (folder: string) => invoke<void>('frontend_use', { folder })

/** Writan's own interface from now on. Reload after. */
export const loadOwnFrontend = () => invoke<void>('frontend_default')

/** Puts the installed app's Office engines into a checkout of Writan's source. Returns how many files. */
export const addEnginesToSource = (folder: string) => invoke<number>('frontend_source', { folder })

/** Reloads the window, after keeping unsaved changes and the open tabs. */
export async function reloadWindow() {
  try {
    const [{ flushRecovery }, { persistSession }] = await Promise.all([import('./recovery'), import('../state/workspace')])
    persistSession()
    await flushRecovery()
  } finally {
    location.reload()
  }
}

/** Reloads when the app asks: the folder in use was rebuilt, or the interface changed. */
export function startFrontendReload() {
  if (isTauri) void listen('frontend-reload', () => void reloadWindow())
}
