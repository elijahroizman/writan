// Office files protected with a password. A tab's `bytes` are such a file until its password is
// typed (components/LockedTab.tsx), and the document in it from then on. Its `password` stays with
// the tab, and everything written from it to a disk is protected with it: the file, its version
// history, and what crash recovery keeps (lib/recovery.ts). Nothing else of it may be stored, so it
// has no preview on Home, and it can't be shared, since a session keeps its document in a log.

import { isProtected } from './officeTypes'
import * as platform from './platform'
import { base64ToBytes, bytesToBase64 } from './base64'
import { cancel, cancelCompact, forceFullSnapshot, forget, inFlightTabs, leftOut, passwordOf, schedule } from './recovery'
import { changingPassword, collabHooks, isLocked, useWorkspace } from '../state/workspace'

/** What Excel protects a workbook with when it only suggests opening it read-only. Excel doesn't ask for it either. */
const EXCELS_OWN = 'VelvetSweatshop'

const crypt = () => import('../engine/crypt/client')

/** Opens a tab's file with `password`, or what it's likely to be. False when that's wrong. */
export async function unlockTab(tabId: string, password?: string): Promise<boolean> {
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  if (!tab?.bytes) return false
  const { bytes: file, recoveryOps, openEntry } = tab
  const tried = password ?? tab.password ?? EXCELS_OWN
  const bytes = await (await crypt()).openProtected(file, tried)
  if (!bytes) return false
  const open = notes(tried)
  const edits = { recoveryOps: recoveryOps && (await Promise.all(recoveryOps.map(open))), openEntry: openEntry && (await open(openEntry)) }
  // Reloaded or closed meanwhile: then this isn't its file any more.
  useWorkspace.setState((s) => ({ tabs: s.tabs.map((t) => (t.id === tabId && t.bytes === file ? { ...t, bytes, password: tried, ...edits } : t)) }))
  return true
}

/** A saved version of a file, without the password of the tab that has the file open. */
export async function readVersion(path: string, id: string): Promise<Uint8Array> {
  const bytes = await platform.readVersion(path, id)
  if (!isProtected(bytes)) return bytes
  const password = useWorkspace.getState().tabs.find((t) => t.path === path && t.password !== undefined)?.password
  const document = password === undefined ? null : await (await crypt()).openProtected(bytes, password)
  if (!document) throw new Error('This version has a different password. Open it as a copy to type it.')
  return document
}

/**
 * Gives a tab's file another password, or none, by saving it. False when it wasn't saved, and then
 * nothing changed.
 */
export async function setPassword(tabId: string, password: string | null): Promise<boolean> {
  const before = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  if (!before || changingPassword.has(tabId)) return false
  // A session's log has the document without a password.
  if (password !== null && collabHooks.inSession(tabId)) {
    await platform.showError('It’s shared, or an AI agent has it open, and that doesn’t work with a password. Stop sharing it first.', 'Couldn’t set a password')
    return false
  }
  changingPassword.add(tabId)
  let saved: boolean
  try {
    saved = await withoutCopies(tabId, () => useWorkspace.getState().save(tabId, { password }))
  } catch (err) {
    await platform.showError(String((err as Error)?.message ?? err), 'Couldn’t change the password')
    return false
  } finally {
    changingPassword.delete(tabId)
  }
  if (!saved || password === null || before.password !== undefined) return saved
  // It may be closed by now.
  const { path, title } = useWorkspace.getState().tabs.find((t) => t.id === tabId) ?? before
  if (!path) return true
  // From before it had one.
  await (await import('./previews/store')).forgetPreviews([path]).catch(() => {})
  await offerToDeleteOpen(path, title)
  return true
}

/**
 * Runs a save that gives a tab's file another password while crash recovery makes no copies of it,
 * so that a copy and its op-log always have the same one. If it has another afterwards, what's
 * stored goes, and unsaved edits get a new copy.
 */
async function withoutCopies(tabId: string, save: () => Promise<boolean>): Promise<boolean> {
  const before = passwordOf(tabId)
  leftOut.add(tabId)
  cancel(tabId)
  cancelCompact(tabId)
  try {
    // One under way ends first. It can wait for a server.
    for (const by = Date.now() + 10_000; inFlightTabs.has(tabId); await new Promise((r) => setTimeout(r, 20))) if (Date.now() > by) throw new Error('Writan is still keeping your last changes. Try again in a moment.')
    return await save()
  } finally {
    leftOut.delete(tabId)
    const changed = passwordOf(tabId) !== before
    const { tabs } = useWorkspace.getState()
    // Nor may a picture out of it stay stored without the password.
    if (changed) for (const id of [tabId, ...tabs.flatMap((t) => (t.embeddedIn === tabId ? t.id : []))]) forget(id)
    if (tabs.find((t) => t.id === tabId)?.dirty) {
      if (changed) forceFullSnapshot.add(tabId)
      schedule(tabId, 0)
    }
  }
}

