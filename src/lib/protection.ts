// Office files protected with a password. A tab's `bytes` are such a file until its password is
// typed (components/LockedTab.tsx), and the document in it from then on. Its `password` stays with
// the tab, and everything written from it to a disk is protected with it: the file, its version
// history, and what crash recovery keeps (lib/recovery.ts). Nothing else of it may be stored, so it
// has no preview on Home, and it can't be shared, since a session keeps its document in a log.

import { isProtected } from './officeTypes'
import * as platform from './platform'
import { base64ToBytes, bytesToBase64 } from './base64'
import { useWorkspace } from '../state/workspace'

/** What Excel protects a workbook with when it only suggests opening it read-only. Excel doesn't ask for it either. */
const EXCELS_OWN = 'VelvetSweatshop'

const crypt = () => import('../engine/crypt/client')

/** A document as it may be stored: protected, if it has a password and isn't already. */
export async function atRest(bytes: Uint8Array, password: string | undefined): Promise<Uint8Array> {
  return password === undefined || isProtected(bytes) ? bytes : (await crypt()).protectDocument(bytes, password)
}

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
    keys.set(tabId, (made = { password, salt, key: keyFrom(password, salt) }))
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
