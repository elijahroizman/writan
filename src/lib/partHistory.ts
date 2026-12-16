// One part of a document across its saved versions: a Word paragraph, a slide or a range of
// cells. Version history keeps whole files (desktop/history/src/lib.rs), so each version is read
// and the part found in it by its id: a Word paragraph id (`w14:paraId`), a slide's part in the
// file, or a sheet's name and the cells' addresses. Each format's engine says what the part
// holds as a hash (crates/office-*/src/view/history.rs), so versions where it didn't change fold
// together and the timeline shows only the changes.
//
// Who changed a paragraph comes from the versions (saved here, or changed in another app) and,
// for the session, from the shared document: each change someone else makes is told apart from
// the person's own as it comes in (`followSharedEdits`).

import { holdEngine, loadEngine } from '../engine/load'
import type { EngineKind } from '../engine/kind'
import { useWorkspace } from '../state/workspace'
import * as platform from './platform'
import type { FileVersion } from './platform'

export type Part =
  | { kind: 'paragraph'; id: string; text: string }
  | { kind: 'slide'; id: string; number: number }
  | { kind: 'range'; sheet: string; r0: number; c0: number; r1: number; c1: number }

/** Who made a change: the person, someone they shared with (an agent says which), or another app. */
export type Who = { kind: 'you' } | { kind: 'peer'; name: string; agent?: string } | { kind: 'app' } | { kind: 'before' }

/** A point on a part's timeline: the version where it became what `state` says. */
export interface PartChange {
  version: FileVersion
  /** The part's hash, or null where the version hasn't got it. */
  state: string | null
  who: Who
}

const engineOf: Record<Part['kind'], EngineKind> = { paragraph: 'word', slide: 'slides', range: 'sheets' }

/** A part's key in the caches: the same part has the same key. */
export const partKey = (p: Part) => (p.kind === 'range' ? `range:${p.sheet}!${p.r0},${p.c0}:${p.r1},${p.c1}` : `${p.kind}:${p.id}`)

// ── Cache
//
// Reading a version and finding the part in it costs a few milliseconds a version, every time
// the history of a part opens. Each version's results are kept while its document is open: a
// Word version's hash of every paragraph (so the next paragraph's history, and who changed each
// paragraph, read nothing again), up to MAX_PARAGRAPHS hashes a document, and a slide's or a
// range's hash, up to MAX_PARTS. Entries go when the document closes.

const MAX_PARAGRAPHS = 100_000
const MAX_PARTS = 2_000

interface DocCache {
  /** Word: each version's `{ paraId: hash }`, least recently used first. */
  paragraphs: Map<string, Record<string, string>>
  /** How many hashes `paragraphs` holds. */
  hashes: number
  /** Slides and ranges: `version id + part key` to hash (or null), least recently used first. */
  parts: Map<string, string | null>
}

const caches = new Map<string, DocCache>()

function cacheFor(path: string): DocCache {
  let c = caches.get(path)
  if (!c) caches.set(path, (c = { paragraphs: new Map(), hashes: 0, parts: new Map() }))
  return c
}

function touch<V>(map: Map<string, V>, key: string, value: V, max: number) {
  map.delete(key)
  map.set(key, value)
  while (map.size > max) map.delete(map.keys().next().value as string)
}

function hit<V>(map: Map<string, V>, key: string): V | undefined {
  if (!map.has(key)) return undefined
  const v = map.get(key) as V
  touch(map, key, v, Infinity)
  return v
}

// Forget a document's versions once no tab has it open.
useWorkspace.subscribe((s, prev) => {
  if (s.tabs === prev.tabs || !caches.size) return
  const open = new Set(s.tabs.map((t) => t.path))
  for (const path of caches.keys()) if (!open.has(path)) caches.delete(path)
})

/** How many entries the caches hold, for tests and measuring. */
export function cacheSize() {
  let paragraphs = 0
  let parts = 0
  for (const c of caches.values()) {
    paragraphs += c.hashes
    parts += c.parts.size
  }
  return { documents: caches.size, paragraphs, parts }
}

// ── Reading versions

/** The part's hash in a version's bytes, or null if it hasn't got it. */
async function stateIn(path: string, name: string, version: FileVersion, part: Part): Promise<string | null> {
  const cache = cacheFor(path)
  if (part.kind === 'paragraph') {
    const states = await paragraphsIn(path, version)
    return states[part.id] ?? null
  }
  const key = `${version.id}|${partKey(part)}`
  const known = hit(cache.parts, key)
  if (known !== undefined) return known
  let state: string | null = null
  try {
    const bytes = await platform.readVersion(path, version.id)
    if (part.kind === 'slide') state = (await loadEngine('slides')).slideState(bytes, part.id) ?? null
    else state = (await loadEngine('sheets')).rangeState(bytes, name, part.sheet, part.r0, part.c0, part.r1, part.c1) ?? null
  } catch (err) {
    console.warn('part history', err)
  }
  touch(cache.parts, key, state, MAX_PARTS)
  return state
}

