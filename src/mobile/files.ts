import { native, request } from './device'
import { kindFromPath } from '../lib/kinds'
import { basename, download } from '../lib/platform'

// Keep paths relative to the app's Documents directory. Its absolute path changes on iOS updates.
const prefix = 'local:/'
function fileName(name: string) {
  if (!name.trim() || /[\\/:\x00-\x1f]/.test(name) || name.startsWith('.')) throw Error('Choose a valid file name.')
  return name
}
function local(path: string) {
  if (!path.startsWith(prefix)) throw Error('Choose a file from Writan.')
  return fileName(path.slice(prefix.length))
}
export function encode(bytes: Uint8Array) {
  const view = bytes as Uint8Array & { toBase64?: () => string }
  if (view.toBase64) return view.toBase64()
  const chunks = []
  for (let i = 0; i < bytes.length; i += 32768) chunks.push(String.fromCharCode(...bytes.subarray(i, i + 32768)))
  return btoa(chunks.join(''))
}
// The browser harness runs the production editors without a native Files provider.
type LocalFile = { name: string; bytes: Uint8Array; date: number }
function browserFile<T>(operation: (store: IDBObjectStore) => IDBRequest<T>, mode: IDBTransactionMode = 'readonly') {
  return new Promise<T>((resolve, reject) => {
    const db = indexedDB.open('writan-mobile-files', 1)
    db.onupgradeneeded = () => db.result.createObjectStore('files', { keyPath: 'name' })
    db.onerror = () => reject(db.error)
    db.onsuccess = () => {
      const tx = db.result.transaction('files', mode)
      db.result.close()
      const req = operation(tx.objectStore('files'))
      tx.oncomplete = () => resolve(req.result)
      tx.onabort = () => reject(tx.error)
    }
  })
}
export async function read(path: string) {
  const name = local(path)
  if (native) {
    const route = '/document/' + encodeURIComponent(name)
    const response = await fetch(route, { cache: 'no-store' })
    if (!response.ok) throw Error('Couldn’t read ' + name)
    return new Uint8Array(await response.arrayBuffer())
  }
  const file = await browserFile<LocalFile | undefined>((s) => s.get(name))
  if (!file) throw Error('File not found.')
  return file.bytes
}
// Bound each WKScriptMessage, including the base64 expansion. Commit only the final chunk.
async function transfer(event: 'write' | 'share', name: string, bytes: Uint8Array, expectedSha256?: string) {
  const transfer = crypto.randomUUID()
  const size = 768 * 1024
  let offset = 0
  for (;;) {
    const data = encode(bytes.subarray(offset, offset + size))
    offset += size
    const last = offset >= bytes.length
    const result = await request<string | undefined>(event, { name, data, transfer, last, ...(expectedSha256 && last ? { expectedSha256 } : {}) })
    if (last) return result
  }
}

export async function write(path: string, bytes: Uint8Array, expectedSha256?: string): Promise<string | undefined> {
  const name = local(path)
  if (native) return transfer('write', name, bytes, expectedSha256)
  await browserFile((s) => s.put({ name, bytes, date: Date.now() }), 'readwrite')
}
export async function exists(path: string) {
  const name = local(path)
  if (native) return (await request<string>('exists', { name })) === 'yes'
  return !!(await browserFile((s) => s.count(name)))
}
export async function list() {
  const paths = native ? await request<string[]>('list') : (await browserFile((s) => s.getAllKeys())).map((key) => prefix + String(key))
  return paths.flatMap((path) => {
    const kind = kindFromPath(path)
    return kind ? [{ path, kind, openedAt: 0 }] : []
  })
}
export async function available(name: string) {
  fileName(name)
  const taken = new Set((await list()).map((f) => f.path.toLowerCase()))
  let path = prefix + name
  for (let n = 2; taken.has(path.toLowerCase()); n++) path = prefix + name.replace(/(\.[^.]+)?$/, ' ' + n + '$1')
  return path
}
// Imports are always copies. Serialize multi-file imports, including equal names from two providers.
export async function importFile(name: string, bytes: Uint8Array) {
  if (!kindFromPath(name)) throw Error('Unsupported file type.')
  const path = await available(name)
  await write(path, bytes)
  return { name: basename(path), path, bytes }
}
export async function send(name: string, bytes: Uint8Array) {
  if (!native) return download(name, bytes)
  await transfer('share', fileName(name), bytes)
}
