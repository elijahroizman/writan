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
// A row that's still on the old version after a crash opens as edits on that one, and saving it
// asks what to do about the newer version, as for any file that changed.

import * as platform from './platform'
import type { DocTab, RecoveredDoc } from '../state/workspace'
import { diskDigest, getEditor, recoveryHooks, saveNear, useWorkspace } from '../state/workspace'
import { dropHolds, holdGone, moveHolds, startHolds, syncHolds, wantHold } from './serverHolds'
import { isServerPath, onMachine } from './remote'
import { forgetUnsaved, unsavedDiff } from './unsaved'

/** Copy this long after the last edit... */
const DELAY = 1000
/** ...and keep typing, at least this often. */
const MAX_WAIT = 10_000
/** Compact a tab's WAL back into a base snapshot while idle after this many ops or bytes. */
const COMPACT_OP_LIMIT = 64
const COMPACT_BYTE_LIMIT = 512 * 1024
/**
 * For a server's file, only after this many times that: its op-log says just what was edited, and
 * a delta can have some of the text around it.
 */
const SERVER_COMPACT = 16

/** Document kinds whose editors support op-log WAL deltas. */
const WAL_KINDS = new Set<RecoveredDoc['kind']>(['docx', 'pptx', 'xlsx', 'pdf'])

const DB_NAME = 'writan-recovery'
const STORE = 'docs'
const WAL_DB_NAME = 'writan-recovery-wal'
const WAL_STORE = 'ops'

interface WalEntry {
  docId: string
  seq: number
  gen?: string
  op: string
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
}

let genSeq = 0
function newWalGen(): string {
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

async function withStore<T>(mode: IDBTransactionMode, use: (store: IDBObjectStore) => IDBRequest<T> | void, durability: IDBTransactionDurability = 'relaxed'): Promise<T | undefined> {
  const tx = (await db()).transaction(STORE, mode, mode === 'readwrite' ? { durability } : undefined)
  const req = use(tx.objectStore(STORE))
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve(req ? req.result : undefined)
    tx.onerror = tx.onabort = () => reject(tx.error)
  })
}

async function withWal<T>(mode: IDBTransactionMode, use: (store: IDBObjectStore) => IDBRequest<T> | void, durability: IDBTransactionDurability = 'relaxed'): Promise<T | undefined> {
  const tx = (await walDb()).transaction(WAL_STORE, mode, mode === 'readwrite' ? { durability } : undefined)
  const req = use(tx.objectStore(WAL_STORE))
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve(req ? req.result : undefined)
    tx.onerror = tx.onabort = () => reject(tx.error)
  })
}

function walRangeFor(docId: string): IDBKeyRange {
  return IDBKeyRange.bound([docId, 0], [docId, Number.MAX_SAFE_INTEGER])
}

async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const input = bytes.buffer instanceof ArrayBuffer ? (bytes as Uint8Array<ArrayBuffer>) : new Uint8Array(bytes)
  const buf = await crypto.subtle.digest('SHA-256', input)
  return Array.from(new Uint8Array(buf), (b) => b.toString(16).padStart(2, '0')).join('')
}

/** Store operations run one at a time, in the order they were asked for. */
let queue: Promise<unknown> = Promise.resolve()

/** Fire-and-forget enqueue (logs and absorbs errors). */
function enqueue(op: () => Promise<unknown>): Promise<void> {
  const next = queue.then(op).catch((err) => console.warn('Crash recovery:', err))
  queue = next
  return next.then(() => {})
}

/** Strict enqueue: rejects to the caller on failure while keeping subsequent queued ops unblocked. */
function enqueueStrict<T>(op: () => Promise<T>): Promise<T> {
  const run = queue.then(op)
  queue = run.catch((err) => console.warn('Crash recovery:', err))
  return run
}

