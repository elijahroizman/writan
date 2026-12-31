// Open files on servers: once a server can be reached again, tabs that wait for it open, unsaved
// edits are saved, and tabs the person closed meanwhile close. Also what's asked when one closes, or
// Writan quits, before its server has the edits.

import { showDialog } from '../lib/dialogs'
import * as platform from '../lib/platform'
import { isOffline, isServerPath, machineName, onMachine, parseRemotePath } from '../lib/remote'
import { useServers } from '../lib/servers'
import { decrypt } from '../lib/serverKeys'
import { isGone, unsavedApply, unsavedBase } from '../lib/unsaved'
import { autosaveHooks, ensureTabLoaded, forgetDisk, getEditor, keptEdits, newId, notBack, onEdited, recoveryHooks, saveError, serverHooks, setWaiting, useWorkspace, wakeTab } from './workspace'

const tabOf = (id: string) => useWorkspace.getState().tabs.find((t) => t.id === id)

const stateOf = (path: string | null) => (isServerPath(path) ? useServers.getState().states[parseRemotePath(path)!.id]?.state : undefined)

/** Whether the server a file is on is known to be out of reach. */
function serverAway(path: string | null): boolean {
  const state = stateOf(path)
  return !!state && state !== 'online'
}

const pendingEdits = new Map<string, Promise<void>>()

/** Gets the version kept edits were made on from its server and puts them back on it. */
export function loadKeptEdits(tabId: string): Promise<void> {
  const inflight = pendingEdits.get(tabId)
  if (inflight) return inflight
  const kept = keptEdits.get(tabId)
  if (!kept) return Promise.resolve()
  const job = (async () => {
    try {
      const { key, delta, ops = [] } = kept
      const [path, base] = [kept.path!, kept.base!]
      const edits = delta && (await decrypt(key, delta))
      const text = async (sealed: string | Uint8Array) => new TextDecoder().decode(await decrypt(key, sealed as Uint8Array))
      const log = await Promise.all(ops.map(text))
      const openEntry = kept.entry && (await text(kept.entry))
      const bytes = edits ? await unsavedApply(path, base, edits) : await unsavedBase(path, base)
      // Closed or discarded meanwhile.
      if (keptEdits.get(tabId) !== kept) return
      keptEdits.delete(tabId)
      useWorkspace.setState((s) => ({
        tabs: s.tabs.map((t) => (t.id === tabId ? { ...t, bytes, recoveryOps: log.length ? log : undefined, openEntry, deferred: false, waiting: undefined, loadId: t.loadId + 1 } : t)),
      }))
      // Only its editor can save them (lib/recovery.ts), also if nobody looks at the tab.
      wakeTab(tabId)
    } catch (err) {
      if (keptEdits.get(tabId) !== kept) return
      serverHooks.failed(kept.path, err)
      setWaiting(tabId, { state: isOffline(err) ? 'offline' : isGone(err) ? 'gone' : 'failed', edits: true, message: saveError(err) })
    }
  })().finally(() => pendingEdits.delete(tabId))
  pendingEdits.set(tabId, job)
  return job
}

/** Tries again to open a tab that waits for its server. */
export async function retryWaiting(tabId: string): Promise<void> {
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  if (!tab?.waiting) return
  await (tab.waiting.edits ? loadKeptEdits(tabId) : ensureTabLoaded(tabId))
}

/**
 * Opens the file as it is on its server instead of with the edits that couldn't be put back.
 * They're deleted, or kept for the next launch to try again.
 */
export function leaveKeptEdits(tabId: string, discard: boolean) {
  const { tabs, activeId, split } = useWorkspace.getState()
  if (!tabs.find((t) => t.id === tabId)?.waiting?.edits) return
  keptEdits.delete(tabId)
  if (!discard) recoveryHooks.keep(tabId)
  forgetDisk(tabId)
  // A tab of its own, since kept edits are stored under this one's id.
  const id = newId()
  useWorkspace.setState({
    tabs: tabs.map((t) => (t.id === tabId ? { ...t, id, dirty: false, recovered: false, waiting: undefined, deferred: true, loadId: t.loadId + 1 } : t)),
    activeId: activeId === tabId ? id : activeId,
    split: split && [split[0] === tabId ? id : split[0], split[1] === tabId ? id : split[1]],
  })
  if (activeId === tabId || split?.includes(tabId)) void ensureTabLoaded(id)
}

