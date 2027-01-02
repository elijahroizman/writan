// Crash recovery: a moment after each edit, unsaved changes go into the webview's IndexedDB so a
// crash or a reload of the window doesn't lose them. Office documents (Word, Slides, Sheets) and
// PDFs keep a base snapshot in `writan-recovery` and append tiny op-log deltas to
// `writan-recovery-wal` without re-serializing multi-MB archives or PDFs on every edit; other
// editors write full snapshots. A per-base `walGen` token makes compaction and adoption crash-safe
// across both DBs.
//
// A file on a server (lib/servers.ts) is never copied here, so its row in `docs` has no snapshot.
// It names the version the edits were made on (`base`), which the server holds for us, and has the
// edits as a delta on it (`unsaved_diff`), the editor's op-log, or a delta and the op-log since.
// When a delta can't be made, the row stays as it was, and it's tried again.
//
// A save that lands while newer edits exist gives the file a new version, and the row has to move
// to it. In this order, so a crash at any point leaves edits next to the version they were made on:
//   1. The save lands. The row is still the old version and every edit since, which is complete.
//   2. The server holds the new version. Without that the row stays where it is.
//   3. One write puts the row on the new version, with a delta made on it and a new `walGen`,
//      which leaves the old op-log behind.
//   4. The old op-log is deleted, and then the old version's hold released. A crash before that
//      leaves a hold nothing needs, which the next launch releases (lib/serverHolds.ts).
// What's stored of a server's file is encrypted, since the database can keep deleted rows in its files
// (lib/serverKeys.ts). The row names its key, a new one for each version the row is on. The key is on
// the disk before step 3, and deleted in step 4, between the op-log and the hold. When a save clears
// the row, the row goes first, then its key, then the hold. A key no row names is deleted at launch.
// A row that's still on the old version after a crash opens as edits on that one, and saving it
// asks what to do about the newer version, as for any file that changed.
//
// What a crash left stays stored until its editor has it back, which can take until its password is typed.
// Till then neither the tab's bytes nor its editor has all of it, so no copy is made of them
// (`onlyStored`), and it can't be saved either (`notBack` in state/workspace.ts).
//
// Of a file with a password, everything stored is protected with it too (lib/protection.ts): the
// snapshot is a protected file, and each op is encrypted on its own. The password itself is never
// stored, so the tab asks for it before the edits are put back.

import { whenReady } from './analytics/documents'
import { digest } from './digest'
import { isProtected } from './officeTypes'
import * as platform from './platform'
import { convertedFrom } from './oldFormats'
import type { DocTab, RecoveredDoc } from '../state/workspace'
import { autosaveHooks, collabHooks, diskDigest, getEditor, notBack, recoveryHooks, saveNear, useWorkspace } from '../state/workspace'
import { useServersOn } from '../state/servers'
import { isServerPath } from './remote'
import { keepKeys } from './unsaved'

/** Copy this long after the last edit... */
const DELAY = 1000
/** ...and keep typing, at least this often. */
export const MAX_WAIT = 10_000
/** Compact a tab's WAL back into a base snapshot while idle after this many ops or bytes. */
export const COMPACT_OP_LIMIT = 64
export const COMPACT_BYTE_LIMIT = 512 * 1024

/** Document kinds whose editors support op-log WAL deltas. */
const WAL_KINDS = new Set<RecoveredDoc['kind']>(['docx', 'pptx', 'xlsx', 'pdf'])

/**
 * What only files on servers need, and what hardly ever happens (lib/serverEdits.ts), loaded with the first server or file from
 * one. Calls run in the order they're made, since they all wait for the same promise.
 */
let serverCode: Promise<typeof import('./serverEdits')> | null = null
const forServers = () => (serverCode ??= clearing.then(() => import('./serverEdits')))
/** Deletes the keys the last run left behind when that code isn't loaded. It waits for this, so that no key it makes is deleted. */
let clearing: Promise<void> = Promise.resolve()
/** Until it's loaded, nothing is held for anyone. */
export const dropHolds = (owner: string) => void serverCode?.then((m) => m.dropHolds(owner))

export const dropKeys = async (...rows: { key: string }[]) => (await forServers()).dropKeys(rows)

/** Tells it what the last run left behind: now if some of that is on a server, or else once there's a server. */
function startHolds(edits: RecoveredDoc[]) {
  const start = () => void forServers().then((m) => m.startEdits(edits)).catch((err) => console.warn('Crash recovery:', err))
  if (edits.some((d) => d.server) || useServersOn.getState().on || serverCode) return start()
  // One that couldn't be deleted before may be left, though there's no server any more.
  if (platform.isTauri) clearing = keepKeys([]).catch((err) => console.warn('Crash recovery:', err))
  const stop = useServersOn.subscribe(({ on }) => {
    if (!on) return
    stop()
    start()
  })
}

const DB_NAME = 'writan-recovery'
const STORE = 'docs'
const WAL_DB_NAME = 'writan-recovery-wal'
const WAL_STORE = 'ops'

export interface WalEntry {
  docId: string
  seq: number
  gen?: string
  /** Encrypted for a file on a server. */
  op: string | Uint8Array
}

interface WalState {
  gen: string
  seq: number
  count: number
  bytes: number
}

interface StoredMeta {
  path: string | null
  title: string
  base: string | null
  index: number
  session: string | undefined
}

/** The session a tab's document is shared in, when its file has everything the copy made now has. */
const sessionWithAll = (tabId: string) => {
  const session = collabHooks.session(tabId)
  return session?.all ? session.id : undefined
}

