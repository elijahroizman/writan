// Lightweight shared state for collaboration: Zustand stores, types, pure helpers, and runtime
// hooks. Kept free of transport, relay, and DOM dependencies so the shell and unshared editors
// don't pull session.ts or transport.ts into the initial bundle.

import { useMemo } from 'react'
import { create } from 'zustand'
import type { EngineKind } from '../engine/load'
import { isTauri } from '../lib/platform'
import { collabHooks } from '../state/workspace'

/** The biggest change the relay takes (`MAX_FRAME` in relay.rs), less what it adds to it. */
export const MAX_CHANGE = (64 << 20) - (64 << 10)

export const SHAREABLE = new Set(['docx', 'pptx', 'xlsx'])

/** An undo history between the engine it's from and the one that opens the same document again. */
export interface Past {
  free(): void
}

/** What an engine's WebAssembly document offers for sharing. */
export interface CollabDoc {
  /** Takes the undo history out, for this document opened again from the bytes it was just saved as. */
  historyOut(): Past
  /** Goes on with it there, after `collabStart`. It can't be used again. */
  historyIn(past: Past): void
  collabStart(client: string): void
  collabStop(): void
  collabTake(): string | undefined
  collabStage(): void
  /** What changed here and hasn't come back from the relay, for `collabPutBack` in another run (JSON). */
  collabUnsent(): string
  /** Makes those changes this copy's own. Returns how many it took. `count` is where its ids go on from. */
  collabPutBack(changes: string, count: number): number
  /** Makes changes of a history that isn't followed any more, anyone's, this copy's to bring (`ops`, the relay's
   * entries with U+001E between them), and then its own from there, as `collabPutBack` does. */
  collabAdopt(ops: string, changes: string, count: number): number
  /** The change that's out with the relay, as `collabTake` gave it. */
  collabOut(): string | undefined
  collabReceive(op: string): boolean
  /** The same for many, with U+001E between them: far faster than one after another when changes made here wait. */
  collabReceiveAll(ops: string): boolean
  collabPending(): boolean
  /** Changes made here that someone else's change to the same thing beat, as JSON (`Lost[]`). */
  collabLost(): string
  /** Puts a lost change back over what's there now; whether the document changed. */
  collabRestore(id: number): boolean
  collabDismiss(id: number): void
  /** Changes by copy `client`, an agent's, can be undone here from now on (agentEdits.ts). */
  collabWatch(client: string): void
  /** Takes back what `clients` (one a line) changed from the relay's number `from` on, or with
   * `dry` only says what that would do: how much changes, and how much stays (agentEdits.ts). */
  collabUndo(clients: string, from: number, dry: boolean): Uint32Array
  /** A picture's bytes and type, also once nothing in the document shows it any more. */
  media(id: string): Uint8Array | undefined
  mediaType(id: string): string | undefined
}

/**
 * A change made in this copy that was dropped because someone else changed the same thing at the
 * same moment, and the two couldn't merge. What it was depends on the format (the engines'
 * `collab_lost`): a paragraph (`text` is what this copy had written, or `deleted` the first pieces it took
 * out and how many `more`, when that's all it did), a slide, its notes or the list of slides (`slide`
 * numbers from 1), or cells (`at` is the first, `cells` how many; `text` is what this copy had typed,
 * when someone deleted them (`gone`) or what a formula in them refers to).
 */
export interface Lost {
  id: number
  what: 'paragraph' | 'header' | 'note' | 'style' | 'list' | 'section' | 'slide' | 'notes' | 'slides' | 'layout' | 'size' | 'cells' | 'sheet' | 'comment'
  /** Whether it can be put back (`collabRestore`). */
  restore: boolean
  text?: string
  deleted?: string[]
  more?: number
  slide?: number | null
  sheet?: string | null
  at?: string | null
  cells?: number
  gone?: boolean
}