/** Tabs to close once their server has their edits. */
const closing = new Set<string>()
/** Of those, the ones being saved now. */
const saving = new Set<string>()

/** Resolves once a tab's editor is there, or after a while without one. */
function editorReady(id: string): Promise<boolean> {
  return new Promise((resolve) => {
    const until = Date.now() + 30_000
    const look = () => {
      if (getEditor(id) || !tabOf(id) || Date.now() > until) resolve(!!getEditor(id))
      else window.setTimeout(look, 100)
    }
    look()
  })
}

/** Saves a tab that waits to close, and closes it if that worked. If not, it goes on waiting. */
async function saveAndClose(id: string) {
  if (saving.has(id) || !closing.has(id)) return
  saving.add(id)
  try {
    await retryWaiting(id)
    // Restored after a crash and never looked at: only its editor can save it.
    if (tabOf(id)?.dirty && !tabOf(id)?.waiting) {
      wakeTab(id)
      const tab = tabOf(id)
      if (tab?.path && (await editorReady(id))) await useWorkspace.getState().save(id, { quiet: true, onlyIf: (t) => t.dirty && t.recovered !== 'part' })
    }
  } catch (err) {
    if (!(err instanceof platform.SaveConflict)) return
    // Only the person can say which version to keep. Then the tab is theirs again.
    closing.delete(id)
    useWorkspace.getState().activate(id)
    await useWorkspace.getState().save(id, { unasked: true })
  } finally {
    saving.delete(id)
  }
  closeSaved()
}

function closeSaved() {
  for (const id of closing) {
    const tab = tabOf(id)
    if (tab && (tab.dirty || tab.waiting || saving.has(id))) continue
    closing.delete(id)
    if (tab) void useWorkspace.getState().closeTab(id)
  }
}

/** Closes a tab once its server has its edits. */
export function closeOnceSaved(id: string) {
  closing.add(id)
  // It may have come back while the person was asked.
  if (!serverAway(tabOf(id)?.path ?? null)) void saveAndClose(id)
}

function online(server: string) {
  for (const tab of useWorkspace.getState().tabs) {
    if (!onMachine(tab.path, server)) continue
    if (closing.has(tab.id)) void saveAndClose(tab.id)
    else if (tab.waiting?.state === 'offline') void retryWaiting(tab.id)
  }
  recoveryHooks.online(server)
}

/** Follows the servers open files are on. Returns the undo. */
export function startServerTabs(): () => void {
  serverHooks.away = serverAway
  serverHooks.failed = (path, err) => {
    // The app says so as well, but maybe later than the command that failed.
    if (!isServerPath(path) || !isOffline(err) || serverAway(path)) return
    const { id } = parseRemotePath(path)!
    useServers.setState((s) => ({ states: { ...s.states, [id]: { state: 'offline', error: saveError(err) } } }))
  }
  const stops = [
    useServers.subscribe((now, before) => {
      for (const [id, { state }] of Object.entries(now.states)) if (state === 'online' && before.states[id]?.state !== 'online') online(id)
    }),
    useWorkspace.subscribe((now, before) => {
      if (closing.size && now.tabs !== before.tabs) closeSaved()
    }),
    // Working in it again: it stays.
    onEdited((id) => void (saving.has(id) || closing.delete(id))),
  ]
  return () => {
    for (const stop of stops) stop()
    closing.clear()
    serverHooks.away = () => false
    serverHooks.failed = () => {}
  }
}

// ── Closing and quitting while a server is away

/**
 * Asks before closing a tab whose edits its server doesn't have, because it can't be reached.
 * `loaded`: the document is open, so a copy of it can be saved.
 */
