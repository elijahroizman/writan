// Home's file previews: one small picture per recent file, in the webview's IndexedDB so they
// last across launches. Each is keyed by path and stamped with what it shows (the digest of the
// file it was drawn from), so a file changed since is drawn again the next time it's open.
// Entries go when their file leaves Recent (state/workspace.ts calls `forgetPreviews`).
// Loaded lazily, by Home once it shows a recent file and by the capture code.

import { isServerPath } from '../remote'

export interface Picture {
  /** Digest of the saved file the picture shows. */
  stamp: string
  type: string
  bytes: ArrayBuffer
  width: number
  height: number
  /** When it was drawn: Home uses it to tell a new picture from the one it has. */
  at: number
}

/** A file's picture in its real colors, and the one drawn on a dark page (`dark`). Either can be missing. */
export type Preview = { path: string; dark?: Picture & { /** The dark page's colors. */ colors: string } } & (Picture | { stamp?: undefined })

const DB_NAME = 'writan-previews'
const STORE = 'previews'

let opening: Promise<IDBDatabase> | null = null
function db(): Promise<IDBDatabase> {
  opening ??= new Promise<IDBDatabase>((resolve, reject) => {
    const req = indexedDB.open(DB_NAME, 1)
    req.onupgradeneeded = () => req.result.createObjectStore(STORE, { keyPath: 'path' })
    req.onsuccess = () => resolve(req.result)
    req.onerror = () => reject(req.error)
  }).catch((err) => {
    opening = null
    throw err
  })
  return opening
}

function run<T>(mode: IDBTransactionMode, use: (store: IDBObjectStore) => T): Promise<T> {
  return db().then(
    (d) =>
      new Promise<T>((resolve, reject) => {
        const tx = d.transaction(STORE, mode)
        const out = use(tx.objectStore(STORE))
        tx.oncomplete = () => resolve(out)
        tx.onerror = tx.onabort = () => reject(tx.error)
      }),
  )
}

const listeners = new Set<() => void>()
/** Hear when a preview is added, replaced or removed. */
export function onPreviews(fn: () => void): () => void {
  listeners.add(fn)
  return () => void listeners.delete(fn)
}
const changed = () => listeners.forEach((fn) => fn())

/** The previews stored for `paths`, by path. Missing ones are left out. */
export async function getPreviews(paths: string[]): Promise<Map<string, Preview>> {
  const out = new Map<string, Preview>()
  if (!paths.length) return out
  await run('readonly', (s) => {
    for (const path of paths) {
      const req = s.get(path)
      req.onsuccess = () => (req.result?.stamp || req.result?.dark) && out.set(path, req.result as Preview)
    }
  })
  return out
}

/** Whether the stored preview shows the file as stamped, in the colors of a dark page or (null) its real ones. */
export async function hasPreview(path: string, stamp: string, colors: string | null): Promise<boolean> {
  const p = (await getPreviews([path])).get(path)
  return colors === null ? p?.stamp === stamp : p?.dark?.stamp === stamp && p.dark.colors === colors
}

export async function putPreview(path: string, picture: Picture, colors: string | null, keep: string[]): Promise<void> {
  // This is on disk, and a server's file has to stay there.
  if (isServerPath(path)) return
  const wanted = new Set(keep)
  await run('readwrite', (s) => {
    const had = s.get(path)
    had.onsuccess = () => {
      const was = had.result as Preview | undefined
      // The one in the other colors stays while it shows the same file.
      if (colors !== null) s.put({ ...(was?.stamp === picture.stamp ? was : {}), path, dark: { ...picture, colors } })
      else s.put({ ...picture, path, ...(was?.dark?.stamp === picture.stamp ? { dark: was.dark } : {}) })
    }
    // Anything else that isn't a recent file any more goes too, so the store never outgrows Recent.
    const keys = s.getAllKeys()
    keys.onsuccess = () => {
      for (const key of keys.result) if (!wanted.has(key as string) && key !== path) s.delete(key)
    }
  })
  changed()
}

/** The file at `from` is at `to` now, and looks the same. */
export async function movePreview(from: string, to: string): Promise<void> {
  await run('readwrite', (s) => {
    const had = s.get(from)
    had.onsuccess = () => {
      if (!had.result) return
      s.put({ ...(had.result as Preview), path: to })
      s.delete(from)
    }
  })
  changed()
}

/** Removes the previews of files that left Recent; `null` removes all of them. */
export async function forgetPreviews(paths: string[] | null): Promise<void> {
  await run('readwrite', (s) => {
    if (paths === null) s.clear()
    else for (const path of paths) s.delete(path)
  })
  changed()
}