/** An open document's engine, as sharing sees it. */
export interface CollabEngine {
  readonly kind: EngineKind
  readonly doc: CollabDoc
  /** Set while shared: told after every change, selection included, to send it. */
  collab: { changed(): void } | null
  /** For a tab's engine: told when undo found nothing it could take back. */
  nothingToUndo: (() => void) | null
  /** For a tab's engine: told when undo or redo left a change as it is (engine/base.ts). */
  undoLeft: ((cmd: 'undo' | 'redo', all: boolean, done: boolean, gone: boolean) => void) | null
  refresh(): void
  /** The code for commands that few use (engine/onDemand.ts): whether it's here, and loads it. */
  readonly commandsHere: boolean
  loadCommands(): Promise<void>
  /** Where the caret or selection is, as JSON, for the others to draw. */
  presence(): string
}

export interface Peer {
  client: string
  name: string
  color: string
  /** The person sharing, who keeps the file. */
  host?: boolean
  /** For an AI agent: which (`claude`, `codex`…; see agents/identity.ts), or `ai` for another. */
  agent?: string
  /** For an AI agent: the person whose app it joined through. `name` already says so (“Yoav’s
   * Claude”), except for this app's own agents, which are just “Claude” here. */
  owner?: string
  /** For an AI agent: that person’s client id, from the relay. One in an older Writan doesn’t say. */
  person?: string
}

/** Where someone else is in a document: what their engine's `presence` gave. */
export interface Place {
  peer: Peer
  /** Parsed `presence`. */
  at: unknown
  /** Goes up each time they move, so a name tag can show again. */
  moves: number
}

/** Someone with the code waiting to be let in, or who stopped waiting. */
export interface JoinRequest {
  request: string
  session: string
  /** For a guest's agent, already as theirs (“Yoav’s Claude”). */
  name: string
  /** For a guest's agent: which (`claude`, `codex`…). */
  agent?: string
  waiting: boolean
}

export interface Share {
  role: 'host' | 'guest'
  status: 'connecting' | 'live' | 'ended' | 'disconnected'
  /** This copy as the others see it, once the relay has welcomed it. */
  you: Peer | null
  /** The link others join with (the host's to hand out; a guest's to rejoin). */
  invite: string | null
  /** The six digits guests join with, for the host to hand out. */
  code: string | null
  /** The host's addresses on the network. */
  addresses: string[]
  /** The others in the document. */
  peers: Peer[]
  /** For the host: people who were let in and aren't here now. They can still come back. */
  away?: Peer[]
  /** Which of those with the same name someone is, by client (`shownName`). */
  numbers?: Record<string, { name: string; n: number }>
  /** Why it ended or what went wrong. */
  message: string | null
  /** For the host: whether the code works over the internet (else on the network only). */
  internet?: boolean
  /** For the host: who from the internet is waiting to be let in. */
  waiting?: JoinRequest[]
  /** For the host: why sharing over the internet didn't start. */
  internetError?: string | null
  /** For the host: shared with this computer's AI agents only, with no code yet (`openToAgents`). */
  private?: boolean
  /** For the host: why the session isn't kept in a file any more, so that sharing ends when the
   * document closes instead of pausing. */
  unkept?: 'full' | 'slow' | 'big' | 'failed'
  /** Whose document it is, when this computer has it for them while they're away. */
  keeper?: string
  /** It's this person's own document, which someone else has for them and they're getting back. */
  own?: boolean
}

/** Shared tabs, by tab id. */
export const useCollab = create<Record<string, Share>>(() => ({}))

/** Someone arriving in or leaving a shared tab, for the note in the corner (Arrivals.tsx). */
export interface Arrival {
  id: number
  tabId: string
  peer: Peer
  joined: boolean
}

export const useArrivals = create<Arrival[]>(() => [])

/** The start of a text, on one line, to quote. */
export function short(text = ''): string {
  const line = text.replace(/\s+/g, ' ').trim()
  return line.length > 40 ? `${line.slice(0, 40).trimEnd()}…` : line
}