/** Tabs this run has copied into the store. Entries of other runs are only touched by recover(). */
const stored = new Set<string>()
/** Tabs with a valid base snapshot in `docs` that can append op-log deltas into `ops`. */
const walState = new Map<string, WalState>()
/** Metadata last stored in `docs` for a tab, so Save As / renames update metadata without re-zipping. */
const storedMeta = new Map<string, StoredMeta>()
/** What each tab's last copy was of (editor revision, file, title, disk digest). */
const revisions = new Map<string, string>()
/** `asRecovered`: copy the tab's recovered bytes instead of asking its editor (when still intact). */
const timers = new Map<string, { timer: number; since: number; asRecovered: boolean }>()
/** Idle compaction handles per tab. */
const compactTimers = new Map<string, number>()
/** Per-tab checkpoint lock so overlapping disk reads or compactions never race on the same tab. */
const inFlightTabs = new Set<string>()
const rescheduleAfterFlight = new Map<string, boolean>()
/** Tabs whose WAL stream failed or aborted and must recover via a full snapshot (never disk-base). */
const forceFullSnapshot = new Set<string>()
/** Maps a newly adopted tabId back to its oldId if adoption failed mid-way, so oldId stays authoritative until replaced or forgotten. */
const unadoptedOldIds = new Map<string, string>()
/** Tabs whose row is edits to a server's file: the file, and the version they're on. */
const onServer = new Map<string, { path: string; base: string }>()
/**
 * The version of its file each edited tab was at when it got its first edit since it was opened or
 * saved, which is where its op-log starts.
 */
const opLogStart = new Map<string, Promise<string | null>>()
let started = false
/** Set while quitting: the user already chose what happens to every unsaved tab. */
let paused = false
const stopped = () => !started || paused

function cancelCompact(tabId: string) {
  const handle = compactTimers.get(tabId)
  if (handle === undefined) return
  if (typeof cancelIdleCallback === 'function') cancelIdleCallback(handle)
  else window.clearTimeout(handle)
  compactTimers.delete(tabId)
}

