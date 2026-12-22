// Autosave: a few seconds after you stop editing, a file that already has a location is saved
// there. A document that has never been saved is left alone until you save it yourself.

import { create } from 'zustand'
import { KINDS } from './kinds'
import { isTauri, SaveConflict } from './platform'
import type { AutosaveSettings } from '../state/settings'
import { useSettings } from '../state/settings'
import type { DocTab } from '../state/workspace'
import { autosaveHooks, getEditor, saveError, useWorkspace } from '../state/workspace'

/** Keep typing and it still saves at least this often. */
const MAX_WAIT = 30_000
/** How long to wait after each failed autosave before trying again; the last one repeats. */
const RETRY_WAITS = [2_000, 5_000, 15_000, 30_000, 60_000]

export interface AutosaveStatus {
  /** After an 'error' it tries again by itself. A 'conflict' waits for the person to choose. */
  state: 'saving' | 'saved' | 'error' | 'conflict'
  message?: string
}

/** The last autosave result for each tab, shown in the title bar. */
export const useAutosaveStatus = create<Record<string, AutosaveStatus>>(() => ({}))

const setStatus = (tabId: string, status: AutosaveStatus | null) =>
  useAutosaveStatus.setState((all) => {
    const next = { ...all }
    if (status) next[tabId] = status
    else delete next[tabId]
    return next
  })

export type AutosaveBlockReason = 'disabled' | 'kind-disabled' | 'unsaved' | 'browser' | 'legacy-ppt' | 'signed' | 'duplicate-tab' | 'part'

export interface AutosaveBlock {
  reason: AutosaveBlockReason
  message: string
  /** Whether saving this tab now can enable autosave. */
  canSaveToEnable: boolean
}

/** Why a tab isn't autosaved, with a reason for UI messaging, or null if it is. */
export function autosaveBlock(tab: DocTab, s: AutosaveSettings = useSettings.getState().autosave): AutosaveBlock | null {
  if (!s.enabled) return { reason: 'disabled', message: 'Autosave is off.', canSaveToEnable: false }
  if (s.kinds[tab.kind] === false) return { reason: 'kind-disabled', message: `Autosave is off for ${KINDS[tab.kind].short.toLowerCase()} files.`, canSaveToEnable: false }
  if (!tab.path) return { reason: 'unsaved', message: 'Save this file once. After that, changes autosave.', canSaveToEnable: isTauri }
  if (tab.path.startsWith('browser:')) return { reason: 'browser', message: 'Only files saved on this computer can autosave.', canSaveToEnable: false }
  if (tab.kind === 'pptx' && tab.path.toLowerCase().endsWith('.ppt')) return { reason: 'legacy-ppt', message: 'Save this PowerPoint file as .pptx first.', canSaveToEnable: true }
  // The person has to look at it first (lib/replay.ts).
  if (tab.recovered === 'part') return { reason: 'part', message: 'Some recovered edits are missing.', canSaveToEnable: false }
  if (getEditor(tab.id)?.breaksSignature?.()) return { reason: 'signed', message: 'Saving makes this PDF’s signature invalid, so Writan asks first.', canSaveToEnable: true }
  // Two tabs writing the same file would overwrite each other's changes.
  if (useWorkspace.getState().tabs.some((t) => t.id !== tab.id && t.path === tab.path)) {
    return { reason: 'duplicate-tab', message: 'This file is open in another tab too.', canSaveToEnable: false }
  }
  return null
}

/** Why a tab isn't autosaved, or null if it is. */
export function autosaveBlocker(tab: DocTab, s: AutosaveSettings = useSettings.getState().autosave): string | null {
  return autosaveBlock(tab, s)?.message ?? null
}

/** Each tab's next autosave. `retry`: it's waiting to try again after a failure, not for typing to stop. */
const timers = new Map<string, { timer: number; since: number; retry?: boolean }>()
/** How many autosaves in a row have failed, for tabs whose last one did. */
const failures = new Map<string, number>()
/** Tabs a question about unsaved changes is open for: how many, and whether an autosave came due meanwhile. */
const held = new Map<string, { questions: number; due: boolean }>()

/** Keep a tab's timed autosaves from saving behind a question about its changes. The returned function lets them go on. */
export function holdAutosave(tabId: string): () => void {
  const hold = held.get(tabId) ?? { questions: 0, due: false }
  hold.questions++
  held.set(tabId, hold)
  return () => {
    if (--hold.questions > 0) return
    held.delete(tabId)
    if (hold.due) void run(tabId, true)
  }
}
const running = new Map<string, Promise<boolean>>()

function schedule(tabId: string) {
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  if (!tab?.dirty || autosaveBlocker(tab)) return
  const now = Date.now()
  const pending = timers.get(tabId)
  if (pending) window.clearTimeout(pending.timer)
  const since = pending && !pending.retry ? pending.since : now
  const wait = Math.max(0, Math.min(useSettings.getState().autosave.delay * 1000, since + MAX_WAIT - now))
  timers.set(tabId, { since, timer: window.setTimeout(() => void run(tabId, true), wait) })
}

function cancel(tabId: string) {
  const pending = timers.get(tabId)
  if (pending) window.clearTimeout(pending.timer)
  timers.delete(tabId)
}

/** Try a failed autosave again after a while, longer each time it fails. */
function retryLater(tabId: string) {
  const failed = failures.get(tabId) ?? 0
  failures.set(tabId, failed + 1)
  cancel(tabId)
  const wait = RETRY_WAITS[Math.min(failed, RETRY_WAITS.length - 1)]
  timers.set(tabId, { since: Date.now(), retry: true, timer: window.setTimeout(() => void run(tabId, true), wait) })
}