let genSeq = 0
export function newWalGen(): string {
  return `${Date.now().toString(36)}-${(++genSeq).toString(36)}-${Math.random().toString(36).slice(2, 8)}`
}

let opening: Promise<IDBDatabase> | null = null
function db(): Promise<IDBDatabase> {
  opening ??= new Promise((resolve, reject) => {
    const req = indexedDB.open(DB_NAME, 1)
    req.onupgradeneeded = () => req.result.createObjectStore(STORE, { keyPath: 'id' })
    req.onsuccess = () => resolve(req.result)
    req.onerror = () => {
      opening = null
      reject(req.error)
    }
  })
  return opening
}

let openingWal: Promise<IDBDatabase> | null = null
function walDb(): Promise<IDBDatabase> {
  openingWal ??= new Promise((resolve, reject) => {
    const req = indexedDB.open(WAL_DB_NAME, 1)
    req.onupgradeneeded = () => {
      const store = req.result.createObjectStore(WAL_STORE, { keyPath: ['docId', 'seq'] })
      store.createIndex('byDoc', 'docId', { unique: false })
    }
    req.onsuccess = () => resolve(req.result)
    req.onerror = () => {
      openingWal = null
      reject(req.error)
    }
  })
  return openingWal
}

export async function withStore<T>(mode: IDBTransactionMode, use: (store: IDBObjectStore) => IDBRequest<T> | void, durability: IDBTransactionDurability = 'relaxed'): Promise<T | undefined> {
  return within((await db()).transaction(STORE, mode, mode === 'readwrite' ? { durability } : undefined), STORE, use)
}

export async function withWal<T>(mode: IDBTransactionMode, use: (store: IDBObjectStore) => IDBRequest<T> | void, durability: IDBTransactionDurability = 'relaxed'): Promise<T | undefined> {
  return within((await walDb()).transaction(WAL_STORE, mode, mode === 'readwrite' ? { durability } : undefined), WAL_STORE, use)
}

function within<T>(tx: IDBTransaction, name: string, use: (store: IDBObjectStore) => IDBRequest<T> | void): Promise<T | undefined> {
  return new Promise((resolve, reject) => {
    tx.onerror = tx.onabort = () => reject(tx.error)
    try {
      const req = use(tx.objectStore(name))
      tx.oncomplete = () => resolve(req ? req.result : undefined)
    } catch (err) {
      reject(err)
      // All or nothing: a row it had deleted would be gone without the one that takes its place.
      tx.abort()
    }
  })
}

export function walRangeFor(docId: string): IDBKeyRange {
  return IDBKeyRange.bound([docId, 0], [docId, Number.MAX_SAFE_INTEGER])
}

/** Store operations run one at a time, in the order they were asked for. */
let queue: Promise<unknown> = Promise.resolve()

/** Fire-and-forget enqueue (logs and absorbs errors). */
export function enqueue(op: () => Promise<unknown>): Promise<void> {
  const next = queue.then(op).catch((err) => console.warn('Crash recovery:', err))
  queue = next
  return next.then(() => {})
}

/** Strict enqueue: rejects to the caller on failure while keeping subsequent queued ops unblocked. */
export function enqueueStrict<T>(op: () => Promise<T>): Promise<T> {
  const run = queue.then(op)
  queue = run.catch((err) => console.warn('Crash recovery:', err))
  return run
}

/** Tabs this run has copied into the store. Entries of other runs are only touched by recover(). */
export const stored = new Set<string>()
/** Tabs with a valid base snapshot in `docs` that can append op-log deltas into `ops`. */
export const walState = new Map<string, WalState>()
/** Metadata last stored in `docs` for a tab, so Save As / renames update metadata without re-zipping. */
export const storedMeta = new Map<string, StoredMeta>()
/** What each tab's last copy was of (editor revision, file, title, disk digest). */
export const revisions = new Map<string, string>()
/** `asRecovered`: copy the tab's recovered bytes instead of asking its editor (when still intact). */
export const timers = new Map<string, { timer: number; since: number; asRecovered: boolean }>()
/** Idle compaction handles per tab. */
export const compactTimers = new Map<string, number>()
/** Per-tab checkpoint lock so overlapping disk reads or compactions never race on the same tab. */
export const inFlightTabs = new Set<string>()
export const rescheduleAfterFlight = new Map<string, boolean>()
/** Tabs whose WAL stream failed or aborted and must recover via a full snapshot (never disk-base). */
export const forceFullSnapshot = new Set<string>()
/** Maps a newly adopted tabId back to its oldId if adoption failed mid-way, so oldId stays authoritative until replaced or forgotten. */
export const unadoptedOldIds = new Map<string, string>()
/** Tabs whose row is edits to a server's file: the file, the version they're on, and the row's key. */
export const onServer = new Map<string, { path: string; base: string; key: string }>()
/**
 * The version of its file each edited tab was at when it got its first edit since it was opened or
 * saved, which is where its op-log starts.
 */
export const opLogStart = new Map<string, Promise<string | null>>()
/** The load (`loadId`) each tab was last edited in: that load's bytes are from before the edits. */
const editedIn = new Map<string, number>()
let started = false
/** `paused` while quitting: the user already chose what happens to every unsaved tab (lib/recoveryQuit.ts). */
export const quitting = { paused: false }
export const stopped = () => !started || quitting.paused

export function cancelCompact(tabId: string) {
  const handle = compactTimers.get(tabId)
  if (handle === undefined) return
  if (typeof cancelIdleCallback === 'function') cancelIdleCallback(handle)
  else window.clearTimeout(handle)
  compactTimers.delete(tabId)
}

