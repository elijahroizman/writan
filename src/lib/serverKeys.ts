// Encrypts what's stored of the unsaved edits to a server's file. The database can keep deleted rows
// in its files for long, so it's deleting the key that makes them unreadable. A key is made for each
// row, and a new one when the row moves to a new version of its file. It's on the disk before
// anything that needs it is stored, and deleted after that is. The order is in lib/recovery.ts.

import { showMessage } from './platform'
import { deleteKey, keepKeys, newKey, readKey } from './unsaved'

/** AES-GCM's nonce, random for each thing encrypted and stored before it. */
const NONCE = 12

const keys = new Map<string, Promise<CryptoKey>>()
/** Keys made since the page loaded, which the clearing at launch leaves alone. */
const made = new Set<string>()
/** One command at a time, so that clearing never meets a key it doesn't know of. */
let queue: Promise<unknown> = Promise.resolve()
function inTurn<T>(job: () => Promise<T>): Promise<T> {
  const run = queue.then(job)
  queue = run.catch(() => {})
  return run
}

const load = (bytes: Uint8Array) => crypto.subtle.importKey('raw', bytes as Uint8Array<ArrayBuffer>, 'AES-GCM', false, ['encrypt', 'decrypt'])

/** The person is told once that edits can't be kept, not at each try. */
let told = false

/** Makes a key and returns its id. Rejects if it can't be written: then nothing may be stored. */
export async function makeKey(title: string): Promise<string> {
  try {
    return await inTurn(async () => {
      const { id, bytes } = await newKey()
      made.add(id)
      keys.set(id, load(bytes))
      return id
    })
  } catch (err) {
    if (!told) {
      told = true
      const why = String((err as Error)?.message ?? err)
      void showMessage(`Writan couldn’t write the key that protects them (${why}). Until the server has your changes, a crash loses them.`, `Your unsaved changes to “${title}” can’t be kept on this computer`, true)
    }
    throw err
  }
}

const keyOf = (id: string): Promise<CryptoKey> => {
  let key = keys.get(id)
  if (!key) {
    key = readKey(id).then(load)
    keys.set(id, key)
    // It may be readable the next time.
    key.catch(() => keys.get(id) === key && keys.delete(id))
  }
  return key
}

export async function encrypt(id: string, plain: Uint8Array | string): Promise<Uint8Array> {
  const bytes = typeof plain === 'string' ? new TextEncoder().encode(plain) : plain
  const iv = crypto.getRandomValues(new Uint8Array(NONCE))
  const sealed = await crypto.subtle.encrypt({ name: 'AES-GCM', iv }, await keyOf(id), bytes as Uint8Array<ArrayBuffer>)
  const out = new Uint8Array(NONCE + sealed.byteLength)
  out.set(iv)
  out.set(new Uint8Array(sealed), NONCE)
  return out
}

/** Rejects when the key is gone, or what's stored was damaged: never with something else than was encrypted. */
export async function decrypt(id: string | undefined, sealed: Uint8Array): Promise<Uint8Array> {
  if (!id) throw new Error('Your unsaved edits name no key.')
  const key = await keyOf(id)
  try {
    return new Uint8Array(await crypto.subtle.decrypt({ name: 'AES-GCM', iv: sealed.slice(0, NONCE) }, key, sealed.slice(NONCE)))
  } catch {
    throw new Error('Your unsaved edits are damaged, or their key is.')
  }
}

/** Keys to delete: a folder that can't be written now may be later. */
const unneeded = new Set<string>()

/** Deletes a key once nothing stored needs it, with any that couldn't be deleted before. The rest go at the next launch. */
export function dropKey(id: string): Promise<void> {
  keys.delete(id)
  unneeded.add(id)
  return inTurn(async () => {
    for (const each of unneeded) {
      await deleteKey(each).then(
        () => (unneeded.delete(each), made.delete(each)),
        (err) => console.warn('Crash recovery:', err),
      )
    }
  })
}

/** At launch, once it's known which keys the stored rows name: deletes the others. */
export const clearKeys = (named: string[]) => inTurn(() => keepKeys([...named, ...made]))