/** What the change was to, as a sentence about the other person. */
export function lostDetail(l: Lost): string {
  switch (l.what) {
    case 'paragraph': {
      const same = 'Someone changed the same paragraph at the same moment.'
      if (l.deleted) {
        // The words may be gone by now, so it's what the person tried to do.
        const all = [...l.deleted.map((t) => `“${short(t)}”`), ...(l.more ? [`${l.more} more`] : [])]
        if (!l.deleted.length) return `${same} Your deletion didn’t go through.`
        return `${same} Your deletion of ${all.length > 1 ? `${all.slice(0, -1).join(', ')} and ${all.at(-1)}` : all[0]} didn’t go through.`
      }
      const text = short(l.text)
      return `${same}${text ? ` Yours said “${text}”.` : ''}`
    }
    case 'header':
      return 'Someone changed that header or footer at the same moment.'
    case 'note':
      return 'Someone changed that note at the same moment.'
    case 'style':
      return `Someone changed the style ${short(l.text)} at the same moment.`
    case 'list':
      return 'Someone changed that list’s numbering at the same moment.'
    case 'section':
      return 'Someone changed that section’s layout at the same moment.'
    case 'slide':
      return l.slide ? `Someone changed slide ${l.slide} at the same moment.` : 'Someone changed that slide at the same moment.'
    case 'notes':
      return l.slide ? `Someone changed the notes on slide ${l.slide} at the same moment.` : 'Someone changed those notes at the same moment.'
    case 'slides':
      return 'Someone added, moved or removed slides at the same moment.'
    case 'layout':
      return 'Someone changed that layout at the same moment.'
    case 'size':
      return 'Someone changed the slide size at the same moment.'
    case 'cells': {
      const where = l.cells && l.cells > 1 ? `${l.at} and ${l.cells - 1} more ${l.cells === 2 ? 'cell' : 'cells'}` : (l.at ?? 'those cells')
      if (l.gone) return `Someone deleted ${where}${l.sheet ? ` on ${l.sheet}` : ''} at the same moment.${short(l.text) ? ` You typed “${short(l.text)}”.` : ''}`
      if (l.text) return `Someone deleted what your change to ${where}${l.sheet ? ` on ${l.sheet}` : ''} refers to at the same moment. You typed “${short(l.text)}”.`
      return `Someone changed ${where}${l.sheet ? ` on ${l.sheet}` : ''} at the same moment.`
    }
    case 'comment':
      return `Someone deleted that comment or its cell${l.sheet ? ` on ${l.sheet}` : ''} at the same moment.${short(l.text) ? ` You wrote “${short(l.text)}”.` : ''}`
    case 'sheet':
      return `Someone changed ${l.sheet ?? 'the workbook'} at the same moment.`
  }
}

/** Each shared tab's lost changes, oldest first, for the note in the corner (LostChanges.tsx). */
export const useLost = create<Record<string, Lost[]>>(() => ({}))

/** What was typed in a cell someone deleted before it went in, by tab, to copy (LostChanges.tsx). */
export const useKept = create<Record<string, { id: number; text: string }[]>>(() => ({}))
let keptCount = 0

export function keepTyped(tabId: string, text: string) {
  useKept.setState((s) => ({ [tabId]: [...(s[tabId] ?? []).slice(-4), { id: ++keptCount, text }] }))
}

export function forgetKept(tabId: string, id?: number) {
  useKept.setState((s) => {
    const { [tabId]: list = [], ...rest } = s
    const left = id === undefined ? [] : list.filter((k) => k.id !== id)
    return left.length ? { ...rest, [tabId]: left } : rest
  }, true)
}

/** A note for each tab where undo or redo just left a change of this person's as it is, since someone
 * else changed the same thing after, or where the document didn't let them make one. It goes away by itself. */
export const useUndoLeft = create<Record<string, { id: number; title: string; detail: string }>>(() => ({}))
let undoNotes = 0