export function scheduleCompact(tabId: string) {
  if (stopped() || compactTimers.has(tabId)) return
  const run = () => {
    compactTimers.delete(tabId)
    void compact(tabId)
  }
  const handle =
    typeof requestIdleCallback === 'function'
      ? requestIdleCallback(run, { timeout: 15_000 })
      : window.setTimeout(run, 5000)
  compactTimers.set(tabId, handle)
}

/** Tabs no copy is made of for now (`leaveOut` in recoveryQuit.ts). */
export const leftOut = new Set<string>()

export function schedule(tabId: string, wait = DELAY, asRecovered = false) {
  if (stopped() || leftOut.has(tabId)) return
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  const editor = getEditor(tabId)
  // Op-log deltas are <1 ms regardless of document size; only full-snapshot editors need longer backoff.
  const byteSize = tab?.bytes?.byteLength ?? 0
  const effectiveWait = !editor?.takeRecoveryDelta && byteSize > 2_000_000 ? Math.max(wait, 2500) : wait
  const now = Date.now()
  const pending = timers.get(tabId)
  if (pending) window.clearTimeout(pending.timer)
  const since = pending?.since ?? now
  const timer = window.setTimeout(() => void store(tabId, asRecovered), Math.max(0, Math.min(effectiveWait, since + MAX_WAIT - now)))
  timers.set(tabId, { since, timer, asRecovered })
}

export function cancel(tabId: string) {
  const pending = timers.get(tabId)
  if (pending) window.clearTimeout(pending.timer)
  timers.delete(tabId)
}

/** The document changed. */
function edited(tabId: string) {
  const loadId = useWorkspace.getState().tabs.find((t) => t.id === tabId)?.loadId
  if (loadId !== undefined) editedIn.set(tabId, loadId)
  if (!opLogStart.has(tabId)) {
    const version = diskDigest(tabId)
    opLogStart.set(tabId, version)
    const path = useWorkspace.getState().tabs.find((t) => t.id === tabId)?.path
    if (isServerPath(path)) void forServers().then((m) => m.holdEdited(tabId, path, version))
  }
  schedule(tabId)
}

export function forget(tabId: string) {
  cancel(tabId)
  cancelCompact(tabId)
  rescheduleAfterFlight.delete(tabId)
  forceFullSnapshot.delete(tabId)
  const oldId = unadoptedOldIds.get(tabId)
  unadoptedOldIds.delete(tabId)
  revisions.delete(tabId)
  walState.delete(tabId)
  storedMeta.delete(tabId)
  const row = onServer.get(tabId)
  onServer.delete(tabId)
  opLogStart.delete(tabId)
  editedIn.delete(tabId)
  entries.delete(tabId)
  // If the tab became clean (saved or undone back to disk), reset its journal to match disk.
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  if (tab && !tab.dirty) getEditor(tabId)?.resetRecoveryJournal?.()
  const hadStored = stored.delete(tabId)
  if (!hadStored && !oldId) return dropHolds(tabId)
  // A row that came back after a power cut would miss its key.
  const durability = row && 'strict'
  void enqueue(async () => {
    await withStore('readwrite', (s) => {
      if (hadStored) s.delete(tabId)
      if (oldId && oldId !== tabId) s.delete(oldId)
    }, durability)
    await withWal('readwrite', (s) => {
      if (hadStored) s.delete(walRangeFor(tabId))
      if (oldId && oldId !== tabId) s.delete(walRangeFor(oldId))
    }, durability)
    if (row) await dropKeys(row)
    // The edits are gone from here first. The tab may have been edited again meanwhile.
    if (!onServer.has(tabId) && !opLogStart.has(tabId)) dropHolds(tabId)
  })
}

export async function updateDocMetadata(tabId: string, meta: StoredMeta) {
  await enqueueStrict(() =>
    withStore('readwrite', (s) => {
      const req = s.get(tabId)
      req.onsuccess = () => {
        const existing = req.result as RecoveredDoc | undefined
        if (!existing || (!existing.server && movedToServer(tabId))) return
        s.put({ ...existing, path: meta.path, title: meta.title, base: meta.base, index: meta.index, session: meta.session, savedAt: Date.now() })
      }
    }),
  )
}

/** Whether a tab's file is on a server now. Asked right before a document from here is stored: Save As can have moved it there while the write waited, and then nothing of it may be stored like this. */
const movedToServer = (tabId: string) => isServerPath(useWorkspace.getState().tabs.find((t) => t.id === tabId)?.path)

/** Stops the write it's called in: `retryWhole` then stores the edits the way its file needs, unless Writan is quitting without them. */
function mustBeHere(tabId: string) {
  if (stopped() || movedToServer(tabId)) throw Error('Moved to a server.')
}

/** What was to be stored of a tab wasn't, and its journal was already drained: only the whole document will do. */
function retryWhole(tabId: string) {
  walState.delete(tabId)
  revisions.delete(tabId)
  forceFullSnapshot.add(tabId)
  schedule(tabId, movedToServer(tabId) ? 0 : MAX_WAIT)
}

/**
 * Whether what's stored of a tab has been let go (saved or discarded) since this was called, which
 * something that was being encrypted meanwhile mustn't undo. Forgetting a tab forgets its first edit.
 */
export function watchLetGo(tabId: string): () => boolean {
  const first = opLogStart.get(tabId)
  return () => {
    const now = opLogStart.get(tabId)
    // The first edit after a crash, to edits that came back and weren't saved yet.
    return now !== first && !(!first && useWorkspace.getState().tabs.find((t) => t.id === tabId)?.recovered)
  }
}

