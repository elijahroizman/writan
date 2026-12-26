import { create } from 'zustand'
import type { LabsSettings } from './settings'
import { isLocked, type DocTab } from './workspace'

// Which files belong together, for any feature that works across documents. Files open from the
// same folder do by default, until someone picks the members themselves.
export interface Preferences { groups: string[][] }
const storage = 'workspace.documentGroups'
const temporary = 'tab:'
/** A file's path, or an id for this session while it's untitled. That one never goes to disk. */
export const documentKey = (tab: Pick<DocTab, 'id' | 'path'>) => tab.path || temporary + tab.id
export const groupOf = (prefs: Preferences, key: string) => prefs.groups.find(g => g.includes(key))

export function sameScope(prefs: Preferences, a: string, b: string) {
  const left = groupOf(prefs, a)
  const right = groupOf(prefs, b)
  if (left || right) return left === right
  const folder = (key: string) => key.slice(0, Math.max(key.lastIndexOf('/'), key.lastIndexOf('\\')) + 1)
  return a.startsWith(temporary) || b.startsWith(temporary) || folder(a) === folder(b)
}

/** Whether Living Documents leaves a file out because it has a password. */
export const leftOut = (tab: DocTab | undefined, labs: LabsSettings) => !!tab && !labs.livingProtected && (tab.password !== undefined || isLocked(tab))

function read(): Preferences {
  try {
    const { groups } = JSON.parse(localStorage.getItem(storage) ?? 'null')
    if (Array.isArray(groups) && groups.every(g => Array.isArray(g) && g.every(k => typeof k === 'string'))) return { groups }
  } catch { /* No saved groups. */ }
  return { groups: [] }
}

export const useDocumentGroups = create<Preferences>(() => read())
function update(groups: string[][]) {
  useDocumentGroups.setState({ groups })
  try {
    localStorage.setItem(storage, JSON.stringify({ groups: groups.map(g => g.filter(k => !k.startsWith(temporary))).filter(g => g.length) }))
  } catch { /* Keep the groups for this session when storage is unavailable. */ }
}

/**
 * Makes `members` one group, taking them out of any other. A group of one updates with nothing,
 * which only its own file can ask for: one left behind by the others goes back to automatic.
 */
export function setGroup(members: string[]) {
  const others = useDocumentGroups.getState().groups.flatMap(g => {
    const rest = g.filter(k => !members.includes(k))
    return rest.length === g.length || rest.length > 1 ? [rest] : []
  })
  update([...others, members])
}

/** Puts a file's group back to automatic. */
export const clearGroup = (key: string) => update(useDocumentGroups.getState().groups.filter(g => !g.includes(key)))

/** Follows an untitled file through its first save, and drops it when its tab closes. */
export function reconcileGroups(tabs: DocTab[]) {
  let changed = false
  const groups = useDocumentGroups.getState().groups.map(g => g.flatMap(key => {
    if (!key.startsWith(temporary)) return [key]
    const tab = tabs.find(t => temporary + t.id === key)
    if (!tab || tab.path) changed = true
    return tab ? [documentKey(tab)] : []
  })).filter(g => g.length)
  if (changed) update(groups)
}
