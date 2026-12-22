// The documents others let this person into, which Home lists so they can come back without a code
// (src-tauri/src/collab/shared.rs keeps them). Part of what Writan loads at launch, so only reading
// the list is here: showing it is in components/SharedWithMe.tsx, and changing it in collab/shared.ts.

import { create } from 'zustand'
import { isTauri } from '../lib/platform'

export interface SharedDocument {
  /** Which document it is, whatever it's called now. */
  id: string
  title: string
  kind: string
  /** The person sharing it. */
  name: string
}

export const useSharedWithMe = create<{
  documents: SharedDocument[]
  /** Why the list can't be read. */
  error: string | null
}>(() => ({ documents: [], error: null }))

/** Reads the list again. Only in the app: a browser has the link. */
export async function loadSharedWithMe(): Promise<void> {
  if (!isTauri) return
  try {
    const { invoke } = await import('@tauri-apps/api/core')
    const documents = await invoke<SharedDocument[] | null>('shared_with_me')
    // Home shows without the list whatever the answer.
    useSharedWithMe.setState({ documents: Array.isArray(documents) ? documents : [], error: null })
  } catch (err) {
    useSharedWithMe.setState({ documents: [], error: String(err) })
  }
}