/** A tab's password. Asked for with the edits it's for: once the tab closes, it's gone, and they'd be stored without it. */
export const passwordOf = (tabId: string) => useWorkspace.getState().tabs.find((t) => t.id === tabId)?.password
/** An edit as it may be stored. */
export const sealNote = async (tabId: string, password: string | undefined, note: string) => (password === undefined ? note : (await import('./protection')).sealNote(tabId, password, note))
/** A document as it may be stored: protected, if it has a password and isn't already. */
export const sealDocument = async (password: string | undefined, bytes: Uint8Array) => (password === undefined || isProtected(bytes) ? bytes : (await import('../engine/crypt/client')).protectDocument(bytes, password))

type Editor = NonNullable<ReturnType<typeof getEditor>>
/** Whether what's in the document can't be read right now without cutting short what the person is doing. */
const holdsUp = (editor: Editor) => !!editor.busy?.() && !editor.committedBytes
export const committed = (editor: Editor) => editor.committedBytes?.() ?? editor.getBytes()

/**
 * A tab's copy was just written. When the tab was saved or let go meanwhile, the copy is from before
 * that: it goes, and unsaved edits made since get one of their own. Returns whether it stays.
 */
function staysStored(tabId: string, letGo: () => boolean): boolean {
  stored.add(tabId)
  const dirty = !!useWorkspace.getState().tabs.find((t) => t.id === tabId)?.dirty
  if (dirty && !letGo()) return true
  forget(tabId)
  if (dirty) {
    forceFullSnapshot.add(tabId)
    schedule(tabId, 0)
  }
  return false
}

async function writeFullSnapshot(
  tabId: string,
  editor: ReturnType<typeof getEditor>,
  tabBytes: Uint8Array | null,
) {
  await editor?.beforeSnapshot?.()
  const letGo = watchLetGo(tabId)
  const supportsWal = !!editor?.takeRecoveryDelta
  const tabAtStart = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  const password = tabAtStart?.password
  const revAtSnapshot = editor?.getRevision?.()
  // Reset journal right before snapshotting so edits during an async getBytes() are captured in the next delta.
  if (supportsWal) editor.resetRecoveryJournal?.()
  // Until this copy is stored, no delta can go on the one before it: the edits just let go of are in neither.
  if (supportsWal) forceFullSnapshot.add(tabId)
  const session = sessionWithAll(tabId)
  let bytes: Uint8Array | null
  try {
    bytes = editor ? await committed(editor) : tabBytes
    if (bytes) bytes = await sealDocument(password, bytes)
  } catch {
    return schedule(tabId, MAX_WAIT)
  }
  const base = await diskDigest(tabId)
  const { tabs } = useWorkspace.getState()
  const now = tabs.find((t) => t.id === tabId)
  if (!bytes || !now?.dirty || stopped()) return
  const index = tabs.indexOf(now)
  const gen = supportsWal ? newWalGen() : undefined
  const doc: RecoveredDoc = {
    id: tabId,
    kind: now.kind,
    title: now.title,
    path: now.path,
    bytes,
    base,
    importedFrom: convertedFrom(now) ?? undefined,
    index,
    savedAt: Date.now(),
    ...(collabHooks.keeper(tabId) !== null ? { guest: true } : {}),
    session,
    ...(gen ? { walGen: gen } : {}),
  }
  const staleOldId = unadoptedOldIds.get(tabId)
  // It was a server's file until Save As moved it here.
  const row = onServer.get(tabId)
  const durability = row && 'strict'
  try {
    // Write the new base with its fresh `walGen` first; if a crash interrupts before WAL cleanup,
    // `load()` ignores stale WAL entries from earlier generations.
    await enqueueStrict(async () => {
      await withStore('readwrite', (s) => {
        mustBeHere(tabId)
        s.put(doc)
        if (staleOldId && staleOldId !== tabId) s.delete(staleOldId)
      }, durability)
      await withWal('readwrite', (s) => {
        s.delete(walRangeFor(tabId))
        if (staleOldId && staleOldId !== tabId) s.delete(walRangeFor(staleOldId))
      }, durability)
    })
  } catch {
    return retryWhole(tabId)
  }
  if (!staysStored(tabId, letGo) || stopped()) return
  forceFullSnapshot.delete(tabId)
  if (staleOldId) unadoptedOldIds.delete(tabId)
  if (row && onServer.delete(tabId)) void dropKeys(row).then(() => dropHolds(tabId))
  storedMeta.set(tabId, { path: now.path, title: now.title, base, index, session })
  if (gen) walState.set(tabId, { gen, seq: 0, count: 0, bytes: 0 })
  else {
    walState.delete(tabId)
    // Nothing can be kept beside this copy, so the next change makes another.
    revisions.delete(tabId)
  }
  cancelCompact(tabId)
  if (revAtSnapshot !== undefined && tabAtStart) {
    revisions.set(tabId, JSON.stringify([revAtSnapshot, now.path, now.title, base, session]))
  }
}

/**
 * Whether what's stored of a tab is all there is of some of it, which a new copy would then delete: what a
 * crash left that isn't back yet, or the edits of an editor that broke.
 */
function onlyStored(tab: DocTab): boolean {
  // Without these, its bytes would open as if they were all of it.
  if (tab.recoveryOps?.length) return true
  if (!stored.has(tab.id) && !unadoptedOldIds.has(tab.id)) return false
  return notBack(tab) || (!getEditor(tab.id) && editedIn.get(tab.id) === tab.loadId)
}

