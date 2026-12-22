// Shared with me: the documents others let this person into, which Home lists so they can come back
// without a code (src-tauri/src/collab/shared.rs keeps them). Only in the app: a browser has the link.

import { create } from 'zustand'
import { isTauri } from '../lib/platform'

export interface SharedDocument {
  /** Which document it is, whatever it's called now. */
  id: string
  title: string
  kind: string
  /** The person sharing it. */
  name: string
  /** When it was last opened, in seconds since 1970. */
  opened: number
}

interface SharedState {
  documents: SharedDocument[]
  /** Why the list can't be read. */
  error: string | null
  /** The one being opened, whose dialog shows how that goes (components/SharedWithMe.tsx). */
  opening: SharedDocument | null
}

export const useSharedWithMe = create<SharedState>(() => ({ documents: [], error: null, opening: null }))

const call = async <T>(cmd: string, args?: Record<string, unknown>) => (await import('@tauri-apps/api/core')).invoke<T>(cmd, args)

const said = (err: unknown) => String((err as Error)?.message ?? err)

/** Reads the list again. */
export async function loadSharedWithMe(): Promise<void> {
  if (!isTauri) return
  try {
    const documents = await call<SharedDocument[] | null>('shared_with_me')
    // Home shows without the list whatever the answer.
    useSharedWithMe.setState({ documents: Array.isArray(documents) ? documents : [], error: null })
  } catch (err) {
    useSharedWithMe.setState({ documents: [], error: said(err) })
  }
}

/** Keeps a document this person is in now. Its id in the list, or null when it can't be kept, which doesn't stop the document. */
export async function keepShared(document: { invite: string; seat: string; title: string; kind: string; name: string }): Promise<string | null> {
  if (!isTauri) return null
  try {
    const id = await call<string>('shared_with_me_keep', document)
    void loadSharedWithMe()
    return id
  } catch (err) {
    console.warn(said(err))
    return null
  }
}

/** Takes a document off the list: the person asked, or its sharing is over. */
export async function forgetShared(id: string): Promise<void> {
  if (!isTauri) return
  try {
    await call('shared_with_me_forget', { id })
  } catch (err) {
    console.warn(said(err))
  }
  await loadSharedWithMe()
}

/** What to come back to a document with. */
export const wayBack = (id: string) => call<{ invite: string; seat: string }>('shared_with_me_open', { id })

/** The host's answers after which no try can work again: it stopped sharing, or removed this person. */
export const OVER = ['no-session', 'removed']

/** The host's reason for not letting this copy in (`JoinFailed` in src-tauri/src/collab/mod.rs), when it gave one. */
export const reasonFor = (err: unknown): string | null => (err as { code?: string | null } | null)?.code ?? null