/**
 * Try failed autosaves again now instead of when they're due, and start their waits over: the
 * network or another computer is back, or the person asked. Conflicts still wait for the person.
 */
export function retryAutosave(filter: (tab: DocTab) => boolean = () => true): void {
  for (const tab of useWorkspace.getState().tabs) {
    if (!failures.has(tab.id) || !filter(tab)) continue
    failures.set(tab.id, 0)
    if (timers.get(tab.id)?.retry) void run(tab.id, true)
  }
}

/** If the editor is mid-entry, try the timed save again after the delay instead. Returns whether it waits. */
function retryWhenIdle(tabId: string): boolean {
  if (!getEditor(tabId)?.busy?.()) return false
  const pending = timers.get(tabId)
  if (pending) window.clearTimeout(pending.timer)
  timers.set(tabId, { since: pending?.since ?? Date.now(), timer: window.setTimeout(() => void run(tabId, true), useSettings.getState().autosave.delay * 1000) })
  return true
}

/**
 * Save one tab if it has changes autosave covers. Resolves true when it has none left. `timed`
 * (the timer, not quitting or closing): if the editor is mid-entry, wait and try again.
 */
async function run(tabId: string, timed = false): Promise<boolean> {
  const hold = () => {
    const question = timed && held.get(tabId)
    if (question) question.due = true
    return !!question
  }
  if (hold()) {
    cancel(tabId)
    return false
  }
  if (timed && retryWhenIdle(tabId)) return false
  cancel(tabId)
  // One save per tab at a time; a change made meanwhile is picked up after it.
  while (running.has(tabId)) await running.get(tabId)
  // The user may have started an entry while that save ran.
  if (timed && retryWhenIdle(tabId)) return false
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  if (!tab) return true
  if (!tab.dirty) return true
  if (autosaveBlocker(tab) || !tab.path || !getEditor(tabId)) {
    // What blocks it (the file open in a second tab) can end, so a failed one goes on waiting.
    if (failures.has(tabId)) retryLater(tabId)
    return false
  }
  // Asked again once a save by hand that's in progress, or its question, is over: that can have
  // saved the changes or moved the tab to another file.
  let applies = true
  const onlyIf = (now: DocTab) => {
    applies = now.dirty && !autosaveBlocker(now) && !hold()
    if (applies) setStatus(tabId, { state: 'saving' })
    return applies
  }
  const job = (async () => {
    // Let running.set below happen before anything else.
    await Promise.resolve()
    try {
      if (!(await useWorkspace.getState().save(tabId, { quiet: true, onlyIf }))) {
        if (!applies) return false
        throw new Error('The document is still loading.')
      }
      failures.delete(tabId)
      setStatus(tabId, { state: 'saved' })
      return true
    } catch (err) {
      const conflict = err instanceof SaveConflict
      setStatus(tabId, { state: conflict ? 'conflict' : 'error', message: saveError(err) })
      if (conflict) failures.delete(tabId)
      // An edit made during the save has already set the next one, which comes first.
      else if (timers.has(tabId)) failures.set(tabId, (failures.get(tabId) ?? 0) + 1)
      else retryLater(tabId)
      return false
    } finally {
      running.delete(tabId)
    }
  })()
  running.set(tabId, job)
  const saved = await job
  const after = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  if (!saved) {
    // Something came to block it while it waited its turn.
    if (!applies && failures.has(tabId) && !timers.has(tabId) && !held.has(tabId)) retryLater(tabId)
    return !applies && !after?.dirty
  }
  if (after?.dirty) schedule(tabId)
  return !after?.dirty
}

/** Wire autosave into the workspace. Returns a function that stops it. */
export function startAutosave(): () => void {
  autosaveHooks.edited = schedule
  autosaveHooks.flush = run
  autosaveHooks.hold = holdAutosave
  // Turning autosave on (or widening it) picks up changes that are already waiting.
  const stopSettings = useSettings.subscribe((now, before) => {
    if (now.autosave === before.autosave) return
    for (const tab of useWorkspace.getState().tabs) {
      if (autosaveBlocker(tab, now.autosave)) cancel(tab.id)
      else schedule(tab.id)
    }
  })
  const stopTabs = useWorkspace.subscribe((now, before) => {
    if (now.tabs === before.tabs) return
    const open = new Map(now.tabs.map((t) => [t.id, t]))
    for (const id of timers.keys()) if (!open.has(id)) cancel(id)
    for (const id of held.keys()) if (!open.has(id)) held.delete(id)
    // Saved by hand (or undone): the failure is over.
    for (const id of failures.keys()) {
      if (open.get(id)?.dirty) continue
      failures.delete(id)
      cancel(id)
    }
    for (const [id, { state }] of Object.entries(useAutosaveStatus.getState())) {
      if (!open.has(id) || ((state === 'error' || state === 'conflict') && !open.get(id)!.dirty)) setStatus(id, null)
    }
  })
  const online = () => retryAutosave()
  window.addEventListener('online', online)
  return () => {
    stopSettings()
    stopTabs()
    window.removeEventListener('online', online)
    for (const id of [...timers.keys()]) cancel(id)
    failures.clear()
    autosaveHooks.edited = () => {}
    autosaveHooks.flush = async () => false
    autosaveHooks.hold = () => () => {}
  }
}

/** Save every tab autosave covers right away (before quitting). */
export async function flushAutosave(): Promise<void> {
  await Promise.all(useWorkspace.getState().tabs.filter((t) => t.dirty).map((t) => run(t.id)))
}