async function compact(tabId: string) {
  if (stopped()) return
  if (inFlightTabs.has(tabId)) {
    scheduleCompact(tabId)
    return
  }
  const st = walState.get(tabId)
  if (!st || st.count === 0) return
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  const editor = getEditor(tabId)
  if (!tab?.dirty || !editor || onlyStored(tab) || holdsUp(editor)) return
  inFlightTabs.add(tabId)
  try {
    const row = onServer.get(tabId)
    if (row) await (await forServers()).storeServerDelta(tabId, row.path, row.base, editor, null)
    else await writeFullSnapshot(tabId, editor, tab.bytes)
    // What's being typed was beside the old copy.
    await storeEntry(tabId)
  } finally {
    inFlightTabs.delete(tabId)
    const again = rescheduleAfterFlight.get(tabId)
    if (again !== undefined) {
      rescheduleAfterFlight.delete(tabId)
      schedule(tabId, 0, again)
    }
  }
}

async function store(tabId: string, asRecovered = false) {
  timers.delete(tabId)
  if (stopped()) return
  if (inFlightTabs.has(tabId)) {
    rescheduleAfterFlight.set(tabId, (rescheduleAfterFlight.get(tabId) ?? true) && asRecovered)
    return
  }
  inFlightTabs.add(tabId)
  try {
    await storeLocked(tabId, asRecovered)
    await storeEntry(tabId)
    // What was still on its way to the session's file is there in a moment, and then the copy says so.
    if (stored.has(tabId) && collabHooks.session(tabId)?.all === false && !timers.has(tabId)) schedule(tabId)
  } finally {
    inFlightTabs.delete(tabId)
    const again = rescheduleAfterFlight.get(tabId)
    if (again !== undefined) {
      rescheduleAfterFlight.delete(tabId)
      schedule(tabId, 0, again)
    }
  }
}

/** What's stored of each tab's open entry, after the `walGen` of the copy it's beside. */
const entries = new Map<string, string>()

/**
 * Keeps what's still being typed in a cell or form field beside the tab's copy: one small record in slot 0 of the
 * op-log, written over each time, that goes when the copy does. It's never put in the document.
 */
async function storeEntry(tabId: string) {
  const editor = getEditor(tabId)
  const gen = walState.get(tabId)?.gen
  if (!editor?.openEntry || !gen || !stored.has(tabId) || useWorkspace.getState().tabs.find((t) => t.id === tabId)?.recovered === 'part') return
  const entry = editor.openEntry()
  const now = entry ? gen + entry : undefined
  if (entries.get(tabId) === now) return
  const row = onServer.get(tabId)
  const password = passwordOf(tabId)
  try {
    const note = entry && (await sealNote(tabId, password, entry))
    const op = note && row ? await (await forServers()).encrypt(row.key, note) : note
    await enqueueStrict(() =>
      withWal('readwrite', (s) => {
        // Saved, moved or copied anew meanwhile: the next time round is for that.
        if (stopped() || walState.get(tabId)?.gen !== gen || (!row && movedToServer(tabId))) return
        if (op) s.put({ docId: tabId, seq: 0, gen, op } satisfies WalEntry)
        else s.delete([tabId, 0])
      }),
    )
    if (now) entries.set(tabId, now)
    else entries.delete(tabId)
  } catch {
    // Tried again with the next change.
  }
}

