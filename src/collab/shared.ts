// Shared with me: keeping, taking off and coming back to the documents others let this person into
// (state/sharedWithMe.ts has the list).

import { isTauri } from '../lib/platform'
import { loadSharedWithMe } from '../state/sharedWithMe'
import type { Where } from './transport'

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

/** The session an invite is to. */
export const sessionIn = (url: string) => sharedId(url)?.split('/')[1]

/** An invite, and this person's seat with whoever it's to. */
export interface Way {
  invite: string
  seat: string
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

/** Takes a document off the list for the person, and the copy that's kept of it here. Fails when that can't be written: what lets them back in is still there then. */
export async function removeShared(id: string): Promise<void> {
  await takeOff(id)
  await call('shared_kept_close', { id, forget: true }).catch((err) => console.warn(said(err)))
}

async function takeOff(id: string): Promise<void> {
  try {
    await call('shared_with_me_forget', { id })
  } catch (err) {
    throw new Error(said(err))
  }
  await loadSharedWithMe()
}

/** Whether the person has changes to a document that the one sharing it hasn't got. */
export const hasUnsent = (id: string): Promise<boolean> => call<boolean>('shared_kept_has_unsent', { id }).then((has) => has === true, () => false)

/** Takes a document off the list because its sharing is over. Its tab lets go of the kept copy (session.ts, `finish`). */
export async function forgetShared(id: string): Promise<void> {
  if (isTauri) await takeOff(id).catch((err) => console.warn(said(err)))
}

/** What to come back to a document with. Fails with this computer's own reason, as an `Error`, before anyone is dialed. */
export async function wayBack(id: string): Promise<Way & { meanwhile?: Where }> {
  try {
    return await call('shared_with_me_open', { id })
  } catch (err) {
    throw new Error(said(err))
  }
}

/** Someone else has a document for its host now, or (null) the host has it again. */
export async function movedShared(id: string, at: Where | null): Promise<void> {
  if (isTauri) await call('shared_with_me_moved', { id, at }).catch((err) => console.warn(said(err)))
}

/** Where a session's answer says it is now (`JoinFailed.at` in src-tauri/src/collab/mod.rs). */
export const movedTo = (err: unknown): Where | null => (err as { at?: Where } | null)?.at ?? null

/** The host's answers after which no try can work again: it stopped sharing, or removed this person. */
export const OVER = ['no-session', 'removed']

/** The host's reason for not letting this copy in (`JoinFailed` in src-tauri/src/collab/mod.rs), when it gave one. */
export const reasonFor = (err: unknown): string | null => (err as { code?: string | null } | null)?.code ?? null
