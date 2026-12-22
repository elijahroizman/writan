// Open files on servers: once a server can be reached again, tabs that wait for it open, unsaved
// edits are saved, and tabs the person closed meanwhile close.

import { SaveConflict } from '../lib/platform'
import { isOffline, isServerPath, onMachine, parseRemotePath } from '../lib/remote'
import { useServers } from '../lib/servers'
import { getEditor, onEdited, recoveryHooks, retryWaiting, saveError, serverHooks, useWorkspace, wakeTab } from './workspace'

const tabOf = (id: string) => useWorkspace.getState().tabs.find((t) => t.id === id)

const stateOf = (path: string | null) => (isServerPath(path) ? useServers.getState().states[parseRemotePath(path)!.id]?.state : undefined)

/** Whether the server a file is on is known to be out of reach. */
export function serverAway(path: string | null): boolean {
  const state = stateOf(path)
  return !!state && state !== 'online'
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
      if (tab?.path && (await editorReady(id))) await useWorkspace.getState().save(id, { quiet: true, onlyIf: (t) => t.dirty })
    }
  } catch (err) {
    if (!(err instanceof SaveConflict)) return
    // Only the person can say which version to keep. Then the tab is theirs again.
    closing.delete(id)
    useWorkspace.getState().activate(id)
    await useWorkspace.getState().save(id)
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
  serverHooks.closeOnceSaved = (id) => {
    closing.add(id)
    // It may have come back while the person was asked.
    if (!serverAway(tabOf(id)?.path ?? null)) void saveAndClose(id)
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
    serverHooks.closeOnceSaved = () => {}
  }
}