/** Every paragraph's hash in a Word version, by paragraph id. */
async function paragraphsIn(path: string, version: FileVersion): Promise<Record<string, string>> {
  const cache = cacheFor(path)
  const known = hit(cache.paragraphs, version.id)
  if (known) return known
  let states: Record<string, string> = {}
  try {
    const bytes = await platform.readVersion(path, version.id)
    states = JSON.parse((await loadEngine('word')).paragraphStates(bytes)) as Record<string, string>
  } catch (err) {
    // Deleted since it was listed, or not a Word file: it has none of them.
    console.warn('part history', err)
  }
  touch(cache.paragraphs, version.id, states, Infinity)
  cache.hashes += Object.keys(states).length
  while (cache.hashes > MAX_PARAGRAPHS && cache.paragraphs.size > 1) {
    const [oldest, gone] = cache.paragraphs.entries().next().value as [string, Record<string, string>]
    cache.paragraphs.delete(oldest)
    cache.hashes -= Object.keys(gone).length
  }
  return states
}

/** Lets the screen draw between versions. */
const breathe = () => new Promise<void>((r) => setTimeout(r, 0))

/**
 * The part's changes, oldest first: each version where it became something it wasn't in the
 * version before. Calls `progress` with what's known so far as versions are read, newest first.
 * Stops early, returning null, once `alive` says no.
 */
export async function partChanges(path: string, name: string, part: Part, progress?: (changes: PartChange[], read: number, of: number) => void, alive: () => boolean = () => true): Promise<PartChange[] | null> {
  const release = holdEngine(engineOf[part.kind])
  try {
    const versions = await platform.listVersions(path)
    const states: (string | null)[] = []
    for (let i = 0; i < versions.length; i++) {
      if (!alive()) return null
      states.push(await stateIn(path, name, versions[i], part))
      // The screen draws, and what's known so far shows, every few versions.
      if (i % 4 === 3 || i === versions.length - 1) {
        progress?.(fold(path, part, versions.slice(0, i + 1), states), i + 1, versions.length)
        await breathe()
      }
    }
    return fold(path, part, versions, states)
  } finally {
    release()
  }
}

/**
 * Versions (newest first) and the part's state in each, as the versions where it changed. A
 * slide's part or a sheet's name can be taken by another slide or sheet once it's gone, so their
 * history goes back only to the newest version without them. A Word paragraph's id is its own.
 */
function fold(path: string, part: Part, versions: FileVersion[], states: (string | null)[]): PartChange[] {
  if (part.kind !== 'paragraph') {
    const gap = states.findIndex((s, i) => s === null && states.slice(0, i).some((x) => x !== null))
    if (gap >= 0) {
      versions = versions.slice(0, gap + 1)
      states = states.slice(0, gap + 1)
    }
  }
  const out: PartChange[] = []
  for (let i = versions.length - 1; i >= 0; i--) {
    const older = i + 1 < versions.length ? states[i + 1] : undefined
    // Before the part first shows up, it's not a change.
    if (older === undefined && states[i] === null) continue
    if (older === undefined || older !== states[i]) {
      if (!out.length && states[i] === null) continue
      out.push({ version: versions[i], state: states[i], who: whoSaved(path, part, versions[i], states[i]) })
    }
  }
  return out
}

/** Who a saved change was by: someone in the shared document if this session saw them make it. */
function whoSaved(path: string, part: Part, version: FileVersion, state: string | null): Who {
  if (version.source === 'original') return { kind: 'before' }
  if (version.source === 'outside') return { kind: 'app' }
  if (part.kind === 'paragraph' && state) {
    const seen = sessionEdits.get(path)?.get(part.id)
    if (seen && seen.hash === state) return seen.who
  }
  return { kind: 'you' }
}

// ── Who last changed a paragraph

interface Seen {
  who: Who
  at: number
  /** The paragraph's hash right after the change. */
  hash: string
}

/** The changes each open shared Word document saw this session, by path, then paragraph id. */
const sessionEdits = new Map<string, Map<string, Seen>>()

interface LiveDoc {
  paragraphStates(): string
}

/**
 * Tells the shared document's changes apart as they come in: before someone else's change is
 * applied, what changed since is the person's; after, what it changed is theirs. Returns the stop.
 */
