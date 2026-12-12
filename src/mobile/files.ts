import { Capacitor } from '@capacitor/core'
import { Directory, Filesystem } from '@capacitor/filesystem'
import { Share } from '@capacitor/share'
import { kindFromPath } from '../lib/kinds'
import { basename, download } from '../lib/platform'

// Keep paths relative to the app's Documents directory. Its absolute path changes on iOS updates.
const directory = Directory.Documents
const prefix = 'local:/'
function fileName(name: string) {
  if (!name.trim() || /[\\/:\x00-\x1f]/.test(name) || name.startsWith('.')) throw Error('Choose a valid file name.')
  return name
}
function local(path: string) {
  if (!path.startsWith(prefix)) throw Error('Choose a file from Writan.')
  return { directory, path: fileName(path.slice(prefix.length)) }
}
function encode(bytes: Uint8Array) {
  const chunks = []
  for (let i = 0; i < bytes.length; i += 32768) chunks.push(String.fromCharCode(...bytes.subarray(i, i + 32768)))
  return btoa(chunks.join(''))
}
async function decode(data: string | Blob) {
  if (typeof data !== 'string') return new Uint8Array(await data.arrayBuffer())
  const raw = atob(data)
  const bytes = new Uint8Array(raw.length)
  for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i)
  return bytes
}
export async function read(path: string) {
  return decode((await Filesystem.readFile(local(path))).data)
}
export async function write(path: string, bytes: Uint8Array) {
  await Filesystem.writeFile({ ...local(path), data: encode(bytes) })
}
export async function exists(path: string) {
  return Filesystem.stat(local(path)).then(
    () => true,
    () => false,
  )
}
export async function list() {
  if (!Capacitor.isNativePlatform()) await Filesystem.mkdir({ directory, path: '', recursive: true }).catch(() => {})
  const { files } = await Filesystem.readdir({ directory, path: '' })
  return files
    .filter((f) => f.type === 'file' && !f.name.startsWith('.') && kindFromPath(f.name))
    .map((f) => ({
      path: prefix + f.name,
      kind: kindFromPath(f.name)!,
      openedAt: f.mtime,
    }))
    .sort((a, b) => b.openedAt - a.openedAt)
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
export async function receive(url: string) {
  const parsed = new URL(url)
  if (parsed.protocol !== 'file:' || parsed.host) return
  const name = fileName(decodeURIComponent(basename(parsed.pathname)))
  // Without opening in place iOS delivers a copy into this app's Inbox.
  const source = { directory, path: 'Inbox/' + name }
  const { uri } = await Filesystem.getUri(source)
  if (decodeURIComponent(new URL(uri).pathname) !== decodeURIComponent(parsed.pathname)) return
  const copy = await importFile(name, await decode((await Filesystem.readFile(source)).data))
  await Filesystem.deleteFile(source).catch(() => {})
  return copy
}
export async function send(name: string, bytes: Uint8Array) {
  if (!Capacitor.isNativePlatform()) return download(name, bytes)
  const folder = { directory: Directory.Cache, path: 'share-' + crypto.randomUUID() }
  const { uri } = await Filesystem.writeFile({ ...folder, path: folder.path + '/' + fileName(name), data: encode(bytes), recursive: true })
  try {
    await Share.share({ files: [uri] })
  } catch (error) {
    if (!(error instanceof Error && error.message === 'Share canceled')) throw error
  } finally {
    await Filesystem.rmdir({ ...folder, recursive: true }).catch(() => {})
  }
}