async function storeLocked(tabId: string, asRecovered: boolean) {
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  // Of one whose log couldn't all be put back, that log is what stays.
  if (!tab?.dirty || tab.recovered === 'part' || onlyStored(tab)) return
  // An older copy is stored for it too. Only a whole one takes its place, even if there's nothing new to store.
  if (unadoptedOldIds.has(tabId)) {
    forceFullSnapshot.add(tabId)
    revisions.delete(tabId)
  }
  // Only bypass the editor when raw recovered bytes are still intact (not released and no WAL ops on top of them).
  const useRawRecovered = asRecovered && tab.recovered && tab.bytes !== null && !(walState.get(tabId)?.count)
  const editor = useRawRecovered ? undefined : getEditor(tabId)
  if (editor && holdsUp(editor)) return schedule(tabId)
  const onAServer: boolean = isServerPath(tab.path)
  if (onAServer) return (await forServers()).storeServerEdits(tab as DocTab & { path: string }, editor)
  // A picture out of a server's document, or a copy made from its file that isn't a file yet: all
  // of it would be that file's, so it isn't kept.
  if (!tab.path && isServerPath(saveNear(tab))) return
  // Nor is a picture out of a document with a password.
  if (!tab.path && (tab.unkept || (tab.embeddedIn && passwordOf(tab.embeddedIn) !== undefined))) return
  // Save As moved it from a server to here.
  if (onServer.has(tabId)) {
    walState.delete(tabId)
    forceFullSnapshot.add(tabId)
  }
  const rev = editor?.getRevision?.()
  const base = await diskDigest(tabId)
  const session = sessionWithAll(tabId)
  const copyOf = rev === undefined ? null : JSON.stringify([rev, tab.path, tab.title, base, session])
  if (copyOf !== null && stored.has(tabId) && revisions.get(tabId) === copyOf) return

  // Fast path A: base snapshot is already stored — append only the tiny op-log delta to WAL.
  if (editor?.takeRecoveryDelta && walState.has(tabId) && !forceFullSnapshot.has(tabId)) {
    const revAtDrain = editor.getRevision?.()
    const delta = editor.takeRecoveryDelta()
    if (delta !== null) {
      const { tabs } = useWorkspace.getState()
      const now = tabs.find((t) => t.id === tabId)
      if (!now?.dirty || stopped()) return
      const st = walState.get(tabId)!
      const index = tabs.indexOf(now)
      const prevMeta = storedMeta.get(tabId)
      const nextMeta: StoredMeta = { path: now.path, title: now.title, base, index, session }
      const metaChanged =
        !prevMeta ||
        prevMeta.path !== nextMeta.path ||
        prevMeta.title !== nextMeta.title ||
        prevMeta.base !== nextMeta.base ||
        prevMeta.index !== nextMeta.index ||
        prevMeta.session !== nextMeta.session
      try {
        // Before what its session doesn't have goes in, so a crash in between can't leave the two
        // taken for the same.
        if (prevMeta?.session && !session) {
          await updateDocMetadata(tabId, { ...prevMeta, session })
        }
        if (delta.length > 0) {
          const nextSeq = st.seq + 1
          const letGo = watchLetGo(tabId)
          const entry: WalEntry = { docId: tabId, seq: nextSeq, gen: st.gen, op: await sealNote(tabId, now.password, delta) }
          // Saved or reloaded while it was encrypted, and the copy it was for is gone.
          if (letGo()) return
          await enqueueStrict(() =>
            withWal('readwrite', (s) => {
              mustBeHere(tabId)
              s.put(entry)
            }),
          )
          st.seq = nextSeq
          st.count++
          st.bytes += delta.length
        }
        if (metaChanged) {
          await updateDocMetadata(tabId, nextMeta)
          storedMeta.set(tabId, nextMeta)
        }
      } catch {
        // Previously committed WAL ops and the failed delta must never be overwritten by a disk base.
        return retryWhole(tabId)
      }
      if (revAtDrain !== undefined) revisions.set(tabId, JSON.stringify([revAtDrain, now.path, now.title, base, session]))
      if (st.count >= COMPACT_OP_LIMIT || st.bytes >= COMPACT_BYTE_LIMIT) scheduleCompact(tabId)
      return
    }
  }

  // Fast path B: first edit on a clean disk-backed WAL tab — establish the base snapshot from
  // unmodified bytes (reusing `tab.bytes` when still resident and matching `base`, otherwise
  // reading asynchronously from disk) so even Edit 1 never blocks with a multi-MB OOXML zip or
  // PDFium FPDF_SaveAsCopy serialization.
  if (
    editor?.takeRecoveryDelta &&
    !walState.has(tabId) &&
    !forceFullSnapshot.has(tabId) &&
    tab.path &&
    !tab.path.startsWith('browser:') &&
    !tab.recovered &&
    !tab.startsDirty &&
    base &&
    // A save that landed before this first copy: the op-log starts at the version before it.
    ((await opLogStart.get(tabId)) ?? base) === base
  ) {
    try {
      let diskBytes: Uint8Array | null = null
      if (tab.bytes && (await digest(tab.bytes)) === base) {
        diskBytes = tab.bytes
      } else {
        const read = await platform.readFile(tab.path)
        if ((await digest(read)) === base) diskBytes = read
      }
      const { tabs } = useWorkspace.getState()
      const now = tabs.find((t) => t.id === tabId)
      if (!now?.dirty || stopped()) return
      // The file has the password the edits are encrypted with, or neither has one.
      if (diskBytes && isProtected(diskBytes) === (now.password !== undefined) && now.path === tab.path && getEditor(tabId) === editor) {
        // Capture revision synchronously at the exact point the journal is drained so edits made
        // while IndexedDB writes are in flight are never marked as already stored.
        const revAtDrain = editor.getRevision?.()
        const delta = editor.takeRecoveryDelta()
        if (delta !== null) {
          const index = tabs.indexOf(now)
          const gen = newWalGen()
          const hasDelta = delta.length > 0
          const doc: RecoveredDoc = {
            id: tabId,
            kind: now.kind,
            title: now.title,
            path: now.path,
            bytes: diskBytes,
            base,
            importedFrom: convertedFrom(now) ?? undefined,
            index,
            savedAt: Date.now(),
            walGen: gen,
            session,
          }
          const letGo = watchLetGo(tabId)
          try {
            const op = await sealNote(tabId, now.password, delta)
            if (letGo()) return
            // Write the WAL entry first (scoped to `gen`), then commit the `docs` base referencing `gen`.
            await enqueueStrict(async () => {
              await withWal('readwrite', (s) => {
                mustBeHere(tabId)
                s.delete(walRangeFor(tabId))
                if (hasDelta) s.put({ docId: tabId, seq: 1, gen, op } satisfies WalEntry)
              })
              await withStore('readwrite', (s) => {
                mustBeHere(tabId)
                s.put(doc)
              })
            })
          } catch {
            return retryWhole(tabId)
          }
          if (!staysStored(tabId, letGo) || stopped()) return
          storedMeta.set(tabId, { path: now.path, title: now.title, base, index, session })
          walState.set(tabId, { gen, seq: hasDelta ? 1 : 0, count: hasDelta ? 1 : 0, bytes: delta.length })
          if (revAtDrain !== undefined) revisions.set(tabId, JSON.stringify([revAtDrain, now.path, now.title, base, session]))
          return
        }
      }
    } catch {
      // Fall through to full snapshot if disk read or digest fails.
    }
  }

  await writeFullSnapshot(tabId, editor, tab.bytes)
}

/** What load() returned, by tab id, for adopt() to re-key. */
const loaded = new Map<string, RecoveredDoc>()

