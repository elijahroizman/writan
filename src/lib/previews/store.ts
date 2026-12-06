// Home's file previews: one small picture per recent file, in the webview's IndexedDB so they
// last across launches. Each is keyed by path and stamped with what it shows (the digest of the
// file it was drawn from), so a file changed since is drawn again the next time it's open.
// Entries go when their file leaves Recent (state/workspace.ts calls `forgetPreviews`).
// Loaded lazily, by Home once it shows a recent file and by the capture code.

export interface Preview {
  path: string
  /** Digest of the file the picture shows; empty when it shows unsaved changes. */
  stamp: string
  type: string
  bytes: ArrayBuffer
  width: number
  height: number
  /** When it was drawn: Home uses it to tell a new picture from the one it has. */
  at: number
}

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
      req.onsuccess = () => req.result && out.set(path, req.result as Preview)
    }
  })
  return out
}

/** Just the stamp, without the picture: whether a preview still shows the file. */
export async function previewStamp(path: string): Promise<string | undefined> {
  return (await getPreviews([path])).get(path)?.stamp
}

export async function putPreview(p: Preview, keep: string[]): Promise<void> {
  const wanted = new Set(keep)
  await run('readwrite', (s) => {
    s.put(p)
    // Anything else that isn't a recent file any more goes too, so the store never outgrows Recent.
    const keys = s.getAllKeys()
    keys.onsuccess = () => {
      for (const key of keys.result) if (!wanted.has(key as string) && key !== p.path) s.delete(key)
    }
  })
  changed()
}

/** The file was saved without changes since its preview: it shows the file as it is now. */
export async function restampPreview(path: string, stamp: string): Promise<void> {
  await run('readwrite', (s) => {
    const req = s.get(path)
    req.onsuccess = () => {
      const p = req.result as Preview | undefined
      if (p && p.stamp !== stamp) s.put({ ...p, stamp })
    }
  })
}

/** Removes the previews of files that left Recent; `null` removes all of them. */
export async function forgetPreviews(paths: string[] | null): Promise<void> {
  await run('readwrite', (s) => {
    if (paths === null) s.clear()
    else for (const path of paths) s.delete(path)
  })
  changed()
}
