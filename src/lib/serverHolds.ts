// The versions servers hold for unsaved edits. The app keeps the edits only, so a server has to
// keep the version they were made on until they're saved or discarded.
//
// Each hold has a row here from before the server is asked until the server let it go. So one that
// couldn't be placed or released (the server was away, the app crashed) is, later.

import { isServerPath, onMachine } from './remote'
import { holdVersion, isGone, releaseVersion } from './unsaved'

const DB_NAME = 'writan-recovery-holds'
const STORE = 'holds'

interface HoldRow {
  key: string
  path: string
  sha256: string
  placed: boolean
}

let opening: Promise<IDBDatabase> | null = null
function db(): Promise<IDBDatabase> {
  opening ??= new Promise((resolve, reject) => {
    const req = indexedDB.open(DB_NAME, 1)
    req.onupgradeneeded = () => req.result.createObjectStore(STORE, { keyPath: 'key' })
    req.onsuccess = () => resolve(req.result)
    req.onerror = () => {
      opening = null
      reject(req.error)
    }
  })
  return opening
}

async function rows<T>(mode: IDBTransactionMode, use: (store: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  const tx = (await db()).transaction(STORE, mode, mode === 'readwrite' ? { durability: 'strict' } : undefined)
  const req = use(tx.objectStore(STORE))
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve(req.result)
    tx.onerror = tx.onabort = () => reject(tx.error)
  })
}

const keyOf = (path: string, sha256: string) => `${sha256} ${path}`
const partsOf = (key: string) => ({ sha256: key.slice(0, 64), path: key.slice(65) })

/** Who needs each version: tabs, and stored edits no tab has. */
const wanted = new Map<string, Set<string>>()
/** What the server answered: it holds the version, or no longer has it. */
const answered = new Map<string, 'held' | 'gone'>()
/**
 * Whether it's known what the last run left behind. Until then nothing is released: a server can
 * be online before the stored edits are read, and a version they need would look like one nobody does.
 */
let started = false
/** One request at a time for each version, so a release can't overtake the hold before it. */
const turns = new Map<string, Promise<unknown>>()

function inTurn<T>(key: string, job: () => Promise<T>): Promise<T> {
  const run = (turns.get(key) ?? Promise.resolve()).then(job)
  const done = run.catch(() => {}).then(() => {
    if (turns.get(key) === done) turns.delete(key)
  })
  turns.set(key, done)
  return run
}

function place(key: string): Promise<'held' | 'gone' | 'later'> {
  return inTurn(key, async () => {
    const known = answered.get(key)
    if (known) return known
    if (!wanted.has(key)) return 'later'
    const { path, sha256 } = partsOf(key)
    try {
      await rows('readwrite', (s) => s.put({ key, path, sha256, placed: false } satisfies HoldRow))
      const held = await holdVersion(path, sha256)
      if (held) await rows('readwrite', (s) => s.put({ key, path, sha256, placed: true } satisfies HoldRow))
      else await rows('readwrite', (s) => s.delete(key))
      answered.set(key, held ? 'held' : 'gone')
      return held ? 'held' : 'gone'
    } catch (err) {
      if (!isGone(err)) return 'later'
      answered.set(key, 'gone')
      return 'gone'
    }
  })
}

function release(key: string): Promise<void> {
  return inTurn(key, async () => {
    if (wanted.has(key) || !started) return
    const { path, sha256 } = partsOf(key)
    answered.delete(key)
    try {
      await releaseVersion(path, sha256)
      await rows('readwrite', (s) => s.delete(key))
    } catch {
      // Its row stays, and it's released when the server is back.
    }
  })
}

/** Has the server keep a version for `owner`. `later`: it can't be reached now, and is asked again once it can. */
export function wantHold(owner: string, path: string, sha256: string): Promise<'held' | 'gone' | 'later'> {
  const key = keyOf(path, sha256)
  const owners = wanted.get(key) ?? new Set()
  owners.add(owner)
  wanted.set(key, owners)
  return place(key)
}

export const holdGone = (path: string, sha256: string) => answered.get(keyOf(path, sha256)) === 'gone'

/** `owner` no longer needs any version, or only this one. */
export function dropHolds(owner: string, except?: { path: string; sha256: string }) {
  const keep = except && keyOf(except.path, except.sha256)
  for (const [key, owners] of wanted) {
    if (key === keep || !owners.delete(owner) || owners.size) continue
    wanted.delete(key)
    void release(key)
  }
}

export function moveHolds(from: string, to: string) {
  for (const owners of wanted.values()) if (owners.delete(from)) owners.add(to)
}

/** At launch: `edits` are what the last run left behind, and holds nothing needs any more go. */
export async function startHolds(edits: { id: string; path: string | null; base: string | null }[]): Promise<void> {
  for (const { id, path, base } of edits) {
    if (!path || !base || !isServerPath(path)) continue
    const key = keyOf(path, base)
    wanted.set(key, (wanted.get(key) ?? new Set()).add(id))
  }
  started = true
  for (const row of await rows<HoldRow[]>('readonly', (s) => s.getAll())) if (row.placed) answered.set(row.key, 'held')
  await syncHolds()
}

/** Places and releases what couldn't be before, on one server or on all. */
export async function syncHolds(server?: string): Promise<void> {
  if (!started) return
  const here = (path: string) => !server || onMachine(path, server)
  const known = await rows<HoldRow[]>('readonly', (s) => s.getAll())
  await Promise.all([
    ...[...wanted.keys()].filter((key) => !answered.has(key) && here(partsOf(key).path)).map(place),
    ...known.filter((row) => !wanted.has(row.key) && here(row.path)).map((row) => release(row.key)),
  ])
}
