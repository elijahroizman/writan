// Shared with me: keeping, taking off and coming back to the documents others let this person into
// (state/sharedWithMe.ts has the list).

import { isTauri } from '../lib/platform'
import { loadSharedWithMe } from '../state/sharedWithMe'

const call = async <T>(cmd: string, args?: Record<string, unknown>) => (await import('@tauri-apps/api/core')).invoke<T>(cmd, args)

const said = (err: unknown) => String((err as Error)?.message ?? err)

/**
 * Which document a `writan-p2p://` invite is for, as the list names it (`Document::id` in
 * src-tauri/src/collab/shared.rs): its host's endpoint and its session.
 */
export function sharedId(url: string): string | undefined {
  try {
    const { addr, session } = JSON.parse(atob(url.slice('writan-p2p://'.length).replace(/-/g, '+').replace(/_/g, '/'))) as { addr: { id: string }; session: string }
    return addr.id && session ? `${addr.id}/${session}` : undefined
  } catch {
    return undefined
  }
}

/** Keeps a document this person is in now. False when it can't be kept, which doesn't stop the document. */
export async function keepShared(document: { invite: string; seat: string; title: string; kind: string; name: string }): Promise<boolean> {
  if (!isTauri) return false
  try {
    await call('shared_with_me_keep', document)
    void loadSharedWithMe()
    return true
  } catch (err) {
    console.warn(said(err))
    return false
  }
}

/** Takes a document off the list for the person. Fails when that can't be written: what lets them back in is still there then. */
export async function removeShared(id: string): Promise<void> {
  try {
    await call('shared_with_me_forget', { id })
  } catch (err) {
    throw new Error(said(err))
  }
  await loadSharedWithMe()
}

/** Takes a document off the list because its sharing is over. */
export async function forgetShared(id: string): Promise<void> {
  if (isTauri) await removeShared(id).catch((err) => console.warn(said(err)))
}

/** What to come back to a document with. Fails with this computer's own reason, as an `Error`, before anyone is dialed. */
export async function wayBack(id: string): Promise<{ invite: string; seat: string }> {
  try {
    return await call('shared_with_me_open', { id })
  } catch (err) {
    throw new Error(said(err))
  }
}

/** The host's answers after which no try can work again: it stopped sharing, or removed this person. */
export const OVER = ['no-session', 'removed']

/** The host's reason for not letting this copy in (`JoinFailed` in src-tauri/src/collab/mod.rs), when it gave one. */
export const reasonFor = (err: unknown): string | null => (err as { code?: string | null } | null)?.code ?? null
