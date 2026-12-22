// The app's commands for unsaved edits to a server's file (src-tauri/src/remote/delta.rs): the
// version they're made on, which the server holds, and the edits as a delta on it.

import { isTauri } from './platform'

const core = () => import('@tauri-apps/api/core')
const asBytes = (data: ArrayBuffer | number[]) => new Uint8Array(data as ArrayBuffer)

/** Whether a command failed because the server no longer has the version edits were made on. */
export const isGone = (err: unknown) => String((err as Error)?.message ?? err).includes('__WRITAN_GONE__')

/** Has the server keep a version. False when it no longer has it. */
export const holdVersion = async (path: string, sha256: string) => (await core()).invoke<boolean>('unsaved_hold', { path, sha256 })
export const releaseVersion = async (path: string, sha256: string) => (await core()).invoke<void>('unsaved_release', { path, sha256 })

/** Version `sha256` of a server's file. */
export const unsavedBase = async (path: string, sha256: string) => asBytes(await (await core()).invoke('unsaved_base', { path, sha256 }))

const withBody = async (cmd: string, path: string, sha256: string, body: Uint8Array) =>
  asBytes(await (await core()).invoke(cmd, body, { headers: { 'x-path': encodeURIComponent(path), 'x-sha256': sha256 } }))

/** A document as a delta on version `sha256` of its file: only the new bytes, and where the rest is in that version. */
export const unsavedDiff = (path: string, sha256: string, document: Uint8Array) => withBody('unsaved_diff', path, sha256, document)
/** The document again. */
export const unsavedApply = (path: string, sha256: string, delta: Uint8Array) => withBody('unsaved_apply', path, sha256, delta)

/** The file's last tab closed: free what the app keeps of it in memory. */
export function forgetUnsaved(path: string) {
  if (isTauri) void core().then(({ invoke }) => invoke('unsaved_forget', { path })).catch(() => {})
}

// ── The keys what's stored of those edits is encrypted with (src-tauri/src/remote/keys.rs)

/** A new key, written to a file of its own. */
export async function newKey(): Promise<{ id: string; bytes: Uint8Array }> {
  const all = asBytes(await (await core()).invoke('unsaved_key_new'))
  return { id: new TextDecoder().decode(all.subarray(0, 32)), bytes: all.subarray(32) }
}
export const readKey = async (id: string) => asBytes(await (await core()).invoke('unsaved_key', { id }))
export const deleteKey = async (id: string) => (await core()).invoke<void>('unsaved_key_delete', { id })
/** Deletes every key but these. */
export const keepKeys = async (ids: string[]) => (await core()).invoke<void>('unsaved_keys_keep', { ids })