async function askServerLacksEdits(name: string, server: string, loaded: boolean): Promise<'wait' | 'copy' | 'discard' | 'cancel'> {
  const answer = await showDialog({
    kind: 'warning',
    title: `${server} doesn’t have your changes to “${name}” yet`,
    message: `It can’t be reached right now. If you wait, the tab stays open and closes once ${server} has saved them.`,
    buttons: [
      { label: 'Discard', value: 'discard', danger: true },
      { label: 'Cancel', value: 'cancel' },
      ...(loaded ? [{ label: 'Save a copy…', value: 'copy' }] : []),
      { label: `Wait for ${server}`, value: 'wait', primary: true },
    ],
    cancelValue: 'cancel',
  })
  return answer as 'wait' | 'copy' | 'discard' | 'cancel'
}

/** Asks before closing a tab whose kept edits can't be put back (components/WaitingTab.tsx). */
async function askStrandedEdits(name: string): Promise<'keep' | 'discard' | 'cancel'> {
  const answer = await showDialog({
    kind: 'warning',
    title: `Keep your unsaved edits to “${name}”?`,
    message: 'They couldn’t be put back. If you keep them, they stay on this computer and Writan tries again the next time it opens.',
    buttons: [
      { label: 'Discard edits', value: 'discard', danger: true },
      { label: 'Cancel', value: 'cancel' },
      { label: 'Keep edits', value: 'keep', primary: true },
    ],
    cancelValue: 'cancel',
  })
  return answer as 'keep' | 'discard' | 'cancel'
}

/** Asks about a tab whose edits its server doesn't have. Whether the tab can close. */
export async function closeWithoutServer(tabId: string): Promise<boolean> {
  const { activate, tabs } = useWorkspace.getState()
  activate(tabId)
  const tab = tabs.find((t) => t.id === tabId)!
  if (tab.waiting?.state === 'gone' || tab.waiting?.state === 'failed') {
    const choice = await askStrandedEdits(tab.title)
    if (choice === 'keep') recoveryHooks.keep(tabId)
    return choice !== 'cancel'
  }
  const editor = notBack(tab) ? undefined : getEditor(tabId)
  // The server may come back meanwhile, and what the person discards mustn't be saved then.
  const resume = autosaveHooks.hold(tabId)
  let close = false
  try {
    const choice = await askServerLacksEdits(tab.title, machineName(parseRemotePath(tab.path!)!.id), !!editor)
    if (choice === 'wait') closeOnceSaved(tabId)
    if (choice === 'copy') {
      editor!.prepareSave?.()
      close = await platform.saveBytesAs(platform.basename(tab.path!), await editor!.getBytes(), tab.path, tab.password)
    } else close = choice === 'discard'
  } catch (err) {
    await platform.showError(saveError(err), `Couldn’t save a copy of “${tab.title}”`)
  }
  if (!close) resume()
  return close
}

/**
 * The tabs whose edits a server doesn't have because it can't be reached, with those edits kept on
 * this computer for the next launch.
 */
export async function keepForServers(): Promise<string[]> {
  const tabs = useWorkspace.getState().tabs.filter((t) => !t.embeddedIn && t.dirty && isServerPath(t.path) && (t.waiting || serverAway(t.path)))
  if (!tabs.length) return []
  const missing = new Set(await (await import('../lib/recoveryQuit')).keepUnsaved())
  return tabs.map((t) => t.id).filter((id) => !missing.has(id))
}

/** Says that those edits stay on this computer. Returns false if the person would rather not quit. */
export async function confirmKept(kept: string[]): Promise<boolean> {
  const tabs = useWorkspace.getState().tabs.filter((t) => t.dirty && kept.includes(t.id))
  if (!tabs.length) return true
  const servers = [...new Set(tabs.map((t) => machineName(parseRemotePath(t.path!)!.id)))]
  return platform.confirmDialog(
    `Your changes to ${tabs.length === 1 ? `“${tabs[0].title}”` : `${tabs.length} files`} are kept on this computer and come back when you open Writan again.`,
    { title: `Quit before ${servers.length === 1 ? `${servers[0]} has` : 'your servers have'} your changes?`, okLabel: 'Quit' },
  )
}