export function followSharedEdits(
  tabId: string,
  doc: LiveDoc,
  session: {
    onOthersChange(id: string, f: (client: string) => void): () => void
    onApplied(id: string, f: (client: string, seq: number, left: number) => void): () => void
    peer(id: string, client: string): { name: string; agent?: string } | null
  },
): () => void {
  let base: Record<string, string> | null = null
  const pathOf = () => useWorkspace.getState().tabs.find((t) => t.id === tabId)?.path ?? null
  const note = (who: Who) => {
    const path = pathOf()
    let now: Record<string, string>
    try {
      now = JSON.parse(doc.paragraphStates()) as Record<string, string>
    } catch {
      return
    }
    if (base && path) {
      let seen = sessionEdits.get(path)
      if (!seen) sessionEdits.set(path, (seen = new Map()))
      const at = Date.now()
      for (const [id, hash] of Object.entries(now)) if (base[id] !== hash) seen.set(id, { who, at, hash })
      // A paragraph per entry at most: those the document no longer has go.
      for (const id of seen.keys()) if (!(id in now)) seen.delete(id)
    }
    base = now
  }
  const stopBefore = session.onOthersChange(tabId, () => note({ kind: 'you' }))
  const stopAfter = session.onApplied(tabId, (client) => {
    const peer = session.peer(tabId, client)
    note(peer ? { kind: 'peer', name: peer.name, ...(peer.agent ? { agent: peer.agent } : {}) } : { kind: 'peer', name: 'Someone' })
  })
  return () => {
    stopBefore()
    stopAfter()
    const path = pathOf()
    if (path) sessionEdits.delete(path)
  }
}

export interface LastChange {
  who: Who
  /** When, or null for a change not saved yet. */
  at: number | null
  /** True when no version older than `at` is kept, so it may have changed before. */
  since?: boolean
}

/**
 * Who last changed paragraph `id`, and when, from the versions and the shared document's changes
 * this session. `live` is the document's `{ paraId: hash }` now. Null when there are no versions
 * to go on or the paragraph isn't in them.
 */
export async function lastChange(path: string, id: string, live: Record<string, string>, alive: () => boolean = () => true): Promise<LastChange | null> {
  const now = live[id]
  if (!now) return null
  const seen = sessionEdits.get(path)?.get(id)
  if (seen && seen.hash === now) return { who: seen.who, at: seen.at }
  const release = holdEngine('word')
  try {
    const versions = await platform.listVersions(path)
    if (!versions.length) return null
    const newest = await paragraphsIn(path, versions[0])
    // Changed since the last save, and not by anyone this session saw: the person.
    if (newest[id] !== now) return { who: { kind: 'you' }, at: null }
    // As many versions as the cache holds, so looking again reads none of them again.
    const most = Math.max(2, Math.floor(MAX_PARAGRAPHS / Math.max(1, Object.keys(live).length)))
    const scan = versions.slice(0, most)
    let i = 0
    while (i + 1 < scan.length) {
      if (!alive()) return null
      const older = await paragraphsIn(path, scan[i + 1])
      if (older[id] !== now) break
      i++
    }
    const v = scan[i]
    if (i === scan.length - 1) return v.source === 'original' ? { who: { kind: 'before' }, at: v.time } : { who: whoSaved(path, { kind: 'paragraph', id, text: '' }, v, now), at: v.time, since: true }
    return { who: whoSaved(path, { kind: 'paragraph', id, text: '' }, v, now), at: v.time }
  } finally {
    release()
  }
}

// ── Saying it

const sameDay = (a: Date, b: Date) => a.toDateString() === b.toDateString()

/** "today at 10:27", "yesterday at 9:05", "on 18 Nov at 10:39". */
export function whenOf(time: number) {
  const d = new Date(time)
  const today = new Date()
  const at = d.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' })
  if (sameDay(d, today)) return `today at ${at}`
  if (sameDay(d, new Date(Date.now() - 86_400_000))) return `yesterday at ${at}`
  const year = d.getFullYear() === today.getFullYear() ? undefined : 'numeric'
  return `on ${d.toLocaleDateString(undefined, { day: 'numeric', month: 'short', year })} at ${at}`
}

export function whoName(who: Who) {
  if (who.kind === 'you') return 'You'
  if (who.kind === 'peer') return who.name
  if (who.kind === 'app') return 'Another app'
  return 'Before Writan'
}

/** "You changed this today at 10:27", "Ann’s Claude changed this, not saved yet", "Unchanged since 18 Nov at 9:05". */
export function describeChange(c: LastChange) {
  if (c.who.kind === 'before') return 'Unchanged since before Writan first saved it'
  const by = c.who.kind === 'app' ? 'Changed in another app' : `${whoName(c.who)} changed this`
  if (c.at === null) return `${by}, not saved yet`
  // No older version is kept, so when it last changed isn't known.
  if (c.since) return `Unchanged since ${whenOf(c.at)}`
  return `${by} ${whenOf(c.at)}`
}