/** Documents a previous run left unsaved, oldest tab position first, with matching WAL ops attached. */
async function load(): Promise<RecoveredDoc[]> {
  try {
    const all = (await withStore<RecoveredDoc[]>('readonly', (s) => s.getAll() as IDBRequest<RecoveredDoc[]>)) ?? []
    // What it needs on a server stays, also for one that can't be opened now.
    startHolds(all.filter((d) => d?.server))
    let docs = all
    if (!docs.length) return []
    const opsByDoc = new Map<string, WalEntry[]>()
    try {
      const allOps = (await withWal<WalEntry[]>('readonly', (s) => s.getAll() as IDBRequest<WalEntry[]>)) ?? []
      for (const entry of allOps) {
        if (!entry || typeof entry.docId !== 'string' || typeof entry.seq !== 'number' || !entry.op) continue
        let list = opsByDoc.get(entry.docId)
        if (!list) {
          list = []
          opsByDoc.set(entry.docId, list)
        }
        list.push(entry)
      }
    } catch (err) {
      console.warn('Crash recovery WAL:', err)
      // Opened without its op-log, a document would lose those edits, here and in what's stored. Its rows stay as they are.
      const unread = docs.filter((d) => d?.walGen)
      docs = docs.filter((d) => !d?.walGen)
      if (unread.length) void forServers().then((m) => m.sayUnread(unread))
    }
    const valid = docs
      .filter((d) => d && typeof d.id === 'string' && (d.server ? !!d.path && !!d.base : d.bytes instanceof Uint8Array))
      .sort((a, b) => a.index - b.index)
      .map((d) => {
        const entries = opsByDoc.get(d.id)?.filter((e) => (d.walGen ? e.gen === d.walGen : !e.gen))
        if (!entries?.length) return d
        entries.sort((a, b) => a.seq - b.seq)
        const entry = entries[0].seq === 0 ? entries.shift()!.op : undefined
        return { ...d, ops: entries.map((e) => e.op), entry }
      })
    for (const doc of valid) loaded.set(doc.id, doc)
    return valid
  } catch (err) {
    console.warn('Crash recovery:', err)
    return []
  }
}

/** The ids of everything in the store, whether `load` could read it or not. */
async function ids(): Promise<string[] | null> {
  try {
    return ((await withStore('readonly', (s) => s.getAllKeys())) ?? []).map(String)
  } catch {
    return null
  }
}

/**
 * recover() reopened these documents in new tabs: move each copy (and its WAL ops) to its new tab
 * id as stored. Writes the new WAL rows before moving `docs` and deletes old WAL rows last so an
 * interrupted adoption never leaves a base snapshot without its WAL ops.
 */
function adopt(pairs: [string, string][]) {
  const { tabs } = useWorkspace.getState()
  const moves = pairs.flatMap(([oldId, tabId]) => {
    const doc = loaded.get(oldId)
    loaded.delete(oldId)
    if (!doc) return []
    const tab = tabs.find((t) => t.id === tabId)
    const index = tab ? tabs.indexOf(tab) : doc.index
    // Its title says it's a copy by now.
    const { ops, entry, guest: _guest, session: _session, ...baseDoc } = doc
    const gen = baseDoc.walGen ?? (WAL_KINDS.has(doc.kind) ? newWalGen() : undefined)
    const nextDoc: RecoveredDoc = {
      ...baseDoc,
      id: tabId,
      path: tab ? tab.path : doc.path,
      title: tab?.title ?? doc.title,
      index,
      ...(gen ? { walGen: gen } : {}),
    }
    inFlightTabs.add(tabId)
    if (doc.server) void forServers().then((m) => m.moveHolds(oldId, tabId))
    // Not known to be what's there: what the editor says next is written.
    if (entry) entries.set(tabId, '')
    return [{ oldId, doc: nextDoc, gen, ops: ops ?? [], entry }]
  })
  if (!moves.length) return
  const durability = moves.some(({ doc }) => doc.server) ? 'strict' : 'relaxed'
  void (async () => {
    try {
      await enqueueStrict(async () => {
        // 1. Copy WAL ops under each new tabId first (oldId's docs and ops remain untouched).
        await withWal('readwrite', (s) => {
          for (const { doc, gen, ops, entry } of moves) {
            if (!ops.length && !entry) continue
            s.delete(walRangeFor(doc.id))
            if (entry) s.put({ docId: doc.id, seq: 0, gen, op: entry } satisfies WalEntry)
            for (let i = 0; i < ops.length; i++) {
              s.put({ docId: doc.id, seq: i + 1, gen, op: ops[i] } satisfies WalEntry)
            }
          }
        }, durability)
        // 2. Atomically move `docs` rows from oldId to newId.
        await withStore('readwrite', (s) => {
          for (const { oldId, doc } of moves) {
            if (oldId !== doc.id) s.delete(oldId)
            s.put(doc)
          }
        }, durability)
      })
      // Publish new tab WAL state only after the `docs` move has durably committed.
      const liveIds = new Set(useWorkspace.getState().tabs.filter((t) => t.dirty).map((t) => t.id))
      for (const { doc, gen, ops } of moves) {
        if (!liveIds.has(doc.id)) continue
        if (doc.server) onServer.set(doc.id, doc as RecoveredDoc & { path: string; base: string; key: string })
        stored.add(doc.id)
        storedMeta.set(doc.id, { path: doc.path, title: doc.title, base: doc.base, index: doc.index, session: undefined })
        if (gen) {
          walState.set(doc.id, {
            gen,
            seq: ops.length,
            count: ops.length,
            bytes: ops.reduce((sum, op) => sum + op.length, 0),
          })
        }
      }
      // 3. Clean up oldId WAL rows now that newId is committed.
      await enqueue(() =>
        withWal('readwrite', (s) => {
          for (const { oldId, doc } of moves) {
            if (oldId !== doc.id) s.delete(walRangeFor(oldId))
          }
        }),
      )
    } catch {
      // Keep oldId authoritative on disk until a full snapshot under doc.id replaces it or doc.id is discarded.
      for (const { oldId, doc } of moves) {
        if (oldId !== doc.id) unadoptedOldIds.set(doc.id, oldId)
        if (doc.server) onServer.set(doc.id, doc as RecoveredDoc & { path: string; base: string; key: string })
        forceFullSnapshot.add(doc.id)
      }
    } finally {
      for (const { doc } of moves) {
        inFlightTabs.delete(doc.id)
        const again = rescheduleAfterFlight.get(doc.id)
        if (again !== undefined) {
          rescheduleAfterFlight.delete(doc.id)
          schedule(doc.id, 0, again)
        }
      }
    }
  })()
}