export function noteLeft(tabId: string, title: string, detail: string) {
  const id = ++undoNotes
  useUndoLeft.setState({ [tabId]: { id, title, detail } })
  window.setTimeout(() => {
    if (useUndoLeft.getState()[tabId]?.id === id) forgetUndoLeft(tabId)
  }, 6500)
}

export function noteUndoLeft(tabId: string, cmd: 'undo' | 'redo', all: boolean, done: boolean, gone: boolean) {
  const title = all ? `Your change can’t be ${cmd === 'undo' ? 'undone' : 'redone'}` : 'Some of that change stays as it is'
  const next = done && all ? (cmd === 'undo' ? ' The one before it was undone.' : ' The next one was redone.') : ''
  const why = gone ? 'It needs something the document no longer has.' : 'Someone changed the same thing after you did.'
  noteLeft(tabId, title, `${why}${next}`)
}

export function forgetUndoLeft(tabId: string) {
  if (useUndoLeft.getState()[tabId]) useUndoLeft.setState(({ [tabId]: _gone, ...rest }) => rest, true)
}

/** Where everyone else is, by tab id and then client. Apart from `useCollab`, so the title bar
 * doesn't draw again every time someone moves their caret. */
export const usePresence = create<Record<string, Record<string, Place>>>(() => ({}))

/** The tab each attached engine belongs to. */
export const engineTabs = new WeakMap<object, string>()

/** Each open Word document's, presentation's and workbook's engine, by tab (useShared.ts), for
 * reading where the person's selection is (Ask at the caret, agents/ask.ts). */
export const tabEngines = new Map<string, CollabEngine>()

/** Everyone else's place in the document an engine has open, while it's shared. */
export function usePlaces(engine: object | null): Place[] {
  // Looked up on each change: the engine is attached after the editor first draws.
  const places = usePresence((s) => {
    const tabId = engine ? engineTabs.get(engine) : undefined
    return tabId ? s[tabId] : undefined
  })
  return useMemo(() => (places ? Object.values(places) : NO_PLACES), [places])
}
const NO_PLACES: Place[] = []

/** The relay hands these out so no two people match (src-tauri/src/collab/relay.rs, `COLORS`). */
export const COLORS = ['#e5484d', '#3e63dd', '#30a46c', '#f76b15', '#8e4ec6', '#12a594', '#d6409f', '#ad7f58']

export function colorFor(client: string) {
  let h = 0
  for (const c of client) h = (h * 31 + c.charCodeAt(0)) | 0
  return COLORS[Math.abs(h) % COLORS.length]
}

const nameOf = (peer: Peer) => peer.name || 'Someone'

/** Numbers those with the same name as they join, this copy's own first. A number stays for as long
 * as its owner is listed, here or away, and then it's free again. An agent's name has its person's
 * number: “Lee (2)’s Claude”. */
export function numbered(share: Share): Record<string, { name: string; n: number }> {
  const all = [...share.peers, ...(share.away ?? [])]
  const people = numberedAs(share, new Map(all.filter((p) => !p.agent).map((p) => [p.client, nameOf(p)])))
  const agentName = (p: Peer) => {
    const person = p.person ? people[p.person] : undefined
    const whose = `${p.owner}’s `
    return person && person.n > 1 && p.name.startsWith(whose) ? `${withNumber(person)}’s ${p.name.slice(whose.length)}` : nameOf(p)
  }
  return { ...people, ...numberedAs(share, new Map(all.filter((p) => p.agent).map((p) => [p.client, agentName(p)])), people) }
}

function numberedAs(share: Share, listed: Map<string, string>, others: Record<string, { name: string; n: number }> = {}) {
  const used = new Set([...(share.you ? [`1 ${nameOf(share.you)}`] : []), ...Object.values(others).map((o) => `${o.n} ${o.name}`)])
  const numbers: Record<string, { name: string; n: number }> = {}
  for (const [client, name] of listed) {
    const now = share.numbers?.[client]
    if (now?.name !== name || used.has(`${now.n} ${name}`)) continue
    numbers[client] = now
    used.add(`${now.n} ${name}`)
  }
  for (const [client, name] of listed) {
    if (numbers[client]) continue
    let n = 1
    while (used.has(`${n} ${name}`)) n++
    numbers[client] = { name, n }
    used.add(`${n} ${name}`)
  }
  return numbers
}

