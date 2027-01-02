// The documents AI agents are kept out of (“Let agents in” in a tab's menu). Kept on this computer and
// never in the file, which someone else can have too. What it has to close is in
// docs/user/ai-agents.md: agents' tools, Ask at the caret, names for new documents, screenshots, and
// the agents of everyone this person shares it with.
//
// A document is known by its file, or without one, by its tab (which crash recovery brings back under
// its old id) and the session it's shared in. An open tab has all that it can be found by next time, so
// the choice comes along when it's saved somewhere else, renamed or shared (`followTabs`).

import { create } from 'zustand'
import type { DocTab } from './workspace'

const KEY = 'workspace.agentsKeptOut'

/** Who keeps them out: this person, whoever shares the document with them, or both. */
type Who = 'person' | 'host'
type Kept = Record<string, Who | 'both'>

const together = (all: (Who | 'both' | undefined)[]): Who | 'both' | undefined => {
  const by = (who: Who) => all.some((w) => w === who || w === 'both')
  return by('person') ? (by('host') ? 'both' : 'person') : by('host') ? 'host' : undefined
}

const fileKey = (path: string) => `file:${path}`
const tabKey = (id: string) => `tab:${id}`
const sessionKey = (id: string) => `session:${id}`

function load(): Kept {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(KEY) || '{}')
    return v && typeof v === 'object' ? Object.fromEntries(Object.entries(v).filter(([key, who]) => key !== tabKey('') && (who === 'person' || who === 'host' || who === 'both'))) : {}
  } catch {
    return {}
  }
}

export const useKeptOut = create<{ kept: Kept }>(() => ({ kept: load() }))

/** While an agent is shown the window: Home then leaves out the pictures of these documents. */
export const usePictured = create<{ on: boolean }>(() => ({ on: false }))

function change(edit: (kept: Kept) => void) {
  const before = useKeptOut.getState().kept
  const kept = { ...before }
  edit(kept)
  const keys = Object.keys(kept)
  if (keys.length === Object.keys(before).length && keys.every((k) => kept[k] === before[k])) return
  try {
    localStorage.setItem(KEY, JSON.stringify(kept))
  } catch {
    // Kept until Writan closes.
  }
  useKeptOut.setState({ kept })
}

type Tab = Pick<DocTab, 'id' | 'path' | 'near' | 'embeddedIn'>

export const isFileKeptOut = (path: string | null | undefined) => !!path && !!useKeptOut.getState().kept[fileKey(path)]
export const isSessionKeptOut = (id: string | null | undefined) => !!id && !!useKeptOut.getState().kept[sessionKey(id)]
export const isKeptOut = (tab: Tab) => !!useKeptOut.getState().kept[tabKey(tab.id)] || isFileKeptOut(tab.path)

/** Whether whoever shares a tab's document keeps agents out of it, whatever this person chose. */
export const isKeptOutByHost = (id: string) => ['host', 'both'].includes(useKeptOut.getState().kept[tabKey(id)])

const nameOf = (path: string) => path.split(/[\\/]/).pop()!.toLowerCase()
/** Those of `files` that have the name of the one at `path`, and can be that one under another path. */
export const sameNamed = (path: string, files: string[]) => files.filter((f) => f !== path && nameOf(f) === nameOf(path))
/** Whether the file at `path` is one agents are kept out of, or can be. */
export const mayBeKeptOut = (path: string) => isFileKeptOut(path) || sameNamed(path, filesKeptOut()).length > 0

/** The tabs agents are kept out of, also ones that closed. */
export const tabsKeptOut = () => Object.keys(useKeptOut.getState().kept).flatMap((k) => (k.startsWith('tab:') ? k.slice(4) : []))

/** The files agents are kept out of. */
export const filesKeptOut = () => Object.keys(useKeptOut.getState().kept).flatMap((k) => (k.startsWith('file:') ? k.slice(5) : []))

/** The last session each open tab's document was shared in: it can go on after its connection is gone. */
const sessions = new Map<string, string>()

/** What a tab's document is found by. `sessionOf` gives the session it's shared in. */
const keysOf = (tab: Tab, sessionOf: (tabId: string) => string | undefined) => {
  // A file whose tab closed
  if (!tab.id) return tab.path ? [fileKey(tab.path)] : []
  const session = sessionOf(tab.id) ?? sessions.get(tab.id)
  if (session) sessions.set(tab.id, session)
  return [tabKey(tab.id), ...(tab.path ? [fileKey(tab.path)] : []), ...(session ? [sessionKey(session)] : [])]
}

/** Lets agents into a tab's document, or doesn't, with the other tabs of its file and the pictures opened out of it.
 * A `host` who lets them in again doesn't change what this person chose. */
export function letAgentsIn(tab: Tab, on: boolean, tabs: Tab[], sessionOf: (tabId: string) => string | undefined, who: Who = 'person') {
  const same = tabs.filter((t) => t.id === tab.id || (tab.path && t.path === tab.path))
  const all = [tab, ...same, ...tabs.filter((t) => same.some((s) => s.id === t.embeddedIn))]
  change((kept) => {
    for (const key of all.flatMap((t) => keysOf(t, sessionOf))) {
      const was = kept[key]
      if (!on) kept[key] = together([was, who])!
      else if (who === 'host' && was !== 'host' && was) kept[key] = 'person'
      else delete kept[key]
    }
  })
}

/** The open tabs changed, or what they're shared in did. A tab made from a document agents are kept out of, such as
 * an older version or a picture in it, starts out the same. */
export function followTabs(tabs: Tab[], before: Tab[], sessionOf: (tabId: string) => string | undefined) {
  if (!Object.keys(useKeptOut.getState().kept).length) return
  const known = new Set(before.map((t) => t.id))
  for (const id of sessions.keys()) if (!tabs.some((t) => t.id === id)) sessions.delete(id)
  change((kept) => {
    for (const tab of tabs) {
      const keys = keysOf(tab, sessionOf)
      const from = known.has(tab.id) ? [] : [...(tab.near ? [fileKey(tab.near)] : []), ...(tab.embeddedIn ? [tabKey(tab.embeddedIn)] : [])]
      const who = together([...keys, ...from].map((k) => kept[k]))
      if (who) for (const key of keys) kept[key] = who
    }
  })
}

/** `to` is a copy of the document in tab `from.tab` or file `from.file`, or was made from it: the same goes for it. */
export function copyKeptOut(from: { tab?: string; file?: string | null }, to: { tab: string } | { file: string }) {
  change((kept) => {
    const who = (from.tab && kept[tabKey(from.tab)]) || (from.file && kept[fileKey(from.file)])
    if (who) kept['tab' in to ? tabKey(to.tab) : fileKey(to.file)] ??= who
  })
}

/** The file at `path` is at `to` now. */
export function moveKeptOut(path: string, to: string) {
  change((kept) => {
    const who = kept[fileKey(path)]
    delete kept[fileKey(path)]
    if (who) kept[fileKey(to)] = who
  })
}

/** Forgets tabs that nothing can bring back: `left` are open, or in crash recovery. */
export function pruneKeptOut(left: string[]) {
  const ids = new Set(left.map(tabKey))
  change((kept) => {
    for (const key of Object.keys(kept)) if (key.startsWith('tab:') && !ids.has(key)) delete kept[key]
  })
}