/**
 * A document `load` gave, whose edits are in its session's file too: its stored copy goes. With `tabId`, what
 * was being typed is only in there, so it goes once that tab has a copy of its own.
 */
function drop(id: string, tabId?: string) {
  loaded.delete(id)
  if (tabId) {
    unadoptedOldIds.set(tabId, id)
    return schedule(tabId)
  }
  void enqueue(async () => {
    await withStore('readwrite', (s) => s.delete(id))
    await withWal('readwrite', (s) => s.delete(walRangeFor(id)))
  })
}

/** Leaves a tab's stored edits where they are, for the next launch, whatever becomes of the tab. */
export function keep(tabId: string) {
  cancel(tabId)
  cancelCompact(tabId)
  // With them the id they're still under, if they couldn't be moved to this tab's: `forget` would delete those.
  for (const map of [walState, storedMeta, revisions, onServer, opLogStart, editedIn, unadoptedOldIds]) map.delete(tabId)
  for (const set of [stored, forceFullSnapshot]) set.delete(tabId)
}

/** Wire crash recovery into the workspace. Returns a function that stops it. */
export function startRecovery(): () => void {
  started = true
  recoveryHooks.edited = edited
  recoveryHooks.unchanged = (tabId) => schedule(tabId, DELAY, true)
  recoveryHooks.shared = (tabId) => {
    if (stored.has(tabId)) schedule(tabId, 0)
  }
  recoveryHooks.load = load
  recoveryHooks.ids = ids
  recoveryHooks.adopt = adopt
  recoveryHooks.keep = keep
  recoveryHooks.drop = drop
  // Its editor has what a crash left unsaved: that can be saved now.
  whenReady((tabId) => {
    const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
    if (tab?.recovered && tab.dirty) autosaveHooks.edited(tabId)
  })
  recoveryHooks.online = (server) => void forServers().then((m) => m.online(server))
  const stopTabs = useWorkspace.subscribe((now, before) => {
    if (now.tabs === before.tabs) return
    const byId = new Map(now.tabs.map((t) => [t.id, t]))
    if (now.tabs.concat(before.tabs).some((t) => isServerPath(t.path))) void forServers().then((m) => m.tabsChanged(now.tabs, before.tabs))
    for (const id of new Set([...stored, ...timers.keys(), ...walState.keys(), ...unadoptedOldIds.keys(), ...opLogStart.keys()])) {
      const tab = byId.get(id)
      if (!tab?.dirty) forget(id)
    }
    for (const old of before.tabs) {
      const tab = byId.get(old.id)
      // Saved by hand, and typed in meanwhile: from here on it's kept and autosaved like any other.
      if (old.recovered === 'part' && tab?.dirty && tab.recovered !== 'part') {
        forceFullSnapshot.add(tab.id)
        schedule(tab.id)
        autosaveHooks.edited(tab.id)
      }
      // A Save As that left changes unsaved moved the document: keep the copy's name and place current.
      if (tab?.dirty && stored.has(tab.id) && (tab.path !== old.path || tab.title !== old.title)) schedule(tab.id)
    }
  })
  return () => {
    stopTabs()
    started = false
    for (const id of [...timers.keys()]) cancel(id)
    for (const id of [...compactTimers.keys()]) cancelCompact(id)
    rescheduleAfterFlight.clear()
    forceFullSnapshot.clear()
    unadoptedOldIds.clear()
    recoveryHooks.edited = () => {}
    recoveryHooks.unchanged = () => {}
    recoveryHooks.shared = () => {}
    recoveryHooks.load = async () => []
    recoveryHooks.ids = async () => null
    recoveryHooks.adopt = () => {}
    recoveryHooks.keep = () => {}
    recoveryHooks.drop = () => {}
    recoveryHooks.online = () => {}
  }
}

/** Copies the changes still waiting for their timer now, before the window reloads. Here since
 * what's loaded already is there also when the app's files have just changed (lib/frontend.ts). */
export async function flushRecovery(): Promise<void> {
  // A copy already under way schedules another when it ends, so go round until nothing waits, for
  // a few seconds at most: the app reloads a page that takes longer.
  const by = Date.now() + 4000
  while ((timers.size || inFlightTabs.size) && Date.now() < by) {
    const pending = [...timers.entries()]
    for (const [, { timer }] of pending) window.clearTimeout(timer)
    await Promise.all(pending.map(([id, { asRecovered }]) => store(id, asRecovered)))
    // A busy editor puts its copy off: give it a moment, and the page its input, before trying again.
    if (timers.size || inFlightTabs.size) await new Promise((resolve) => setTimeout(resolve, 50))
  }
  // Writes and deletions already queued.
  await queue
}