function scheduleCompact(tabId: string) {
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

function schedule(tabId: string, wait = DELAY, asRecovered = false) {
  if (stopped()) return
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

function cancel(tabId: string) {
  const pending = timers.get(tabId)
  if (pending) window.clearTimeout(pending.timer)
  timers.delete(tabId)
}

/** Who needs the version an open file was read at. */
const opener = (tabId: string) => `open ${tabId}`

/**
 * An open file's version is held from when it's read or saved, not only from the first edit: that
 * edit may be made with the server away, and the file may change there before it's back.
 */
function holdOpened(tab: DocTab) {
  const { id, path } = tab
  void diskDigest(id).then((sha256) => {
    if (!sha256 || !useWorkspace.getState().tabs.some((t) => t.id === id && t.path === path)) return
    void wantHold(opener(id), path!, sha256)
    dropHolds(opener(id), { path: path!, sha256 })
  })
}

/** The document changed. */
function edited(tabId: string) {
  if (!opLogStart.has(tabId)) {
    const version = diskDigest(tabId)
    opLogStart.set(tabId, version)
    const path = useWorkspace.getState().tabs.find((t) => t.id === tabId)?.path
    // The server holds that version before anything is stored, or soon after.
    if (isServerPath(path)) void version.then((base) => base && opLogStart.get(tabId) === version && !onServer.has(tabId) && void wantHold(tabId, path!, base))
  }
  schedule(tabId)
}

function forget(tabId: string) {
  cancel(tabId)
  cancelCompact(tabId)
  rescheduleAfterFlight.delete(tabId)
  forceFullSnapshot.delete(tabId)
  const oldId = unadoptedOldIds.get(tabId)
  unadoptedOldIds.delete(tabId)
  revisions.delete(tabId)
  walState.delete(tabId)
  storedMeta.delete(tabId)
  onServer.delete(tabId)
  opLogStart.delete(tabId)
  // If the tab became clean (saved or undone back to disk), reset its journal to match disk.
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  if (tab && !tab.dirty) getEditor(tabId)?.resetRecoveryJournal?.()
  const hadStored = stored.delete(tabId)
  if (!hadStored && !oldId) return dropHolds(tabId)
  void enqueue(async () => {
    await withStore('readwrite', (s) => {
      if (hadStored) s.delete(tabId)
      if (oldId && oldId !== tabId) s.delete(oldId)
    })
    await withWal('readwrite', (s) => {
      if (hadStored) s.delete(walRangeFor(tabId))
      if (oldId && oldId !== tabId) s.delete(walRangeFor(oldId))
    })
    // The edits are gone from here first. The tab may have been edited again meanwhile.
    if (!onServer.has(tabId) && !opLogStart.has(tabId)) dropHolds(tabId)
  })
}

async function updateDocMetadata(tabId: string, meta: StoredMeta) {
  await enqueueStrict(() =>
    withStore('readwrite', (s) => {
      const req = s.get(tabId)
      req.onsuccess = () => {
        const existing = req.result as RecoveredDoc | undefined
        if (!existing) return
        s.put({ ...existing, path: meta.path, title: meta.title, base: meta.base, index: meta.index, savedAt: Date.now() })
      }
    }),
  )
}

async function writeFullSnapshot(
  tabId: string,
  editor: ReturnType<typeof getEditor>,
  tabBytes: Uint8Array | null,
) {
  const supportsWal = !!editor?.takeRecoveryDelta
  const tabAtStart = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  const revAtSnapshot = editor?.getRevision?.()
  // Reset journal right before snapshotting so edits during an async getBytes() are captured in the next delta.
  if (supportsWal) editor.resetRecoveryJournal?.()
  let bytes: Uint8Array | null
  try {
    bytes = editor ? await editor.getBytes() : tabBytes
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
    index,
    savedAt: Date.now(),
    ...(gen ? { walGen: gen } : {}),
  }
  const staleOldId = unadoptedOldIds.get(tabId)
  try {
    // Write the new base with its fresh `walGen` first; if a crash interrupts before WAL cleanup,
    // `load()` ignores stale WAL entries from earlier generations.
    await enqueueStrict(async () => {
      await withStore('readwrite', (s) => {
        s.put(doc)
        if (staleOldId && staleOldId !== tabId) s.delete(staleOldId)
      })
      await withWal('readwrite', (s) => {
        s.delete(walRangeFor(tabId))
        if (staleOldId && staleOldId !== tabId) s.delete(walRangeFor(staleOldId))
      })
    })
  } catch {
    walState.delete(tabId)
    revisions.delete(tabId)
    forceFullSnapshot.add(tabId)
    schedule(tabId, MAX_WAIT)
    return
  }
  if (!useWorkspace.getState().tabs.find((t) => t.id === tabId)?.dirty || stopped()) return
  stored.add(tabId)
  forceFullSnapshot.delete(tabId)
  if (staleOldId) unadoptedOldIds.delete(tabId)
  // It was a server's file until Save As moved it here.
  if (onServer.delete(tabId)) dropHolds(tabId)
  storedMeta.set(tabId, { path: now.path, title: now.title, base, index })
  if (gen) walState.set(tabId, { gen, seq: 0, count: 0, bytes: 0 })
  else walState.delete(tabId)
  cancelCompact(tabId)
  if (revAtSnapshot !== undefined && tabAtStart) {
    revisions.set(tabId, JSON.stringify([revAtSnapshot, now.path, now.title, base]))
  }
}

const RETRY_DIFF = MAX_WAIT

/** Appends a drained op-log delta to a server file's row, which stays on the version it's on. */
async function appendServerOps(tabId: string, op: string) {
  const st = walState.get(tabId)
  if (!st || !op) return
  const entry: WalEntry = { docId: tabId, seq: st.seq + 1, gen: st.gen, op }
  await enqueueStrict(() => withWal('readwrite', (s) => s.put(entry), 'strict'))
  st.seq++
  st.count++
  st.bytes += op.length
}

/**
 * Puts a tab's edits to a server's file in one row on version `base`: `op` when they're all in the
 * op-log, or else as a delta. Whatever was stored before stays until this replaces it.
 */
async function storeServerRow(tabId: string, path: string, base: string, content: { op: string } | { delta: Uint8Array }, supportsWal: boolean): Promise<boolean> {
  const { tabs } = useWorkspace.getState()
  const now = tabs.find((t) => t.id === tabId)
  if (!now?.dirty || now.path !== path || stopped()) return false
  const index = tabs.indexOf(now)
  const gen = supportsWal ? newWalGen() : undefined
  const op = 'op' in content ? content.op : ''
  const doc: RecoveredDoc = {
    id: tabId,
    kind: now.kind,
    title: now.title,
    path,
    server: true,
    bytes: null,
    base,
    index,
    savedAt: Date.now(),
    ...('delta' in content ? { delta: content.delta } : {}),
    ...(gen ? { walGen: gen } : {}),
  }
  const oldId = unadoptedOldIds.get(tabId)
  await enqueueStrict(async () => {
    // Another generation's ops do nothing, so the new one's can go in before the row that names it.
    if (op) await withWal('readwrite', (s) => s.put({ docId: tabId, seq: 1, gen, op } satisfies WalEntry), 'strict')
    await withStore('readwrite', (s) => {
      s.put(doc)
      if (oldId && oldId !== tabId) s.delete(oldId)
    }, 'strict')
    await withWal('readwrite', (s) => {
      s.delete(op ? IDBKeyRange.bound([tabId, 2], [tabId, Number.MAX_SAFE_INTEGER]) : walRangeFor(tabId))
      if (oldId && oldId !== tabId) s.delete(walRangeFor(oldId))
    }, 'strict')
  })
  stored.add(tabId)
  if (!useWorkspace.getState().tabs.find((t) => t.id === tabId)?.dirty) {
    // Saved or closed while this was being written.
    if (!stopped()) forget(tabId)
    return false
  }
  forceFullSnapshot.delete(tabId)
  unadoptedOldIds.delete(tabId)
  onServer.set(tabId, { path, base })
  storedMeta.set(tabId, { path, title: now.title, base, index })
  if (gen) walState.set(tabId, { gen, seq: op ? 1 : 0, count: op ? 1 : 0, bytes: op.length })
  else walState.delete(tabId)
  cancelCompact(tabId)
  void wantHold(tabId, path, base)
  dropHolds(tabId, { path, sha256: base })
  return true
}

/** Stores a tab's edits to a server's file as a delta on version `base`. */
async function storeServerDelta(tabId: string, path: string, base: string, editor: ReturnType<typeof getEditor>, raw: Uint8Array | null) {
  // What the op-log has is drained rather than dropped, so it can still go to the row there is.
  const row = onServer.get(tabId)
  const canAppend = walState.has(tabId) && row?.path === path && !forceFullSnapshot.has(tabId)
  const revision = editor?.getRevision?.()
  const op = editor?.takeRecoveryDelta?.() ?? null
  if (op === null) editor?.resetRecoveryJournal?.()
  try {
    const bytes = editor ? await editor.getBytes() : raw
    if (!bytes) return
    const delta = await unsavedDiff(path, base, bytes)
    const title = useWorkspace.getState().tabs.find((t) => t.id === tabId)?.title
    if (!(await storeServerRow(tabId, path, base, { delta }, !!editor?.takeRecoveryDelta))) return
    if (revision !== undefined) revisions.set(tabId, JSON.stringify([revision, path, title, base]))
  } catch (err) {
    console.warn('Crash recovery:', err)
    revisions.delete(tabId)
    try {
      if (!canAppend || op === null) throw err
      await appendServerOps(tabId, op)
    } catch {
      // The op-log has a gap now, so only a delta of the whole document will do.
      forceFullSnapshot.add(tabId)
    }
    if (useWorkspace.getState().tabs.find((t) => t.id === tabId)?.dirty) schedule(tabId, RETRY_DIFF)
  }
}

/** `storeLocked` for a file on a server, of which nothing but the edits may be stored. */
async function storeServerEdits(tab: DocTab & { path: string }, editor: ReturnType<typeof getEditor>) {
  const { id: tabId, path } = tab
  const current = await diskDigest(tabId)
  // Still waiting for the server, with what's stored as it should be.
  if (!current || tab.waiting) return
  const row = onServer.get(tabId)
  let base = current
  if (row?.path === path && row.base !== current) {
    // A save landed. Until the server holds that version, the edits stay with the one it does hold.
    if ((await wantHold(tabId, path, current)) !== 'held' && !holdGone(path, row.base)) base = row.base
  } else void wantHold(tabId, path, current)
  const revision = editor?.getRevision?.()
  const copyOf = revision === undefined ? null : JSON.stringify([revision, path, tab.title, base])
  if (copyOf !== null && stored.has(tabId) && row && revisions.get(tabId) === copyOf) return

  if (editor?.takeRecoveryDelta && !forceFullSnapshot.has(tabId)) {
    const append = walState.has(tabId) && row?.path === path && row.base === base
    // A first edit, with the op-log starting at the version the server has.
    const first = !row && !walState.has(tabId) && !tab.recovered && !tab.startsDirty && (await opLogStart.get(tabId)) === base
    if (append || first) {
      const revision = editor.getRevision?.()
      const op = editor.takeRecoveryDelta()
      if (op !== null) {
        try {
          if (first) {
            if (!(await storeServerRow(tabId, path, base, { op }, true))) return
          } else {
            await appendServerOps(tabId, op)
            const { tabs } = useWorkspace.getState()
            const index = tabs.findIndex((t) => t.id === tabId)
            const before = storedMeta.get(tabId)
            if (index !== -1 && (before?.title !== tabs[index].title || before.index !== index)) {
              const meta = { path, title: tabs[index].title, base, index }
              await updateDocMetadata(tabId, meta)
              storedMeta.set(tabId, meta)
            }
          }
          if (revision !== undefined) revisions.set(tabId, JSON.stringify([revision, path, tab.title, base]))
          const st = walState.get(tabId)
          if (st && (st.count >= COMPACT_OP_LIMIT * SERVER_COMPACT || st.bytes >= COMPACT_BYTE_LIMIT * SERVER_COMPACT)) scheduleCompact(tabId)
        } catch {
          revisions.delete(tabId)
          forceFullSnapshot.add(tabId)
          schedule(tabId, MAX_WAIT)
        }
        return
      }
    }
  }
  await storeServerDelta(tabId, path, base, editor, tab.bytes)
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
  if (!tab?.dirty || !editor || editor.busy?.()) return
  inFlightTabs.add(tabId)
  try {
    const row = onServer.get(tabId)
    if (row) await storeServerDelta(tabId, row.path, row.base, editor, null)
    else await writeFullSnapshot(tabId, editor, tab.bytes)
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
  } finally {
    inFlightTabs.delete(tabId)
    const again = rescheduleAfterFlight.get(tabId)
    if (again !== undefined) {
      rescheduleAfterFlight.delete(tabId)
      schedule(tabId, 0, again)
    }
  }
}

async function storeLocked(tabId: string, asRecovered: boolean) {
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  if (!tab?.dirty) return
  // Only bypass the editor when raw recovered bytes are still intact (not released and no WAL ops on top of them).
  const useRawRecovered = asRecovered && tab.recovered && tab.bytes !== null && !tab.recoveryOps?.length && !(walState.get(tabId)?.count)
  const editor = useRawRecovered ? undefined : getEditor(tabId)
  // Recovered changes not yet replayed into an editor: the tab's bytes alone would drop them.
  if (!editor && tab.recoveryOps?.length) return
  // Reading the bytes would cut short what the user is typing (a cell, a PDF form field).
  if (editor?.busy?.()) return schedule(tabId)
  const onAServer: boolean = isServerPath(tab.path)
  if (onAServer) return storeServerEdits(tab as DocTab & { path: string }, editor)
  // A picture out of a server's document, or a copy made from its file that isn't a file yet: all
  // of it would be that file's, so it isn't kept.
  if (!tab.path && isServerPath(saveNear(tab))) return
  // Save As moved it from a server to here.
  if (onServer.has(tabId)) {
    walState.delete(tabId)
    forceFullSnapshot.add(tabId)
  }
  const rev = editor?.getRevision?.()
  const base = await diskDigest(tabId)
  const copyOf = rev === undefined ? null : JSON.stringify([rev, tab.path, tab.title, base])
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
      const nextMeta: StoredMeta = { path: now.path, title: now.title, base, index }
      const metaChanged =
        !prevMeta ||
        prevMeta.path !== nextMeta.path ||
        prevMeta.title !== nextMeta.title ||
        prevMeta.base !== nextMeta.base ||
        prevMeta.index !== nextMeta.index
      try {
        if (delta.length > 0) {
          const nextSeq = st.seq + 1
          const entry: WalEntry = { docId: tabId, seq: nextSeq, gen: st.gen, op: delta }
          await enqueueStrict(() => withWal('readwrite', (s) => s.put(entry)))
          st.seq = nextSeq
          st.count++
          st.bytes += delta.length
        }
        if (metaChanged) {
          await updateDocMetadata(tabId, nextMeta)
          storedMeta.set(tabId, nextMeta)
        }
      } catch {
        // A failed WAL append already drained the journal: force a full snapshot on retry so
        // previously committed WAL ops and the failed delta are never overwritten by a disk base.
        walState.delete(tabId)
        revisions.delete(tabId)
        forceFullSnapshot.add(tabId)
        schedule(tabId, MAX_WAIT)
        return
      }
      if (revAtDrain !== undefined) revisions.set(tabId, JSON.stringify([revAtDrain, now.path, now.title, base]))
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
      if (tab.bytes && (await sha256Hex(tab.bytes)) === base) {
        diskBytes = tab.bytes
      } else {
        const read = await platform.readFile(tab.path)
        if ((await sha256Hex(read)) === base) diskBytes = read
      }
      const { tabs } = useWorkspace.getState()
      const now = tabs.find((t) => t.id === tabId)
      if (!now?.dirty || stopped()) return
      if (diskBytes && now.path === tab.path && getEditor(tabId) === editor) {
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
            index,
            savedAt: Date.now(),
            walGen: gen,
          }
          try {
            // Write the WAL entry first (scoped to `gen`), then commit the `docs` base referencing `gen`.
            await enqueueStrict(async () => {
              await withWal('readwrite', (s) => {
                s.delete(walRangeFor(tabId))
                if (hasDelta) s.put({ docId: tabId, seq: 1, gen, op: delta } satisfies WalEntry)
              })
              await withStore('readwrite', (s) => s.put(doc))
            })
          } catch {
            walState.delete(tabId)
            revisions.delete(tabId)
            forceFullSnapshot.add(tabId)
            schedule(tabId, MAX_WAIT)
            return
          }
          if (!useWorkspace.getState().tabs.find((t) => t.id === tabId)?.dirty || stopped()) return
          stored.add(tabId)
          storedMeta.set(tabId, { path: now.path, title: now.title, base, index })
          walState.set(tabId, { gen, seq: hasDelta ? 1 : 0, count: hasDelta ? 1 : 0, bytes: delta.length })
          if (revAtDrain !== undefined) revisions.set(tabId, JSON.stringify([revAtDrain, now.path, now.title, base]))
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
    const docs = (await withStore<RecoveredDoc[]>('readonly', (s) => s.getAll() as IDBRequest<RecoveredDoc[]>)) ?? []
    if (!docs.length) {
      void startHolds([]).catch((err) => console.warn('Crash recovery:', err))
      return []
    }
    const opsByDoc = new Map<string, WalEntry[]>()
    try {
      const allOps = (await withWal<WalEntry[]>('readonly', (s) => s.getAll() as IDBRequest<WalEntry[]>)) ?? []
      for (const entry of allOps) {
        if (!entry || typeof entry.docId !== 'string' || typeof entry.seq !== 'number' || typeof entry.op !== 'string') continue
        let list = opsByDoc.get(entry.docId)
        if (!list) {
          list = []
          opsByDoc.set(entry.docId, list)
        }
        list.push(entry)
      }
    } catch (err) {
      console.warn('Crash recovery WAL:', err)
    }
    const valid = docs
      .filter((d) => d && typeof d.id === 'string' && (d.server ? !!d.path && !!d.base : d.bytes instanceof Uint8Array))
      .sort((a, b) => a.index - b.index)
      .map((d) => {
        const entries = opsByDoc.get(d.id)?.filter((e) => (d.walGen ? e.gen === d.walGen : !e.gen))
        if (!entries?.length) return d
        entries.sort((a, b) => a.seq - b.seq)
        return { ...d, ops: entries.map((e) => e.op) }
      })
    for (const doc of valid) loaded.set(doc.id, doc)
    void startHolds(valid).catch((err) => console.warn('Crash recovery:', err))
    return valid
  } catch (err) {
    console.warn('Crash recovery:', err)
    return []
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
    const { ops, ...baseDoc } = doc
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
    if (doc.server) moveHolds(oldId, tabId)
    return [{ oldId, doc: nextDoc, gen, ops: ops ?? [] }]
  })
  if (!moves.length) return
  const durability = moves.some(({ doc }) => doc.server) ? 'strict' : 'relaxed'
  void (async () => {
    try {
      await enqueueStrict(async () => {
        // 1. Copy WAL ops under each new tabId first (oldId's docs and ops remain untouched).
        await withWal('readwrite', (s) => {
          for (const { doc, gen, ops } of moves) {
            if (!ops.length) continue
            s.delete(walRangeFor(doc.id))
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
        if (doc.server) onServer.set(doc.id, { path: doc.path!, base: doc.base! })
        stored.add(doc.id)
        storedMeta.set(doc.id, { path: doc.path, title: doc.title, base: doc.base, index: doc.index })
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

/** Leaves a tab's stored edits where they are, for the next launch, whatever becomes of the tab. */
function keep(tabId: string) {
  cancel(tabId)
  cancelCompact(tabId)
  for (const map of [walState, storedMeta, revisions, onServer, opLogStart]) map.delete(tabId)
  stored.delete(tabId)
}

/** A server can be reached again: hold what couldn't be held, and store what couldn't be stored. */
function online(server: string) {
  void syncHolds(server)
    .catch((err) => console.warn('Crash recovery:', err))
    .then(() => {
      for (const tab of useWorkspace.getState().tabs) if (tab.dirty && !tab.waiting && onMachine(tab.path, server)) schedule(tab.id, 0)
    })
}

/** Wire crash recovery into the workspace. Returns a function that stops it. */
export function startRecovery(): () => void {
  started = true
  recoveryHooks.edited = edited
  recoveryHooks.unchanged = (tabId) => schedule(tabId, DELAY, true)
  recoveryHooks.load = load
  recoveryHooks.adopt = adopt
  recoveryHooks.keep = keep
  recoveryHooks.online = online
  const stopTabs = useWorkspace.subscribe((now, before) => {
    if (now.tabs === before.tabs) return
    const byId = new Map(now.tabs.map((t) => [t.id, t]))
    const was = new Map(before.tabs.map((t) => [t.id, t]))
    for (const tab of now.tabs) if (tab !== was.get(tab.id) && isServerPath(tab.path) && !tab.deferred) holdOpened(tab)
    for (const tab of before.tabs) if (isServerPath(tab.path) && !isServerPath(byId.get(tab.id)?.path)) dropHolds(opener(tab.id))
    for (const id of new Set([...stored, ...timers.keys(), ...walState.keys(), ...unadoptedOldIds.keys(), ...opLogStart.keys()])) {
      const tab = byId.get(id)
      if (!tab?.dirty) forget(id)
    }
    // A Save As that left changes unsaved moved the document: keep the copy's name and place current.
    for (const old of before.tabs) {
      const tab = byId.get(old.id)
      if (tab?.dirty && stored.has(tab.id) && (tab.path !== old.path || tab.title !== old.title)) schedule(tab.id)
      if (!isServerPath(old.path)) continue
      // A save that landed while newer edits exist: they're on its version now.
      if (tab?.dirty && tab !== old && !tab.waiting && onServer.has(tab.id)) {
        void diskDigest(tab.id).then((d) => onServer.get(tab.id)?.base !== d && !timers.has(tab.id) && schedule(tab.id, 0))
      }
      if (tab?.path !== old.path && !now.tabs.some((t) => t.path === old.path)) forgetUnsaved(old.path!)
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
    recoveryHooks.load = async () => []
    recoveryHooks.adopt = () => {}
    recoveryHooks.keep = () => {}
    recoveryHooks.online = () => {}
  }
}

/** Copies the changes still waiting for their timer now, before the window reloads. */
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

/**
 * Before a restart that should come back where it was (installing an update): copy every unsaved
 * tab now, also one no edit has scheduled yet. Resolves to the tabs the store still lacks.
 */
export async function keepUnsaved(): Promise<string[]> {
  if (stopped()) return useWorkspace.getState().tabs.filter((t) => t.dirty).map((t) => t.id)
  for (const tab of useWorkspace.getState().tabs) {
    // A tab recovery reopened and is still moving to its new id: the store has it once that's done.
    if (!tab.dirty || stored.has(tab.id) || timers.has(tab.id) || inFlightTabs.has(tab.id)) continue
    schedule(tab.id, 0, tab.recovered && !getEditor(tab.id))
  }
  await flushRecovery()
  return useWorkspace
    .getState()
    .tabs.filter((t) => t.dirty && !(stored.has(t.id) && !timers.has(t.id) && !inFlightTabs.has(t.id) && !forceFullSnapshot.has(t.id)))
    .map((t) => t.id)
}

/**
 * The user saved or discarded every unsaved tab but `kept`, and the app is about to quit: drop the
 * other copies, and take no more until resumeRecovery() (the quit didn't happen after all). What's
 * stored of `kept` comes back at the next launch.
 */
export async function discardRecovery(kept: string[] = []): Promise<void> {
  paused = true
  for (const id of [...timers.keys()]) cancel(id)
  for (const id of [...compactTimers.keys()]) cancelCompact(id)
  rescheduleAfterFlight.clear()
  forceFullSnapshot.clear()
  for (const id of kept) keep(id)
  const gone = new Set([...onServer.keys(), ...opLogStart.keys()])
  const ids = [...new Set([...stored, ...walState.keys(), ...unadoptedOldIds.keys(), ...unadoptedOldIds.values()])]
  onServer.clear()
  opLogStart.clear()
  stored.clear()
  walState.clear()
  revisions.clear()
  storedMeta.clear()
  unadoptedOldIds.clear()
  await enqueue(async () => {
    await withStore('readwrite', (s) => ids.forEach((id) => s.delete(id)))
    await withWal('readwrite', (s) => ids.forEach((id) => s.delete(walRangeFor(id))))
    // One the app quits in the middle of is released at the next launch.
    for (const id of gone) dropHolds(id)
  })
}

/** Quitting was cancelled or failed: copy the tabs that are still unsaved again. */
export function resumeRecovery() {
  if (!paused) return
  paused = false
  if (!started) return
  for (const tab of useWorkspace.getState().tabs) if (tab.dirty) schedule(tab.id, 0)
}
