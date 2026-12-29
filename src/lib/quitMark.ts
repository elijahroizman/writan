// Which session the last quit closed. The webview writes localStorage a moment later, and Writan can
// be gone by then (one quit in 28 on a busy Mac), which leaves the session looking like a crash's.
// An IndexedDB write that has finished is kept.

const STORE = 'quit'

async function store<T>(mode: IDBTransactionMode, use: (store: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  const db = await new Promise<IDBDatabase>((resolve, reject) => {
    const req = indexedDB.open('writan-quit', 1)
    req.onupgradeneeded = () => req.result.createObjectStore(STORE)
    req.onsuccess = () => resolve(req.result)
    req.onerror = () => reject(req.error)
  })
  try {
    return await new Promise<T>((resolve, reject) => {
      const tx = db.transaction(STORE, mode, mode === 'readwrite' ? { durability: 'strict' } : undefined)
      const req = use(tx.objectStore(STORE))
      tx.oncomplete = () => resolve(req.result)
      tx.onabort = () => reject(tx.error)
    })
  } finally {
    db.close()
  }
}

/** `null` when quitting failed. */
export const markQuit = (session: string | null) => store('readwrite', (s) => s.put(session, 'session'))
export const lastQuit = () => store<string | null | undefined>('readonly', (s) => s.get('session'))
