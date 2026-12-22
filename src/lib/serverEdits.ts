// Stores unsaved edits to a file on a server: the edits only, and which version they were made on.
// Part of crash recovery (lib/recovery.ts, whose notes say in what order things happen and why),
// loaded with the first server or file from one.

import { diskDigest, getEditor, useWorkspace, type DocTab, type RecoveredDoc } from '../state/workspace'
import { COMPACT_BYTE_LIMIT, COMPACT_OP_LIMIT, MAX_WAIT, cancelCompact, enqueueStrict, forceFullSnapshot, forget, newWalGen, onServer, opLogStart, revisions, schedule, scheduleCompact, stopped, stored, storedMeta, timers, unadoptedOldIds, updateDocMetadata, walRangeFor, walState, withStore, withWal, type WalEntry } from './recovery'
import { isServerPath } from './remote'
import { dropHolds, holdGone, wantHold } from './serverHolds'
import { forgetUnsaved, unsavedDiff } from './unsaved'

export { dropHolds, moveHolds, startHolds, syncHolds, wantHold } from './serverHolds'

/**
 * For a server's file, only after this many times that: its op-log says just what was edited, and
 * a delta can have some of the text around it.
 */
const SERVER_COMPACT = 16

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
export async function storeServerDelta(tabId: string, path: string, base: string, editor: ReturnType<typeof getEditor>, raw: Uint8Array | null) {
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
export async function storeServerEdits(tab: DocTab & { path: string }, editor: ReturnType<typeof getEditor>) {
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

/** Tabs opened, closed, saved or moved: hold the versions they're on, and let go of the others. */
export function tabsChanged(now: DocTab[], before: DocTab[]) {
  const byId = new Map(now.map((t) => [t.id, t]))
  const was = new Map(before.map((t) => [t.id, t]))
  for (const tab of now) if (tab !== was.get(tab.id) && isServerPath(tab.path) && !tab.deferred) holdOpened(tab)
  for (const old of before) {
    if (!isServerPath(old.path)) continue
    const tab = byId.get(old.id)
    if (!isServerPath(tab?.path)) dropHolds(opener(old.id))
    // A save that landed while newer edits exist: they're on its version now.
    if (tab?.dirty && tab !== old && !tab.waiting && onServer.has(tab.id)) {
      void diskDigest(tab.id).then((d) => onServer.get(tab.id)?.base !== d && !timers.has(tab.id) && schedule(tab.id, 0))
    }
    // As it is by now: it may have been opened again while this code loaded.
    if (tab?.path !== old.path && !useWorkspace.getState().tabs.some((t) => t.path === old.path)) forgetUnsaved(old.path)
  }
}