const withNumber = ({ name, n }: { name: string; n: number }) => (n > 1 ? `${name} (${n})` : name)

/** Someone's name in the list of people, told apart from others with the same: “Lee (2)”. */
export function shownName(share: Share, peer: Peer): string {
  const known = share.numbers?.[peer.client]
  return known ? withNumber(known) : nameOf(peer)
}

/** Who keeps the file of a tab following someone else's shared document, while it follows. */
export function keeperOf(tabId: string): string | null {
  const share = useCollab.getState()[tabId]
  if (share?.role !== 'guest' || (share.status !== 'live' && share.status !== 'connecting')) return null
  return share.keeper || share.peers.find((p) => p.host)?.name || 'The person sharing'
}

collabHooks.keeper = keeperOf
collabHooks.offline = (tabId) => {
  const share = useCollab.getState()[tabId]
  // Only a lost connection has a message while it's connecting.
  return share?.role === 'guest' && share.status === 'connecting' && !!share.message
}
collabHooks.inSession = (tabId) => {
  const status = useCollab.getState()[tabId]?.status
  return status === 'live' || status === 'connecting'
}
collabHooks.hosting = (tabId) => {
  const share = useCollab.getState()[tabId]
  return share?.role === 'host' && !share.private && (share.status === 'live' || share.status === 'connecting')
}
collabHooks.pauses = (tabId) => collabHooks.hosting(tabId) && !useCollab.getState()[tabId]?.unkept

/** Tabs that show a file something else changed while its sharing was paused, with the session that
 * has the shared version (`SharedVersion` in App.tsx). */
export const usePausedOffers = create<Record<string, string>>(() => ({}))

if (isTauri) {
  collabHooks.paused = async (path) => {
    // A page that was reloaded: what it shared is paused first.
    await resetNative()
    await collabHooks.handedOver(path)
    const { invoke } = await import('@tauri-apps/api/core')
    return invoke('collab_paused', { path }).then((paused) => paused === true, () => false)
  }
  collabHooks.goOn = async (tabId, path, bytes) => (await import('./session')).goOn(tabId, path, bytes)
  collabHooks.goOnApart = async (session) => (await import('./session')).goOnApart(session)
  collabHooks.goOnKept = async (id) => (await import('./session')).openKept(id)
  collabHooks.bringLeft = async () => {
    const { invoke } = await import('@tauri-apps/api/core')
    const { listen } = await import('@tauri-apps/api/event')
    // Usually there's nothing, and then no code for sharing has to load.
    const bring = async () => {
      const left = await invoke<string[] | null>('shared_kept_left', { closed: false }).catch(() => null)
      if (left?.length) await (await import('./session')).bringLeft(left)
    }
    await listen('collab-heard', () => void bring())
    await bring()
  }
}

/** For tabs that are about to stop sharing: whose last changes each waits for, once that has taken
 * long enough to show (Collecting.tsx). Nobody's: its own are on their way to the others. */
export const useCollecting = create<Record<string, { title: string; names: string[] }>>(() => ({}))

/** Runtime hooks wired by session.ts once sharing is actually loaded. */
export const collabRuntime = {
  /** Stops waiting for them, in every tab. */
  skipCollecting: () => {},
  attach: (_tabId: string, _engine: CollabEngine): (() => void) => () => {},
}

let reset: Promise<void> | null = null

/**
 * Forgets the connections and shared sessions a page loaded earlier left in Rust (a reload).
 * Called once when the page starts; sharing and joining wait for it.
 */
export function resetNative() {
  reset ??= isTauri ? import('@tauri-apps/api/core').then(({ invoke }) => invoke<void>('collab_reset')).catch(() => {}) : Promise.resolve()
  return reset
}
