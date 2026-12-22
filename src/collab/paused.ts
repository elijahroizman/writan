// Documents shared from here whose sharing is paused: their tab closed, or Writan quit or crashed. The
// app keeps them on this computer (src-tauri/src/collab/paused.rs). Part of what every Office editor
// loads, so only asking about them is here: going on is in session.ts.

import { isTauri } from '../lib/platform'
import { diskDigest, useWorkspace } from '../state/workspace'
import { resetNative, useCollab } from './state'

const call = async <T>(cmd: string, args?: Record<string, unknown>) => (await import('@tauri-apps/api/core')).invoke<T>(cmd, args)

/** What was paused for a document (`Resumed` in paused.rs). */
export type Paused =
  /** Something else changed its file meanwhile, so the person chooses. */
  | { t: 'changed'; session: string }
  /** It's going on: the relay has it, and waits for this copy. */
  | { t: 'open'; session: string; token: string; hostKey: string; localUrl: string; saved: boolean }

/** Has the app go on with what's paused for the document at `path`, whose file holds `sha`.
 * `shared`: also when something else changed the file. */
export async function resumePaused(path: string, sha: string | null, shared: boolean): Promise<Paused | null> {
  return call<Paused | null>('collab_resume', { path, sha, shared })
}

/** Deletes a paused session. */
export async function forgetPaused(session: string): Promise<void> {
  await call('collab_forget', { session })
}

/** A tab's document is open: goes on sharing it if that was paused. */
export async function resumeShared(tabId: string): Promise<void> {
  const path = useWorkspace.getState().tabs.find((t) => t.id === tabId)?.path
  if (!isTauri || !path || useCollab.getState()[tabId]) return
  // The page before this one may have shared it.
  await resetNative()
  const paused = await resumePaused(path, await diskDigest(tabId), false)
  if (paused) await (await import('./session')).goOn(tabId, paused)
}