/** The versions of a file that anyone can open. */
async function openVersions(path: string): Promise<string[]> {
  const versions = await platform.listVersions(path).catch(() => [])
  const open: string[] = []
  // One at a time: each is a whole file.
  for (const { id } of versions) {
    const bytes = await platform.readVersion(path, id).catch(() => null)
    if (bytes && !isProtected(bytes)) open.push(id)
  }
  return open
}

/** Says so when a file that just got a password has versions without one, and deletes them if that's wanted. */
async function offerToDeleteOpen(path: string, title: string) {
  // Then its new versions have none either, and they're wanted.
  const removed = () => useWorkspace.getState().tabs.some((t) => t.path === path && !t.deferred && !isLocked(t) && t.password === undefined)
  if (!(await openVersions(path)).length || removed()) return
  const ok = await platform.confirmDialog(`“${title}” now has a password, but the versions Writan kept from before don’t. Anyone who uses this computer can open them.`, {
    title: 'Delete the versions without a password?',
    okLabel: 'Delete them',
    cancelLabel: 'Keep them',
    danger: true,
  })
  if (!ok) return
  let left = 0
  // Asked for again: the last save's copy may have been written meanwhile.
  for (const id of await openVersions(path)) {
    if (removed()) return
    await platform.deleteVersion(path, id).catch(() => left++)
  }
  if (left) await platform.showError(`${left === 1 ? 'One version' : `${left} versions`} of “${title}” without a password couldn’t be deleted. Version history still has ${left === 1 ? 'it' : 'them'}.`)
}

// ── Edits crash recovery keeps beside the document, each on its own

/** Before an edit that's encrypted, so that one that isn't is never taken for one. */
const SEALED = 'sealed:'
const SALT = 16
const NONCE = 12
const TIMES = 600_000

async function keyFrom(password: string, salt: Uint8Array): Promise<CryptoKey> {
  const from = await crypto.subtle.importKey('raw', new TextEncoder().encode(password), 'PBKDF2', false, ['deriveKey'])
  return crypto.subtle.deriveKey({ name: 'PBKDF2', hash: 'SHA-256', salt: salt as Uint8Array<ArrayBuffer>, iterations: TIMES }, from, { name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt'])
}

/** Each protected tab's key, since making one takes a while. */
const keys = new Map<string, { password: string; salt: Uint8Array; key: Promise<CryptoKey> }>()
useWorkspace.subscribe((s, before) => {
  if (keys.size && s.tabs !== before.tabs) for (const id of keys.keys()) if (!s.tabs.some((t) => t.id === id)) keys.delete(id)
})

/** An edit as it may be stored of a tab with a password. */
export async function sealNote(tabId: string, password: string, note: string): Promise<string> {
  if (!note) return note
  let made = keys.get(tabId)
  if (made?.password !== password) {
    const salt = crypto.getRandomValues(new Uint8Array(SALT))
    made = { password, salt, key: keyFrom(password, salt) }
    // It may have closed by now, and then nothing would take the key out again.
    if (useWorkspace.getState().tabs.some((t) => t.id === tabId)) keys.set(tabId, made)
  }
  const iv = crypto.getRandomValues(new Uint8Array(NONCE))
  const sealed = new Uint8Array(await crypto.subtle.encrypt({ name: 'AES-GCM', iv }, await made.key, new TextEncoder().encode(note)))
  const all = new Uint8Array(SALT + NONCE + sealed.length)
  all.set(made.salt)
  all.set(iv, SALT)
  all.set(sealed, SALT + NONCE)
  return SEALED + bytesToBase64(all)
}

/** Reads edits `sealNote` made with a password. */
function notes(password: string) {
  const bySalt = new Map<string, Promise<CryptoKey>>()
  return async (note: string): Promise<string> => {
    if (!note.startsWith(SEALED)) return note
    const all = base64ToBytes(note.slice(SEALED.length))
    const salt = all.slice(0, SALT)
    const id = salt.join()
    if (!bySalt.has(id)) bySalt.set(id, keyFrom(password, salt))
    const opened = await crypto.subtle.decrypt({ name: 'AES-GCM', iv: all.slice(SALT, SALT + NONCE) }, await bySalt.get(id)!, all.slice(SALT + NONCE)).catch(() => {
      throw new Error('Your unsaved edits to this file are damaged.')
    })
    return new TextDecoder().decode(opened)
  }
}
