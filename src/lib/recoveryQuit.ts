// What crash recovery (lib/recovery.ts) does when Writan quits or restarts. Apart, since starting up doesn't need it.

import { getEditor, useWorkspace } from '../state/workspace'
import { cancel, cancelCompact, compactTimers, dropHolds, dropKeys, enqueue, flushRecovery, forceFullSnapshot, forget, inFlightTabs, keep, leftOut, onServer, opLogStart, quitting, rescheduleAfterFlight, revisions, schedule, stopped, stored, storedMeta, timers, unadoptedOldIds, walRangeFor, walState, withStore, withWal } from './recovery'
import { isServerPath } from './remote'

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
    .tabs.filter((t) => t.dirty && !((!getEditor(t.id)?.busy?.() || getEditor(t.id)?.openEntry) && stored.has(t.id) && !timers.has(t.id) && !inFlightTabs.has(t.id) && !forceFullSnapshot.has(t.id) && t.recovered !== 'part'))
    .map((t) => t.id)
}

/** Before a restart, after `keepUnsaved`: drops the copies of tabs that have nothing worth coming back
 * for. Returns how to keep them again, when it doesn't restart after all. */
export async function leaveOut(tabIds: string[]): Promise<() => void> {
  for (const id of tabIds) {
    leftOut.add(id)
    forget(id)
  }
  // The deletions queued so far.
  await enqueue(async () => {})
  return () => {
    for (const id of tabIds) {
      leftOut.delete(id)
      if (!useWorkspace.getState().tabs.some((t) => t.id === id && t.dirty)) continue
      forceFullSnapshot.add(id)
      schedule(id, 0)
    }
  }
}

/**
 * The user saved or discarded every unsaved tab but `kept`, and the app is about to quit: drop the
 * other copies, and take no more until resumeRecovery() (the quit didn't happen after all). What's
 * stored of `kept` comes back at the next launch.
 */
export async function discardRecovery(kept: string[] = []): Promise<void> {
  quitting.paused = true
  for (const id of [...timers.keys()]) cancel(id)
  for (const id of [...compactTimers.keys()]) cancelCompact(id)
  rescheduleAfterFlight.clear()
  // One under way has to be among what's deleted, also for a tab that's closed by now.
  const underWay = [...inFlightTabs].filter((id) => !kept.includes(id))
  for (const by = Date.now() + 4000; inFlightTabs.size && Date.now() < by; ) await new Promise((resolve) => setTimeout(resolve, 20))
  forceFullSnapshot.clear()
  for (const id of kept) keep(id)
  const gone = new Set([...onServer.keys(), ...opLogStart.keys()])
  const { tabs } = useWorkspace.getState()
  // A write that hasn't come through by now isn't in `stored`, but its tab is here.
  const ids = [...new Set([...underWay, ...stored, ...walState.keys(), ...unadoptedOldIds.keys(), ...unadoptedOldIds.values(), ...tabs.flatMap((t) => (kept.includes(t.id) ? [] : t.id))])]
  const servers = ids.filter((id) => onServer.has(id) || underWay.includes(id) || isServerPath(tabs.find((t) => t.id === id)?.path))
  onServer.clear()
  opLogStart.clear()
  stored.clear()
  walState.clear()
  revisions.clear()
  storedMeta.clear()
  unadoptedOldIds.clear()
  await enqueue(async () => {
    // Every write before this one is through, so these are all the rows there are, with their keys.
    const rows: { key: string }[] = []
    if (servers.length) await withStore('readonly', (s) => servers.forEach((id) => (s.get(id).onsuccess = (e) => (e.target as IDBRequest).result?.key && rows.push((e.target as IDBRequest).result))))
    const durability = servers.length ? 'strict' : undefined
    await withStore('readwrite', (s) => ids.forEach((id) => s.delete(id)), durability)
    await withWal('readwrite', (s) => ids.forEach((id) => s.delete(walRangeFor(id))), durability)
    if (rows.length) await dropKeys(...rows)
    // One the app quits in the middle of is released at the next launch.
    for (const id of gone) dropHolds(id)
  })
}

/** Quitting was cancelled or failed: copy the tabs that are still unsaved again. */
export function resumeRecovery() {
  if (!quitting.paused) return
  quitting.paused = false
  if (stopped()) return
  // What was stored is gone, and so is what the editors' journals had said until then.
  for (const tab of useWorkspace.getState().tabs) {
    if (!tab.dirty) continue
    forceFullSnapshot.add(tab.id)
    schedule(tab.id, 0)
  }
}
