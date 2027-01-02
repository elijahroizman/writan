// Sharing a Word document, presentation or workbook so others can edit it at the same time.
//
// The person who shares hosts the session: their copy stays the file on disk, saved as usual,
// and everyone else's tab holds a copy that follows it. Every copy, the host's included, sends
// its changes to the relay, which puts them in one order and sends each to everyone. The engine
// does the rest (crates/office-engine/src/collab.rs): it applies changes in that order, so the
// copies agree, and drops a change that collides with an earlier one.
//
// The relay is on the host's computer. The host's own tab reaches it over a WebSocket, and guests,
// on the network or the internet, through an encrypted iroh connection between the apps
// (transport.ts). Nothing here depends on which: a cloud relay speaking the same messages only
// changes the invite's address.

import { stripExtension } from '../lib/kinds'
import { base64ToBytes, bytesToBase64 } from '../lib/base64'
import { convertedFrom } from '../lib/oldFormats'
import { confirmDialog, isTauri, isWeb, notifyAway, readFile, showMessage } from '../lib/platform'
import { isFileKeptOut, isKeptOut, isKeptOutByHost, isSessionKeptOut, letAgentsIn, useKeptOut } from '../state/keptOut'
import { personName, useName } from '../state/name'
import { changingPassword, collabHooks, digest, diskDigest, getEditor, isLocked, recoveryHooks, sessionOf as sessionFor, useWorkspace, wakeTab } from '../state/workspace'
import { MAX_CHANGE,
  colorFor,
  collabRuntime,
  engineTabs,
  numbered,
  shownName,
  keeperOf,
  SHAREABLE,
  useArrivals,
  useLost,
  useCollab,
  useCollecting,
  usePausedOffers,
  usePresence,
  type CollabDoc,
  type CollabEngine,
  type Lost,
  type Peer,
  type Place,
  type Share,
} from './state'
import { noteAgentEdit } from './agentEdits'
import { BINARY_MAGIC } from './connect'
import { approveJoin, connect, connectP2p, findInvite, host, onHostEvents, parseCode, parseInvite, publish, removeClient, resetNative, resume, resumeApart, rotateCode, unhost, type GoneOn, type Invite, type Back, type Published, type Transport, type TransportEvents, dropOffer, followOwn, held, type Held, known, reached, readyFor, type Where } from './transport'
import { forgetShared, keepShared, movedShared, movedTo, OVER, reasonFor, sessionIn, sharedId, wayBack, type Way } from './shared'
import { loadSharedWithMe, useSharedWithMe, type SharedDocument } from '../state/sharedWithMe'
import { askForNetwork } from './network'
import { rawItems } from './rawJson'
import { BUILD } from './version'

export {
  colorFor,
  shownName,
  keeperOf,
  SHAREABLE,
  useArrivals,
  useLost,
  useCollab,
  usePresence,
  type Lost,
  type Peer,
}

let arrivals = 0

/** Shows that someone came or went, for a few seconds. Not for an agent's own copies. */
function arrive(tabId: string, peer: Peer, joined: boolean) {
  if (tabId.startsWith('agent:')) return
  const a = { id: ++arrivals, tabId, peer, joined }
  useArrivals.setState((now) => [...now.slice(-3), a], true)
  window.setTimeout(() => useArrivals.setState((now) => now.filter((x) => x.id !== a.id), true), 6500)
}

function setPlaces(tabId: string, f: (now: Record<string, Place>) => Record<string, Place> | null) {
  usePresence.setState((s) => {
    const next = f(s[tabId] ?? {})
    const { [tabId]: _old, ...rest } = s
    return next ? { ...rest, [tabId]: next } : rest
  }, true)
}

function newClient() {
  return Array.from(crypto.getRandomValues(new Uint8Array(9)), (b) => b.toString(16).padStart(2, '0')).join('')
}

const utf8 = new TextDecoder()
const toUtf8 = new TextEncoder()

/** Encodes a JSON header and raw binary snapshot payload into a `BINARY_MAGIC` envelope. */
export function encodeBinaryEnvelope(header: Record<string, unknown>, payload: Uint8Array): Uint8Array {
  const head = toUtf8.encode(JSON.stringify(header))
  const out = new Uint8Array(5 + head.byteLength + payload.byteLength)
  out[0] = BINARY_MAGIC
  new DataView(out.buffer).setUint32(1, head.byteLength, false)
  out.set(head, 5)
  out.set(payload, 5 + head.byteLength)
  return out
}

/** Decodes a `BINARY_MAGIC` envelope into its parsed JSON header and exact-sized payload slice. */
export function decodeBinaryEnvelope(frame: Uint8Array): { msg: Record<string, unknown>; text: string; payload: Uint8Array } | null {
  if (frame.byteLength < 5 || frame[0] !== BINARY_MAGIC) return null
  const headLen = new DataView(frame.buffer, frame.byteOffset, frame.byteLength).getUint32(1, false)
  if (5 + headLen > frame.byteLength) return null
  try {
    const text = utf8.decode(frame.subarray(5, 5 + headLen))
    return { msg: JSON.parse(text) as Record<string, unknown>, text, payload: frame.slice(5 + headLen) }
  } catch {
    return null
  }
}

function newLink(name: string): Link {
  const client = newClient()
  const clientKey = newClient()
  return {
    tabId: '',
    role: 'guest',
    client,
    clientKey,
    name,
    transport: null,
    token: null,
    engine: null,
    queue: [],
    welcomed: false,
    live: false,
    closed: false,
    presence: null,
    presenceTimer: null,
    invite: null,
    sent: new Map(),
    media: new Set(),
    lost: '[]',
    recovering: false,
    reconnectTimer: null,
    reconnectTries: 0,
    connection: 0,
    comings: [],
    gone: new Map(),
    seq: 0,
    queuedSeq: 0,
    h: undefined,
    path: null,
    onDisk: null,
    saves: 0,
    began: Date.now(),
    noting: new Map(),
  }
}

/** One shared tab's connection. */
interface Link {
  tabId: string
  role: 'host' | 'guest'
  client: string
  clientKey: string
  name: string
  transport: Transport | null
  /** The relay token, kept so a guest can reconnect after a drop. */
  token: string | null
  session?: string
  engine: CollabEngine | null
  /** Changes that arrived before the engine was ready, in order, with whose each is and its number. */
  queue: { data: string; client: string | null; seq: number }[]
  welcomed: boolean
  live: boolean
  closed: boolean
  /** The last presence sent, and a send waiting to go. */
  presence: string | null
  presenceTimer: number | null
  /** Where this copy connects, to let an agent join the same document. */
  invite: Invite | null
  /** Changes sent but not yet heard back from the relay, in the order they went. Replayed on reconnect. */
  sent: Map<string, string>
  /** Pictures only this copy has, by id: they were in a change that was too big (`fitted`). */
  media: Set<string>
  /** The engine's lost changes as last read (`collabLost`), to tell when they change. */
  lost: string
  /** Reconnecting after a drop: the document is still here, but nothing goes out until the relay welcomes this copy again. */
  recovering: boolean
  reconnectTimer: number | null
  reconnectTries: number
  /** Goes up for each connection attempt, so an old one's events can't close the new one. */
  connection: number
  /** Its document is being read to share it. */
  starting?: boolean
  /** For an agent's copy: which agent, and whose (the name of the person whose tab it
   * follows), sent in the hello; and that tab. */
  agent?: string
  owner?: string
  follows?: string
  /** For whoever has the session, and for the document's owner: whether the relay lets agents in, as it was told last. */
  agents?: boolean
  /** For a guest through iroh: what this app's agents join the same document with. */
  seat?: string
  /** For a guest: the document's id in Shared with me (shared.ts). */
  shared?: string
  /** For a guest in the app, whose copy is kept on this computer (src-tauri/src/collab/guests.rs):
   * whether its changes the host hasn't got are on disk, the timer that sees to it, and whether there
   * are any there. */
  unsentKept?: boolean
  unsentTimer?: number
  unsentThere?: boolean
  /** The last time they were written, or are. */
  unsentWrite?: Promise<void>
  /** How long writing them took, in ms, and whether it failed: then it isn't tried again. */
  unsentTook?: number
  unkept?: boolean
  /** Until its engine is there: what another run left unsent. */
  unsent?: Unsent | null
  /** Its sharing ended for good, or this person was removed. */
  over?: boolean
  /** For a guest: the way to the document's owner. They know this person by the seat they gave out, wherever the session
   * was meanwhile. */
  home?: Way
  /** Where the session is when it went from one computer to another, as far as this copy knows (`turns.rs`), and how
   * often it has tried since. It looks there and at the owner's in turn. */
  at?: Where
  tried?: number
  /** The seats that were refused, and where and when. This copy can have one from before, and someone else may know the right one. */
  refused?: Set<string>
  /** The last turn this copy was in the session in. It never follows an earlier one. */
  turn?: number
  /** For a guest in a browser: who could go on when whoever has the session is gone without a word, and this person's seat
   * with whoever does. The app's Writan keeps that itself (`lost.rs`). */
  next?: { turn: number; seat: string; who: string[] }
  /** That seat in each turn there was. */
  seats?: Map<number, string>
  /** Who was here when the session last went somewhere else, and until when they're only coming along. */
  along?: { clients: Set<string>; until: number }
  /** For an owner whose session is on its way back to this computer: what this tab was until it's in there. */
  asGuest?: Partial<Link>
  /** The session is on this computer now, for its owner or as its owner's: how to get into it here. */
  here?: Held
  /** It was somewhere else a moment ago, and may be here: settles once that's known. */
  coming?: Promise<unknown>
  /** The last offer to have it, by its lock, and what's done about offers, one after another. */
  offer?: string
  offering?: Promise<void>
  /** For someone whose own document someone else has: its file, and what was in it. `lost`: they went on with it while this
   * computer couldn't be reached, so its connection has to last before it's theirs again. */
  owns?: { session: string; file: [string, string] | null; lost?: boolean }
  askTimer?: number
  /** The host left, and waits for what became of the session. Nobody follows it here any more. */
  handing?: () => void
  /** The relay's number of the last change applied here, and of the last one waiting to be. */
  seq: number
  queuedSeq: number
  /** The name of the last change that came (`History` in src-tauri/src/collab/store.rs), to come back
   * with. Not from Writan 1.2 and earlier. */
  h?: string
  /** For a host whose sharing goes on: how many of the changes there were the document's file has. */
  saved?: number | null
  /** For an agent's copy: who came or went since it last heard. */
  comings: Coming[]
  /** Who was here and left, by client, so their changes can be put to names. */
  gone: Map<string, Peer>
  /** For a host sharing what only its agents were in: getting its code, once. */
  publishing?: Promise<void>
  /** For a host: the document's file as the session's file knows it; the last save there, as the
   * number of changes it has and its digest; how many saves it noted; and what waits for the relay to
   * note one, by its number. */
  path: string | null
  onDisk: { seq: number; sha: string } | null
  saves: number
  /** When it was opened or shared. */
  began: number
  noting: Map<number, () => void>
  /** Until the welcome: gives up joining, for `finish`. */
  abort?: (reason: string) => void
}

/** A guest's changes the host hasn't sent back, on top of change `seq`, named `h` (`Unsent` in guests.rs). */
interface Unsent {
  seq: number
  h: string
  /** What came after that in a history that isn't followed any more, for this copy to bring (`together`), with
   * U+001E between them. */
  brings?: string
  /** The engine's JSON, as text. */
  changes: string
}

/** Unsent changes are on disk this long after an edit, or this many times what writing them takes:
 * all of them are written each time, which can be a day's work or a big picture. */
const KEEP_AFTER = 700
const KEEP_REST = 20

/** Moving the caret sends where it is at most this often. */
const PRESENCE_EVERY = 50

const links = new Map<string, Link>()

function update(tabId: string, patch: Partial<Share>) {
  const now = useCollab.getState()[tabId]
  if (!now) return
  const next = { ...now, ...patch }
  useCollab.setState({ [tabId]: patch.peers || patch.away || patch.you ? { ...next, numbers: numbered(next) } : next })
}

/** Whether this copy's computer can have the session when its host leaves: the app keeps all of it. */
const canHost = (link: Link) => isTauri && link.role === 'guest' && !link.agent && !!link.shared && !link.unkept

/** Whether whoever has the session lets agents into it, for its relay to tell the others. The document's owner
 * says it. Someone who has it for them passes on what they said, if that's known. */
function letsAgentsIn(link: Link): boolean | undefined {
  // It can have heard that before Writan started again.
  if (link.role !== 'host' && !link.owns) return useCollab.getState()[link.tabId]?.agents ?? (isKeptOutByHost(link.tabId) ? false : undefined)
  const tab = useWorkspace.getState().tabs.find((t) => t.id === link.tabId)
  // Sharing that goes on says hello before its tab is there.
  return !(tab ? isKeptOut(tab) : isFileKeptOut(link.path) || isSessionKeptOut(link.session))
}

// What the person chose for a document they share goes for everyone's agents in it.
useKeptOut.subscribe(() => {
  for (const link of links.values()) {
    if ((link.role !== 'host' && !link.owns) || link.agents === undefined || link.closed) continue
    const on = letsAgentsIn(link)
    if (on === link.agents) continue
    link.agents = on
    link.transport?.send(JSON.stringify({ t: 'agents', on }))
    if (!on) for (const r of useCollab.getState()[link.tabId]?.waiting ?? []) if (r.agent) void letIn(link.tabId, r.request, false)
  }
})

/** Whoever shares the document a guest's tab follows lets agents into it, or doesn't. */
function heardAgents(link: Link, on: unknown) {
  // Its owner's own choice is on this computer.
  if (link.role !== 'guest' || link.agent || link.owns || typeof on !== 'boolean') return
  update(link.tabId, { agents: on })
  const { tabs } = useWorkspace.getState()
  const tab = tabs.find((t) => t.id === link.tabId)
  if (tab) letAgentsIn(tab, on, tabs, sessionFor, 'host')
}

function hello(link: Link, token: string, extra: Record<string, unknown> = {}) {
  // The color asked for, from the name so a person tends to keep theirs from one document to
  // the next; the relay gives another if someone has it. An agent asks for its own.
  const color = link.agent ? (extra.color as string) : colorFor(link.name || link.client)
  if (extra.hostKey) link.agents = letsAgentsIn(link)
  link.transport?.send(JSON.stringify({ t: 'hello', v: 1, binary: true, token, client: link.client, clientKey: link.clientKey, name: link.name, ...extra, color, ...(link.turn ? { turn: link.turn } : {}), ...(link.agent ? { agent: link.agent, owner: link.owner } : {}), ...(canHost(link) ? { canHost: true } : {}), ...(extra.hostKey ? { agents: link.agents } : {}) }))
}

/** A string's units are at most three bytes each, so most changes needn't be measured. */
const tooBig = (text: string) => text.length * 3 > MAX_CHANGE && toUtf8.encode(text).byteLength > MAX_CHANGE

/**
 * A change that's too big for the relay, which would end the connection instead of answering, or
 * one made after such a change. The engine sends every new picture with the first change that goes
 * out, whichever change it's for, and only once. So here each goes with the first change that has
 * it in it, which may be small enough. Until then only its id is kept: the document has the bytes,
 * also after the picture is taken out of it.
 *
 * If it isn't small enough, nobody would have the change but this copy, so it's taken out here
 * too: one that does nothing goes in its place, and the engine puts that where the big one was. An
 * agent's doesn't apply, so that it hears its change was lost.
 */
function fitted(link: Link, op: string): string {
  const { doc } = link.engine!
  const { id, base, steps } = JSON.parse(op) as { id: string; base: number; steps: { steps: unknown; media: { id: string }[]; extra?: unknown } }
  for (const m of steps.media) link.media.add(m.id)
  const had = `"media":${JSON.stringify(steps.media)}`
  const [before, after] = [op.slice(0, op.indexOf(had)), op.slice(op.indexOf(had) + had.length)]
  const used = [...link.media].filter((m) => new RegExp(`${m.replace(/[^\w]/g, '\\$&')}(?!\\d)`).test(before + after))
  const pictures = used.map((m) => ({ id: m, type: doc.mediaType(m) ?? '', bytes: doc.media(m) ?? new Uint8Array() }))
  // In base64, four letters for three bytes.
  if (pictures.reduce((sum, m) => sum + (m.bytes.length * 4) / 3, 0) < MAX_CHANGE) {
    // Put together from the engine's own text: its numbers can be bigger than JavaScript's.
    const text = `${before}"media":${JSON.stringify(pictures.map((m) => ({ ...m, bytes: bytesToBase64(m.bytes) })))}${after}`
    if (!tooBig(text)) {
      for (const m of used) link.media.delete(m)
      return text
    }
  }
  if (!link.agent) void showMessage(`A change to a shared document can be at most ${Math.floor(MAX_CHANGE / 1e6)} MB. This one was taken out again, so everyone still has the same document. If it’s a picture, make it smaller first.`, 'That’s too big to share')
  const extra = JSON.stringify(steps.extra ?? null).length < 1 << 20 ? steps.extra : undefined
  return JSON.stringify({ id, base, steps: { steps: link.agent ? [{ k: 'too-big' }] : [], media: [], extra } })
}

/** The change that's out with the relay, to send again. It may have moved since, past more than others keep. */
function outAgain(link: Link): Iterable<string> {
  const whole = link.engine!.doc.collabOut()
  const out = whole && tooBig(whole) ? fitted(link, whole) : whole
  const id = out && /"id":"([^"]+)"/.exec(out.slice(0, 200))?.[1]
  link.sent.clear()
  if (id) link.sent.set(id, `{"t":"op",${out.slice(1)}`)
  return link.sent.values()
}

/** Sends what changed here, then where the caret is if that changed. */
function flush(link: Link) {
  if (!link.engine || link.closed) return
  keepSoon(link)
  if (!link.live) {
    // Offline edits are staged one edit at a time. Left in the engine's outbox, they would
    // become one change on reconnect, and one conflicting edit could take the rest down with it.
    if (link.recovering) link.engine.doc.collabStage()
    return
  }
  let sent = false
  for (let op = link.engine.doc.collabTake(); op; op = link.engine.doc.collabTake()) {
    if (link.media.size || tooBig(op)) op = fitted(link, op)
    const frame = `{"t":"op",${op.slice(1)}`
    // serde_json orders the keys (`base` before `id`), and both are at the start.
    const id = /"id":"([^"]+)"/.exec(op.slice(0, 200))?.[1]
    if (id) link.sent.set(id, frame)
    link.transport?.send(frame)
    sent = true
  }
  // A change is lost when another copy's change to the same thing came first: when it comes
  // back from the relay, or when its turn to go comes.
  noteLost(link)
  // Right behind the change, so that it moves with the text. Also when it didn't move: what the others had
  // was in a document without that change, and may not have fit theirs.
  if (sent) {
    if (link.presenceTimer !== null) window.clearTimeout(link.presenceTimer)
    link.presence = null
    sendPresence(link)
  } else if (link.presenceTimer === null && !link.engine.doc.collabPending()) {
    // While something typed is still on its way, or waits to go, the caret would be ahead of it.
    link.presenceTimer = window.setTimeout(() => sendPresence(link), PRESENCE_EVERY)
  }
}

/** Has a guest's unsent changes on disk soon, so that they still go after Writan quit or crashed. */
function keepSoon(link: Link) {
  if (link.role !== 'guest' || link.agent || !link.shared || link.unkept || !isTauri || link.unsentTimer !== undefined) return
  if (!link.unsentThere && !link.engine!.doc.collabPending()) return
  link.unsentKept = false
  link.unsentTimer = window.setTimeout(() => void keepUnsent(link), Math.max(KEEP_AFTER, KEEP_REST * (link.unsentTook ?? 0)))
}

/** Has them there as they are now, after what's still being written. What fails here, crash recovery keeps,
 * as a document of the person's own. */
function keepUnsent(link: Link): Promise<void> {
  window.clearTimeout(link.unsentTimer)
  link.unsentTimer = undefined
  if (link.closed || link.unkept || !link.engine || !link.shared || !link.h || link.queue.length) return link.unsentWrite ?? Promise.resolve()
  const started = performance.now()
  const unsent: Unsent = { seq: link.seq, h: link.h, changes: link.engine.doc.collabUnsent() }
  const id = link.shared
  const read = performance.now() - started
  const write = (link.unsentWrite ?? Promise.resolve()).then(async () => {
    const none = unsent.changes === '[]'
    const writing = performance.now()
    try {
      if (!none || link.unsentThere) await (await import('@tauri-apps/api/core')).invoke('shared_kept_unsent', { id, unsent })
      link.unsentThere = !none
      link.unsentTook = read + performance.now() - writing
      // Unless there's more by now.
      link.unsentKept = link.unsentTimer === undefined && link.unsentWrite === write
    } catch (err) {
      link.unkept = true
      console.warn(String(err))
    }
  })
  link.unsentWrite = write
  return write
}
collabHooks.keepUnsent = async (tabId) => {
  const link = links.get(tabId)
  if (!link || !link.engine || link.role !== 'guest' || !isTauri) return
  link.engine.doc.collabStage()
  await keepUnsent(link)
}

/** A guest's document closed, or with `over`, the tab it's in, this person's part in its sharing did:
 * then its kept copy goes, once crash recovery has the document. */
function letGoOfKept(id: string | undefined, over?: string, written?: Promise<void>) {
  if (!id || !isTauri) return
  const open = over && useWorkspace.getState().tabs.some((t) => t.id === over)
  lettingGo = lettingGo.then(async () => {
    await written
    const missing = open ? await (await import('../lib/recoveryQuit')).keepUnsaved() : []
    const { invoke } = await import('@tauri-apps/api/core')
    await invoke('shared_kept_close', { id, forget: !!over && !missing.includes(over) })
    if (over) return
    // What this computer still has to bring from before can only be put in its copy now that no tab has that.
    const left = await invoke<string[] | null>('shared_kept_left', { closed: true }).catch(() => null)
    if (left?.length) void bringLeft(left)
  }).catch((err) => console.warn(err))
}
/** Until that's done, the document can't be opened or joined again: a new copy would go instead. */
let lettingGo: Promise<void> = Promise.resolve()

/** Shows the person the changes of theirs that someone else's beat. An agent's copy hears of its
 * own in the answer to what it did (agents/tools.ts). */
function noteLost(link: Link) {
  if (!link.engine) return
  const json = link.engine.doc.collabLost()
  if (json === link.lost) return
  link.lost = json
  if (link.agent) return
  const lost = JSON.parse(json) as Lost[]
  useLost.setState({ [link.tabId]: lost })
}

/** Puts a lost change back, as a new change of this copy's that goes to the others. */
export function restoreLost(tabId: string, id: number): boolean {
  const link = links.get(tabId)
  if (!link?.engine || !link.live) return false
  const changed = link.engine.doc.collabRestore(id)
  // The refresh tells the engine's listeners, which sends the change (`flush`) and reads the
  // lost changes again.
  link.engine.refresh()
  noteLost(link)
  return changed
}

/** Forgets a lost change without putting it back. */
export function dismissLost(tabId: string, id: number) {
  const link = links.get(tabId)
  if (link?.engine) {
    link.engine.doc.collabDismiss(id)
    noteLost(link)
  } else {
    useLost.setState((now) => ({ [tabId]: (now[tabId] ?? []).filter((l) => l.id !== id) }))
  }
}

function sendPresence(link: Link) {
  link.presenceTimer = null
  if (!link.live || !link.engine || link.closed) return
  const at = link.engine.presence()
  if (at === link.presence) return
  link.presence = at
  link.transport?.send(`{"t":"presence","data":${at}}`)
}

/** This app's agents' copies, by client, joining or joined. Here they show by their own name
 * (“Claude”); everywhere else as their person's (“Eli’s Claude”). */
const ownAgents = new Set<string>()

function peerOf(p: Record<string, unknown>): Peer {
  const client = p.client as string
  const agent = typeof p.agent === 'string' ? p.agent : undefined
  const owner = agent && typeof p.owner === 'string' && p.owner ? p.owner : undefined
  const name = owner && !ownAgents.has(client) ? `${owner}’s ${p.name as string}` : (p.name as string)
  return { client, name, color: p.color as string, host: !!p.host, ...(agent ? { agent } : {}), ...(owner ? { owner } : {}), ...(agent && typeof p.person === 'string' ? { person: p.person } : {}) }
}

/** Whose change it is: someone else can have brought it, from a history that isn't followed any more. */
function madeBy(op: Record<string, unknown>): string | null {
  const by = (op.was as { client?: unknown } | undefined)?.client ?? op.client
  return typeof by === 'string' ? by : null
}

/** Someone's place, from a presence message or a welcome's peer. */
function place(tabId: string, peer: Peer, at: unknown) {
  setPlaces(tabId, (now) => ({ ...now, [peer.client]: { peer, at, moves: (now[peer.client]?.moves ?? 0) + 1 } }))
}

/** For a person's tab: whoever `client` is, here or gone, when it's an agent, whose edits the
 * person can undo (agentEdits.ts). */
function agentBehind(link: Link, client: string | null): Peer | null {
  if (link.agent || !client || client === link.client) return null
  const peer = useCollab.getState()[link.tabId]?.peers.find((p) => p.client === client) ?? link.gone.get(client)
  return peer?.agent ? peer : null
}

/** How long `receive` goes on taking one person's changes at a time, and the most text it gives the engine at once. */
const APART_MS = 300
const AT_ONCE = 8 << 20

/** Applies changes as the relay ordered them, all at once: with all someone typed offline for an hour waiting here, one
 * after another takes minutes. Whoever keeps track of whose changes are whose (`heard`) hears after each person's, until
 * that takes too long: then they don't hear whose the rest are. An agent's copy, which has little waiting, hears after
 * each change. */
function receive(link: Link, doc: CollabDoc, ops: Link['queue'], heard?: Iterable<Applied>) {
  const until = performance.now() + APART_MS
  for (let i = 0; i < ops.length; ) {
    const { client } = ops[i]
    const apart = !!heard && (!!link.agent || performance.now() < until)
    let end = i + 1
    for (let size = ops[i].data.length; end < ops.length; end++) {
      size += ops[end].data.length
      if (size > AT_ONCE || (apart && (link.agent || ops[end].client !== client))) break
    }
    const run = ops.slice(i, end)
    i = end
    doc.collabReceiveAll(run.map((op) => op.data).join('\x1e'))
    const whose = run.every((op) => op.client === client) ? client : null
    if (heard && whose !== link.client) for (const f of heard) f(whose, run.at(-1)!.seq, ops.length - end)
  }
}

/** Goes live once the relay has welcomed this copy and its engine is open. */
function start(link: Link) {
  const engine = link.engine
  if (!engine || !link.welcomed || link.live || link.closed) return
  link.live = true
  for (const client of new Set(link.queue.map((op) => op.client))) if (agentBehind(link, client)) engine.doc.collabWatch(client!)
  receive(link, engine.doc, link.queue, appliedListeners.get(link.tabId))
  for (const op of link.queue) {
    const agent = agentBehind(link, op.client)
    if (agent) noteAgentEdit(link.tabId, agent, op.seq)
  }
  link.queue = []
  link.seq = link.queuedSeq
  // A change that was out with the relay when the connection dropped goes again, unless the
  // welcome's log already had it (the echo, not the change, was what got lost). This happens
  // before `refresh`, whose change notice sends what was typed while disconnected: that has to
  // follow these, not go twice beside them.
  if (link.recovering) for (const frame of outAgain(link)) link.transport?.send(frame)
  engine.refresh()
  link.recovering = false
  link.reconnectTries = 0
  flush(link)
  // An owner who's getting their document back is its host only now. Before, a save of its file couldn't be noted in the
  // session, and it would seem to be something else's change.
  update(link.tabId, { status: 'live', message: null, ...(link.role === 'host' ? { role: 'host', own: undefined } : {}) })
  // It's this person's own document, and they're back. A connection that was gone may soon be again.
  if (link.owns) askBack(link, link.owns.lost ? STEADY : 0)
  // Or a crash before the next edit would bring back both that copy and what's shared.
  if (link.role === 'host') recoveryHooks.shared(link.tabId)
  if (link.saved !== undefined) void tellSaved(link, link.saved)
}

/** Settles once the tab's editor is there, which is right after its engine is attached: false when the
 * link closed first. */
async function registered(link: Link): Promise<boolean> {
  while (!getEditor(link.tabId)) {
    if (link.closed) return false
    await new Promise((r) => setTimeout(r, 5))
  }
  return true
}

/** A document whose sharing goes on opened as its people first had it, and then took every change:
 * its tab can't tell which of them are in its file. */
async function tellSaved(link: Link, saved: number | null) {
  const { tabId, seq } = link
  link.saved = undefined
  if (!(await registered(link))) return
  if (saved === seq && link.seq === seq && !link.engine?.doc.collabPending()) getEditor(tabId)?.markSaved?.()
  useWorkspace.getState().markDirty(tabId, saved !== seq || link.seq !== seq || !!link.engine?.doc.collabPending())
}

/** Stops sharing on this copy: it goes on as an ordinary unsaved document. With `pause`, a host's
 * sharing goes on once the document is opened again, and a guest's copy stays on this computer. */
function finish(link: Link, status: Share['status'], message: string | null, pause = false, after?: Promise<void>) {
  if (link.closed) return
  // What was typed or arrived since it was last written.
  if (pause && link.unsentTimer !== undefined) void keepUnsent(link)
  link.closed = true
  link.live = false
  if (!link.welcomed) link.abort?.(message ?? 'Cancelled.')
  if (link.engine) {
    link.engine.collab = null
    link.engine.doc.collabStop()
  }
  link.transport?.close()
  link.transport = null
  // However the host's sharing ends, its code goes: it no longer runs out by itself.
  const hosted = link.agent ? undefined : link.here?.session ?? (link.role === 'host' ? link.session : undefined)
  if (hosted) void (after ?? Promise.resolve()).then(() => unhost(hosted, pause || link.role === 'guest'))
  window.clearTimeout(link.unsentTimer)
  if (link.role === 'guest' && !link.agent) letGoOfKept(link.shared, pause ? undefined : link.tabId, link.unsentWrite)
  if (link.presenceTimer !== null) window.clearTimeout(link.presenceTimer)
  if (link.reconnectTimer !== null) window.clearTimeout(link.reconnectTimer)
  link.presenceTimer = null
  link.reconnectTimer = null
  link.connection += 1
  links.delete(link.tabId)
  stopping.delete(link.tabId)
  setPlaces(link.tabId, () => null)
  // A copy that's stopped following can't put anything back.
  if (useLost.getState()[link.tabId]) useLost.setState(({ [link.tabId]: _gone, ...rest }) => rest, true)
  update(link.tabId, { status, message, peers: [], waiting: [] })
  if (link.agent) {
    agentLinks.delete(link)
    ownAgents.delete(link.client)
    if (link.follows) closeIfNoAgents(link.follows)
    return
  }
  // The agents that joined through this tab leave with it: a guest who leaves takes theirs along,
  // waiting to be let in or not.
  for (const agent of [...agentLinks]) {
    if (agent.follows !== link.tabId) continue
    agent.transport?.send(JSON.stringify({ t: 'bye' }))
    finish(agent, 'ended', 'The document isn’t shared here any more.')
  }
}

/** This app's agents' copies, joining or joined. */
const agentLinks = new Set<Link>()

/** A tab shared with this computer's agents only ends when the last of them leaves. */
function closeIfNoAgents(tabId: string) {
  if (!useCollab.getState()[tabId]?.private || links.get(tabId)?.publishing) return
  if ([...agentLinks].some((l) => l.follows === tabId && !l.closed)) return
  stop(tabId)
}

/** The host removed this copy. The tab stays, with everything that's in it, sent or not. */
function removed(link: Link) {
  if (link.closed) return
  finishTyping(link.tabId)
  link.engine?.doc.collabStage()
  const pending = link.engine?.doc.collabPending()
  const refused = getEditor(link.tabId)?.refuses?.() ? ' What you’re typing in a cell didn’t reach the others, because the cell doesn’t allow it.' : ''
  over(link)
  finish(link, 'ended', `${keeperOf(link.tabId) ?? 'The person sharing'} removed you from this document${pending ? ', and your last changes didn’t reach the others' : ''}.${refused} This copy is yours now; ${isWeb ? 'download' : 'save'} a copy to keep it.`)
}

/** The host stopped sharing, now or while this copy was away. Theirs can have changes this one is `missing`. */
function stopped(link: Link, missing = false) {
  if (link.closed) return
  finishTyping(link.tabId)
  link.engine?.doc.collabStage()
  const host = keeperOf(link.tabId) ?? 'the person sharing'
  over(link)
  const pending = link.engine?.doc.collabPending()
  const refused = getEditor(link.tabId)?.refuses?.() ? ` What you’re typing in a cell didn’t reach ${host}, because the cell doesn’t allow it.` : ''
  const without = missing ? ` The last changes ${host} made aren’t in this copy.` : ''
  finish(link, 'ended', `Sharing has stopped${pending ? `, and your last changes didn’t reach ${host}` : ''}.${refused}${without} This copy is yours now; ${isWeb ? 'download' : 'save'} a copy to keep ${pending && !missing ? 'them' : 'it'}.`)
}

const ERRORS: Record<string, string> = {
  'bad-token': 'This invite isn’t valid any more. Ask for a new code.',
  'no-session': 'This document isn’t being shared any more.',
  'not-ready': 'This document isn’t being shared any more.',
  'resync-required': 'The person sharing no longer has everything that’s in this copy.',
  paused: 'The person sharing doesn’t have this document open right now.',
  version: 'The person sharing has a different version of Writan.',
  'no-agents': 'The person sharing doesn’t let agents into this document.',
}

function onMessage(link: Link, data: string, opened?: (snapshot: { bytes: Uint8Array; name: string; kind: string }) => string | null) {
  if (link.handing) {
    // Changes and carets can be many, or big.
    if (!/^\{"t":"(op|presence)"/.test(data) && ['moved', 'paused', 'end'].includes((JSON.parse(data) as { t: string }).t)) link.handing()
    return
  }
  let msg: Record<string, unknown>
  try {
    msg = JSON.parse(data)
  } catch {
    return
  }
  handleMessage(link, msg, data, opened)
}

function onBinary(link: Link, frame: Uint8Array, opened?: (snapshot: { bytes: Uint8Array; name: string; kind: string }) => string | null) {
  const decoded = decodeBinaryEnvelope(frame)
  if (!decoded) return
  handleMessage(link, decoded.msg, decoded.text, opened, decoded.payload)
}

function handleMessage(
  link: Link,
  msg: Record<string, unknown>,
  rawData: string,
  opened?: (snapshot: { bytes: Uint8Array; name: string; kind: string }) => string | null,
  binaryPayload?: Uint8Array,
) {
  switch (msg.t) {
    case 'welcome': {
      const turn = (msg.turn as number | undefined) ?? 0
      const went = !opened && link.turn !== undefined && link.turn !== turn
      link.turn = turn
      if (link.at && link.at.to === link.invite?.url) link.at = { ...link.at, turn: Math.max(turn, link.at.turn) }
      // An offer from before never counted, or this wouldn't be who has it.
      if (link.offer) forget(link, link.offer)
      const raw = msg.peers as Record<string, unknown>[]
      const peers = raw.map(peerOf)
      // An older relay doesn't hand out colors; then this copy keeps the one it asked for.
      const you: Peer = { client: link.client, name: link.name, color: (msg.color as string) || colorFor(link.name || link.client), host: link.role === 'host' }
      if (opened) {
        const session = msg.session as { name: string; kind: string }
        const bytes = binaryPayload ?? base64ToBytes(msg.snapshot as string)
        const tabId = opened({ bytes, name: session.name, kind: session.kind })
        if (!tabId) return finish(link, 'disconnected', 'Writan can’t open this kind of document.')
        link.tabId = tabId
        links.set(tabId, link)
        // A host whose sharing goes on is a newcomer too, but has shown as sharing from the start.
        if (link.role === 'host') update(tabId, { peers, you })
        else {
          useCollab.setState({ [tabId]: { role: 'guest', status: 'connecting', you, invite: null, code: null, addresses: [], peers, message: null } })
          update(tabId, { peers })
        }
        } else {
        // Someone went on without whoever had it.
        if (went && !(link.along && Date.now() < link.along.until)) comeAlong(link, (p) => p.host && !peers.some((now) => now.client === p.client))
        update(link.tabId, { peers, you })
      }
      heardAgents(link, msg.agents)
      if (link.owns) {
        // Whoever has it for its owner may not have heard what they chose since.
        link.agents = letsAgentsIn(link)
        if (link.agents !== (msg.agents ?? true)) link.transport?.send(JSON.stringify({ t: 'agents', on: link.agents }))
      }
      raw.forEach((p, i) => p.presence != null && place(link.tabId, peers[i], p.presence))
      // Who left before this copy came, for the changes they made (Writan after 0.15.3).
      if (Array.isArray(msg.gone)) for (const g of msg.gone as Record<string, unknown>[]) if (typeof g.client === 'string' && typeof g.name === 'string') link.gone.set(g.client, peerOf({ ...g, color: '' }))
      if (opened && link.role === 'host') {
        const removed = new Set((Array.isArray(msg.gone) ? (msg.gone as Record<string, unknown>[]) : []).filter((g) => g.removed).map((g) => g.client))
        setAway(link, () => letInBefore(link).filter((p) => !removed.has(p.client)))
      }
      // On a reconnect the welcome carries only ops past what this copy already applied or queued.
      // Preserve any ops queued before `attach` so a pre-attach drop never replays earlier history.
      const ops = msg.ops as Record<string, unknown>[]
      for (const op of ops) if (op.client === link.client && typeof op.id === 'string') link.sent.delete(op.id)
      const seenSeq = Math.max(link.seq, link.queuedSeq)
      const texts = ops.length ? rawItems(rawData, 'ops') : []
      const fresh = ops
        .map((op, i) => ({ data: texts[i], client: madeBy(op), seq: Number(op.seq) || 0 }))
        .filter((op) => opened || op.seq > seenSeq)
      if (opened) link.queue = fresh
      else for (const op of fresh) link.queue.push(op)
      link.queuedSeq = Math.max(link.queuedSeq, Number(msg.seq) || 0)
      link.h = msg.h as string | undefined
      link.welcomed = true
      const kept = link.asGuest?.shared
      link.asGuest = undefined
      start(link)
      if (kept) {
        letGoOnceSent(link, kept)
        void giveCode(link)
      }
      if (canHost(link) && !link.here) void sayWhere(link)
      return
    }
    case 'op':
      link.h = msg.h as string | undefined
      if (msg.client === link.client && typeof msg.id === 'string') link.sent.delete(msg.id)
      if (msg.client !== link.client) for (const f of changeListeners.get(link.tabId) ?? []) f(msg.client as string)
      if (stopping.has(link.tabId)) stopping.get(link.tabId)!.heard = Date.now()
      if (!link.live || !link.engine) {
        link.queue.push({ data: rawData, client: madeBy(msg), seq: Number(msg.seq) || 0 })
        link.queuedSeq = Number(msg.seq) || link.queuedSeq
        return
      }
      const by = madeBy(msg)
      const agent = agentBehind(link, by)
      if (agent) link.engine.doc.collabWatch(agent.client)
      if (link.engine.doc.collabReceive(rawData)) link.engine.refresh()
      link.seq = Number(msg.seq) || link.seq
      if (agent) noteAgentEdit(link.tabId, agent, link.seq)
      if (by !== link.client) for (const f of appliedListeners.get(link.tabId) ?? []) f(by, link.seq, 0)
      // The next change made here goes once the last one is back.
      flush(link)
      return
    case 'known':
      // Someone else brought this change first. That came before this, and then it isn't here to send any more. If it
      // is, something is wrong with what it's called, and nothing made here would ever go.
      link.sent.delete(msg.id as string)
      if (link.engine?.doc.collabOut()?.includes(`"id":"${msg.id as string}"`)) {
        if (link.role === 'guest') return void apart(link)
        return finish(link, 'disconnected', ERRORS['bad-message'] ?? 'Something went wrong with sharing.', true)
      }
      flush(link)
      return
    case 'join': {
      const peers = useCollab.getState()[link.tabId]?.peers ?? []
      const peer = peerOf(msg)
      // Someone already here is renamed (the host who shared what only their agents were in).
      const known = peers.some((p) => p.client === peer.client)
      const along = !!link.along && link.along.clients.delete(peer.client) && Date.now() < link.along.until
      update(link.tabId, { peers: known ? peers.map((p) => (p.client === peer.client ? peer : p)) : [...peers, peer] })
      if (known) setPlaces(link.tabId, (now) => (now[peer.client] ? { ...now, [peer.client]: { ...now[peer.client], peer } } : now))
      else {
        if (!along) arrive(link.tabId, peer, true)
        link.gone.delete(peer.client)
        setAway(link, (away) => away.filter((p) => p.client !== peer.client))
        came(link, peer, true)
      }
      // Someone new hasn't seen where this copy is.
      link.presence = null
      if (link.live && link.presenceTimer === null) link.presenceTimer = window.setTimeout(() => sendPresence(link), 0)
      return
    }
    case 'leave': {
      const peers = useCollab.getState()[link.tabId]?.peers ?? []
      const gone = peers.find((p) => p.client === msg.client)
      // Listed as away first, so that they keep their number (`numbered`). An agent joins again with
      // its person's seat, so they're who to remove.
      if (gone && !gone.agent) setAway(link, (away) => [...away, gone].slice(-MAX_AWAY))
      update(link.tabId, { peers: peers.filter((p) => p.client !== msg.client) })
      if (gone) {
        arrive(link.tabId, gone, false)
        link.gone.set(gone.client, gone)
        came(link, gone, false)
      }
      setPlaces(link.tabId, (now) => {
        const { [msg.client as string]: _gone, ...rest } = now
        return rest
      })
      return
    }
    case 'presence': {
      const peer = useCollab.getState()[link.tabId]?.peers.find((p) => p.client === msg.client)
      if (peer) place(link.tabId, peer, msg.data)
      return
    }
    case 'closing':
      void sayWhenSettled(link)
      return
    case 'settled':
    case 'held': {
      const c = stopping.get(link.tabId)
      if (!c) return
      c.heard = Date.now()
      if (msg.t === 'held') c.held = true
      else c.left.delete(msg.client as string)
      return
    }
    case 'removed': {
      const clients = new Set(msg.clients as string[])
      setAway(link, (away) => away.filter((p) => !clients.has(p.client)))
      return
    }
    case 'agents':
      heardAgents(link, msg.on)
      return
    case 'noted':
      link.noting.get(msg.id as number)?.()
      return
    case 'unkept':
      update(link.tabId, { unkept: msg.why as Share['unkept'] })
      return
    case 'kept':
      update(link.tabId, { unkept: undefined })
      return
    case 'offer':
      link.offer = msg.lock as string
      link.offering = offered(link, rawData, link.offer, link.offering)
      return
    case 'void':
      forget(link, msg.lock as string)
      if (link.owns) askBack(link, ASK_AGAIN)
      return
    case 'moved':
      return link.role === 'host' ? void overtaken(link, msg as unknown as Where) : moved(link, msg as unknown as Where)
    case 'next':
      if (!isWeb) return
      link.next = msg as unknown as NonNullable<Link['next']>
      ;(link.seats ??= new Map()).set(link.next.turn, link.next.seat)
      return
    case 'paused':
      // An agent's copy doesn't come back by itself.
      if (link.agent) return finish(link, 'ended', 'The person sharing closed the document.')
      if (link.asGuest) return isNotBack(link)
      if (link.role === 'host') return finish(link, 'disconnected', 'Sharing is paused until you open the document again.', true)
      finishTyping(link.tabId)
      lostTransport(link, 'The person sharing closed the document.')
      return waitForHost(link)
    case 'end': {
      // An agent's copy that just left can still hear it, and its document is freed by then.
      if (link.closed || distrusts(link)) return
      // The tab stays, with a bar that says so and offers to save it (App.tsx, web/WebApp.tsx).
      if (msg.reason === 'removed') return removed(link)
      return stopped(link, !!msg.missing)
    }
    case 'error': {
      const code = msg.code as string
      if (code === 'bad-message' && link.welcomed) return
      if ((code === 'removed' || code === 'no-session') && distrusts(link)) return
      if (code === 'removed' && link.recovering) return removed(link)
      // It hangs up next, which has this copy try again.
      if (code === 'paused' && link.recovering) return link.asGuest ? isNotBack(link) : waitForHost(link)
      if (code === 'resync-required' && link.recovering) {
        // The tab has something that its own computer's session doesn't: it brings that as the guest it was.
        if (link.asGuest) Object.assign(link, link.asGuest)
        return void together(link, msg.names)
      }
      if (code === 'no-session' && link.recovering) return stopped(link)
      if (OVER.includes(code)) over(link)
      return finish(link, 'disconnected', ERRORS[code] ?? (msg.message as string) ?? 'Something went wrong with sharing.')
    }
  }
}

/** Someone came into or left a document an agent's copy is in. */
export interface Coming {
  peer: Peer
  joined: boolean
  /** When (Unix ms). */
  at: number
}

/** Heard when someone comes or goes, by an agent copy's id. */
const comingListeners = new Map<string, Set<(c: Coming) => void>>()

/** For an agent's copy: someone came or went, to tell its agent with its next answer. */
function came(link: Link, peer: Peer, joined: boolean) {
  if (!link.agent || !link.live) return
  const c = { peer, joined, at: Date.now() }
  link.comings.push(c)
  if (link.comings.length > 50) link.comings.splice(0, link.comings.length - 50)
  for (const f of comingListeners.get(link.tabId) ?? []) f(c)
}

/** Calls `f` each time someone comes into or leaves the document of agent's copy `id`. Returns the undo. */
export function onComing(id: string, f: (c: Coming) => void): () => void {
  const set = comingListeners.get(id) ?? new Set()
  set.add(f)
  comingListeners.set(id, set)
  return () => {
    set.delete(f)
    if (!set.size) comingListeners.delete(id)
  }
}

/** Who came or went since an agent's copy `id` last heard; `take` marks them heard. */
export function comings(id: string, take = false): Coming[] {
  const link = links.get(id)
  if (!link) return []
  const out = link.comings
  if (take) link.comings = []
  return out
}

/** The name of whoever has client id `client` in shared document `id`, here or gone; null if nobody knows. */
export function nameOf(id: string, client: string): string | null {
  const link = links.get(id)
  const share = useCollab.getState()[id]
  return share?.peers.find((p) => p.client === client)?.name ?? link?.gone.get(client)?.name ?? null
}

/** Whose change was applied, null for several people's at once, the relay's number for the last of them, and how many are
 * still to be applied. */
export type Applied = (client: string | null, seq: number, left: number) => void

/** Heard after someone else's change is applied, by a shared document's id. */
const appliedListeners = new Map<string, Set<Applied>>()

/**
 * Calls `f` after a change someone else made has been applied to document `id`. After a while without a connection, and
 * for the changes from before this copy joined, that can be many at once (`receive`). Returns the undo.
 */
export function onApplied(id: string, f: Applied): () => void {
  const set = appliedListeners.get(id) ?? new Set()
  set.add(f)
  appliedListeners.set(id, set)
  return () => {
    set.delete(f)
    if (!set.size) appliedListeners.delete(id)
  }
}

/** The engine of a shared tab or agent's copy, once it's open. */
export function engineOf(id: string): CollabEngine | null {
  return links.get(id)?.engine ?? null
}

/** The relay's client id of a shared tab or agent's copy, while it's shared. */
export function clientOf(id: string): string | null {
  return links.get(id)?.client ?? null
}

/** The relay's number of the last change a shared tab or agent's copy has applied; -1 if it isn't shared. */
export function appliedSeq(id: string): number {
  return links.get(id)?.seq ?? -1
}

/** The tab sharing `session`. */
function hostTab(session: string): string | null {
  for (const [tabId, link] of links) if (link.role === 'host' && link.session === session && !link.closed) return tabId
  return null
}

onHostEvents({
  joinRequest(req) {
    const tabId = hostTab(req.session)
    const now = tabId ? useCollab.getState()[tabId] : null
    if (!tabId || !now) return
    if (req.agent && req.waiting && links.get(tabId)?.agents === false) return void letIn(tabId, req.request, false)
    const others = (now.waiting ?? []).filter((r) => r.request !== req.request)
    update(tabId, { waiting: req.waiting ? [...others, req] : others })
    if (req.waiting && others.length === (now.waiting ?? []).length) void notifyAway(`${req.name} wants to join`, useWorkspace.getState().tabs.find((t) => t.id === tabId)?.title ?? 'Your shared document')
  },
  heardOf,
})

/** Gives a shared tab a new code; the old one stops working. One that works on the network only makes
 * way for one that works anywhere, if that can be had now. */
export async function newCode(tabId: string): Promise<void> {
  const link = links.get(tabId)
  if (!link || link.role !== 'host' || !link.session || !link.invite) return
  if (useCollab.getState()[tabId]?.internet) {
    const { code } = await rotateCode(link.session)
    return update(tabId, { code, message: null })
  }
  const p = await publish(link.session, link.invite)
  if (!link.closed) update(tabId, { ...shown(p), message: null })
}

/** How many people who aren't here the host's panel lists. */
const MAX_AWAY = 100

function setAway(link: Link, f: (away: Peer[]) => Peer[]) {
  if (link.role === 'host') update(link.tabId, { away: f(useCollab.getState()[link.tabId]?.away ?? []) })
}

/** For a host whose sharing goes on: the people it let in before, who can come back. */
function letInBefore(link: Link): Peer[] {
  const here = new Set((useCollab.getState()[link.tabId]?.peers ?? []).map((p) => p.client))
  const people = [...link.gone.values()].filter((p) => !p.agent && !p.host && !here.has(p.client))
  return people.map((p) => ({ ...p, color: p.color || colorFor(p.name || p.client) })).slice(-MAX_AWAY)
}

/** Whether the host can remove a peer: anyone but the agents on this computer. Not in a browser, whose
 * relay is for development and has no codes to change; browser tests turn it on. */
export const canRemove = (peer: Peer) => (isTauri || (!!import.meta.env.VITE_TEST_HOOKS && localStorage.getItem('workspace.collabRemove') === '1')) && !ownAgents.has(peer.client)

/**
 * The host removes someone, here or not, and their agents with them. An agent's place goes with its
 * person's. They're told, and keep their copy. To come back they need the new code this gets, and
 * to be let in.
 */
export async function removeGuest(tabId: string, peer: Peer): Promise<void> {
  const link = links.get(tabId)
  if (!link || link.role !== 'host' || !link.session) return
  if (!isTauri) return void link.transport?.send(JSON.stringify({ t: 'remove', client: peer.client }))
  const { code, codeError } = await removeClient(link.session, peer.client)
  if (code) update(tabId, { code })
  if (codeError) throw new Error(`They were removed, and the old code doesn’t work any more. Writan couldn’t get a new one (${codeError}).`)
}

/** Lets someone waiting into a shared tab, or doesn't. */
export async function letIn(tabId: string, request: string, allow: boolean): Promise<void> {
  const now = useCollab.getState()[tabId]
  if (now?.waiting) update(tabId, { waiting: now.waiting.filter((r) => r.request !== request) })
  // They may have stopped waiting already; then there's nothing to answer.
  await approveJoin(request, allow).catch(() => {})
}

/** What the host's panel shows about how people join. */
function shown(p: Published): Partial<Share> {
  return { invite: p.invite, code: p.code, addresses: p.addresses, internet: p.internet, internetError: p.internetError }
}

/**
 * Shares a tab's document: in the app, with anyone who has the code, who waits to be let in;
 * in a browser, through the relay. A document this computer's agents are in already
 * gets a code, and they stay.
 */
export async function share(tabId: string, name: string): Promise<void> {
  const link = links.get(tabId)
  // Asked again while it gets its code (Enter pressed twice): the same code.
  if (link?.publishing) return link.publishing
  if (link?.role === 'host' && useCollab.getState()[tabId]?.private) {
    // It stays open while it gets its code, even if the last agent leaves meanwhile.
    link.publishing = (async () => {
      try {
        await opened(link)
        const p = await publish(link.session!, link.invite!)
        if (link.closed) {
          // Stopped meanwhile: the code it just got goes too.
          void unhost(link.session!)
          throw new Error('Sharing was stopped.')
        }
        update(tabId, { ...shown(p), private: false, waiting: [], message: null })
      } finally {
        link.publishing = undefined
        closeIfNoAgents(tabId)
      }
    })()
    return link.publishing
  }
  await startHosting(tabId, name, false)
}

/** This copy takes the person's name, and their agents become theirs by it. */
function rename(link: Link, name: string) {
  link.name = name
  link.transport?.send(JSON.stringify({ t: 'rename', name }))
  const you = useCollab.getState()[link.tabId]?.you
  if (you) update(link.tabId, { you: { ...you, name } })
  for (const agent of agentLinks) {
    if (agent.follows !== link.tabId || agent.closed) continue
    agent.owner = name
    agent.transport?.send(JSON.stringify({ t: 'rename', name: agent.name, owner: name }))
  }
}

// A name given or changed while documents are shared shows to the others right away.
useName.subscribe(({ name }) => {
  if (!name) return
  for (const link of links.values()) if (!link.agent && !link.closed && link.name !== name) rename(link, name)
})

/** A session's document is kept in a log on this computer (src-tauri/src/collab/store.rs), which has no password. */
const HAS_PASSWORD = 'It has a password. Documents with one can’t be shared or opened to AI agents.'
const OLD_FORMAT = 'Save this older file in a newer format to share it.'

/** How long agents wait for a document to open to them. */
const OPENING = 15_000

/**
 * Lets this computer's agents into a tab's document that isn't shared: a session with no code,
 * which only they join, until Share gives it one. Resolves once they can join.
 */
export async function openToAgents(tabId: string): Promise<void> {
  const until = Date.now() + OPENING
  // A tab nobody has looked at yet loads its editor in the background first.
  if (!getEditor(tabId)) wakeTab(tabId)
  while (!getEditor(tabId) && Date.now() < until) {
    const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
    if (!tab) break
    if (isLocked(tab)) throw new Error(HAS_PASSWORD)
    await new Promise((r) => setTimeout(r, 25))
  }
  if (!links.has(tabId)) await startHosting(tabId, personName() || 'The person sharing', true)
  const link = links.get(tabId)
  if (!link) throw new Error(getEditor(tabId) ? 'Writan can’t open this document to agents.' : 'The document didn’t open in time.')
  await opened(link, until)
}

/** Waits for a session's relay to have the document, so others can join it. */
async function opened(link: Link, until = Date.now() + OPENING) {
  while (!link.closed && !link.welcomed && Date.now() < until) await new Promise((r) => setTimeout(r, 25))
  if (link.closed) throw new Error(useCollab.getState()[link.tabId]?.message ?? 'The document closed.')
  if (!link.welcomed) throw new Error('Opening the document took too long.')
}

/** Starts a tab's session. A `private` one is for this computer's agents only (`openToAgents`). */
async function startHosting(tabId: string, name: string, isPrivate: boolean): Promise<void> {
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  if (tab && (tab.password !== undefined || isLocked(tab) || changingPassword.has(tabId))) throw new Error(HAS_PASSWORD)
  if (!tab || !getEditor(tabId) || !SHAREABLE.has(tab.kind) || links.has(tabId)) return
  const link: Link = { ...newLink(name), tabId, role: 'host' }
  links.set(tabId, link)
  useCollab.setState({ [tabId]: { role: 'host', status: 'connecting', you: null, invite: null, code: null, addresses: [], peers: [], message: null, private: isPrivate } })
  const title = `${tab.title}.${tab.kind}`
  try {
    const hosting = await host(title, tab.kind, isPrivate)
    link.session = hosting.session
    link.invite = hosting.local
    update(tabId, { ...(hosting.published ? shown(hosting.published) : {}), waiting: [] })
    // Everyone starts from these bytes, the host too: reloading makes the host's document what
    // the others read from them. Taken last, and again if the document changed while they were
    // written (Word adds its comments asynchronously), so nothing typed is lost.
    let bytes: Uint8Array | null = null
    let unsaved = false
    let file: Record<string, unknown> = {}
    for (let tries = 0; !bytes; tries++) {
      const editor = getEditor(tabId)
      if (link.closed || !editor) throw new Error('The tab closed before sharing started.')
      if (tries === 5) throw new Error('The document kept changing. Try sharing again.')
      const now = useWorkspace.getState().tabs.find((t) => t.id === tabId)
      // One converted from an older format has no file of its own until it's saved. Agents alone can
      // do without.
      if (!isPrivate && now?.path && convertedFrom(now) && !(await useWorkspace.getState().save(tabId))) throw new Error(OLD_FORMAT)
      link.starting = true
      // Everyone starts from what's there, saved or not, and it stays unsaved.
      const { path, dirty } = useWorkspace.getState().tabs.find((t) => t.id === tabId) ?? {}
      unsaved = !!dirty
      // For the session's file (src-tauri/src/collab/store.rs): where the document is saved, and
      // what's there.
      link.path = path ?? null
      const sha = path ? await diskDigest(tabId) : null
      link.onDisk = sha ? { seq: 0, sha } : null
      file = path ? { path, sha, unsaved } : {}
      editor.prepareSave?.()
      const revision = editor.getRevision?.()
      const written = await editor.getBytes()
      if (getEditor(tabId) === editor && editor.getRevision?.() === revision) bytes = written
    }
    if (link.closed) throw new Error('Sharing was stopped.')
    useWorkspace.getState().reloadBytes(tabId, bytes, unsaved)
    const transport = await connect(hosting.local.url, {
      message: (data) => onMessage(link, data),
      binary: (frame) => onBinary(link, frame),
      closed: (reason) => finish(link, 'disconnected', `Sharing stopped: ${reason}`, true),
    })
    if (link.closed) {
      transport.close()
      return
    }
    link.transport = transport
    if (isTauri) {
      // Desktop hosts always connect to their own built-in local relay, which speaks binary envelopes.
      const color = colorFor(link.name || link.client)
      link.agents = letsAgentsIn(link)
      transport.send(
        encodeBinaryEnvelope(
          {
            t: 'hello',
            v: 1,
            binary: true,
            token: hosting.local.token,
            client: link.client,
            clientKey: link.clientKey,
            name: link.name,
            color,
            hostKey: hosting.hostKey,
            agents: link.agents,
            snapshot: { name: title, kind: tab.kind, file: { ...file, ...BUILD } },
          },
          bytes,
        ),
      )
    } else {
      // Browser dev/test hosts may connect to an external or legacy relay that only accepts text hellos.
      hello(link, hosting.local.token, { hostKey: hosting.hostKey, snapshot: { name: title, kind: tab.kind, bytes: bytesToBase64(bytes), file: { ...file, ...BUILD } } })
    }
  } catch (err) {
    if (link.session) void unhost(link.session)
    if (link.closed) return
    finish(link, 'disconnected', String((err as Error)?.message ?? err))
    throw err
  }
}

/**
 * A tab is opening the document at `path`, whose file has `bytes`. Goes on with its sharing, if that
 * was paused: returns the bytes everyone started from, for the tab to open instead. Its engine then
 * takes every change since (`attach`). Null when it opens as it is, not shared.
 */
export async function goOn(tabId: string, path: string, bytes: Uint8Array): Promise<Uint8Array | null> {
  try {
    const sha = await digest(bytes)
    const again = async (retries: number): Promise<Uint8Array | null> => {
      const on = await resume(path, sha)
      if (!on) return null
      if (on.state === 'changed') {
        usePausedOffers.setState({ [tabId]: on.session })
        return null
      }
      if (on.state === 'moved') return followOwnDocument(on, [path, sha], () => tabId)
      try {
        return (await hostAgain(on, [path, sha], () => tabId)).bytes
      } catch (err) {
        // The others can have gone on without this computer, which it only hears once it's back.
        if (!retries) throw err
        return again(retries - 1)
      }
    }
    return await again(1)
  } catch (err) {
    const { title = '' } = useWorkspace.getState().tabs.find((t) => t.id === tabId) ?? {}
    void showMessage(`${String((err as Error)?.message ?? err)} The document opens as it was last saved.`, `Couldn’t go on sharing “${title}”`)
    return null
  }
}

/** Opens this person's own document from what Writan kept, and follows it at whoever has it now, to get it back. */
async function followOwnDocument(on: GoneOn & { state: 'moved' }, file: [string, string] | null, open: (doc: Opened) => string | null): Promise<Uint8Array | null> {
  const id = `own/${on.session}`
  const link: Link = { ...newLink(personName() || 'The person sharing'), shared: id, owns: { session: on.session, file }, at: on.at.seat ? on.at : undefined, seat: on.at.seat, invite: { url: on.at.to, token: '', p2p: true }, recovering: true }
  await followOwn(on.session, { id, client: link.client, clientKey: link.clientKey, ...BUILD })
  const { invoke } = await import('@tauri-apps/api/core')
  const kept = decodeBinaryEnvelope(new Uint8Array(await invoke<ArrayBuffer>('shared_kept_open', { id })))
  if (!kept) return null
  const msg = kept.msg as { session: { name: string; kind: string }; seq: number; h: string; client: string; clientKey: string; unsent: Unsent | null }
  const tabId = open({ bytes: kept.payload, ...msg.session })
  if (!tabId) return null
  Object.assign(link, { tabId, client: msg.client, clientKey: msg.clientKey, h: msg.h, queuedSeq: msg.seq, unsent: msg.unsent })
  const ops = (kept.msg.ops as unknown[]).length ? rawItems(kept.text, 'ops') : []
  link.queue = ops.map((data, i) => ({ data, client: null, seq: i + 1 }))
  links.set(tabId, link)
  const name = on.at.name || 'Someone'
  const you: Peer = { client: link.client, name: link.name, color: colorFor(link.name || link.client) }
  useCollab.setState({ [tabId]: { role: 'guest', status: 'connecting', you, invite: null, code: null, addresses: [], peers: [{ client: '', name, color: colorFor(name), host: true }], message: `Getting the latest changes from ${name}…`, own: true } })
  return kept.payload
}

/** Goes on with a paused session in a tab of its own, which has no file until it's saved: its own has
 * something else in it now, or is gone. Returns the tab's id. */
export async function goOnApart(session: string): Promise<string | null> {
  try {
    const on = await resumeApart(session)
    let tabId: string | null = null
    if (on.state === 'moved') await followOwnDocument(on, null, ({ bytes, name, kind }) => (tabId = useWorkspace.getState().openUnsaved(bytes, `${stripExtension(name)}.${kind}`)))
    if (on.state !== 'shared') {
      if (tabId) wakeTab(tabId)
      return tabId
    }
    // One that never had a file has nothing to be told apart from.
    const which = on.hasFile ? ' (shared version)' : ''
    await hostAgain(on, null, ({ bytes, name, kind }) => (tabId = useWorkspace.getState().openUnsaved(bytes, `${stripExtension(name)}${which}.${kind}`)))
    for (const [id, offered] of Object.entries(usePausedOffers.getState())) if (offered === session) forgetOffer(id)
    if (tabId) wakeTab(tabId)
    return tabId
  } catch (err) {
    void showMessage(String((err as Error)?.message ?? err), 'Couldn’t open the shared version')
    return null
  }
}

/** A tab's file isn't offered the shared version any more: that's open, or the tab is closed. */
export function forgetOffer(tabId: string) {
  usePausedOffers.setState(({ [tabId]: _gone, ...rest }) => rest, true)
}

/** Follows a session of this computer's again as its host. `open` gives the tab it's in, once the
 * relay sent the document. */
async function hostAgain(on: GoneOn & { state: 'shared' }, file: [string, string] | null, open: (doc: Opened) => string | null): Promise<Opened> {
  const link: Link = { ...newLink(personName() || 'The person sharing'), role: 'host', session: on.session, path: file?.[0] ?? null, onDisk: file && { seq: on.saved ?? 0, sha: file[1] }, saved: on.saved, invite: { url: on.localUrl, token: on.token } }
  const doc = await new Promise<Opened>((resolve, reject) => {
    const opened = (doc: Opened) => {
      const tabId = open(doc)
      if (tabId) useCollab.setState({ [tabId]: { role: 'host', status: 'connecting', you: null, invite: null, code: null, addresses: [], peers: [], message: null } })
      resolve(doc)
      return tabId
    }
    let first = true
    const take = (f: (opened?: (doc: Opened) => string | null) => void) => {
      const now = first
      first = false
      f(now ? opened : undefined)
    }
    link.abort = (reason) => reject(new Error(reason))
    connect(on.localUrl, {
      message: (data) => take((opened) => onMessage(link, data, opened)),
      binary: (frame) => take((opened) => onBinary(link, frame, opened)),
      closed: (reason) => finish(link, 'disconnected', `Sharing stopped: ${reason}`, true),
    }).then((transport) => {
      if (link.closed) return transport.close()
      link.transport = transport
      hello(link, on.token, { hostKey: on.hostKey })
    }, reject)
  }).catch((err) => {
    // Its people go on waiting, and the next try may work.
    if (!link.closed) finish(link, 'disconnected', null, true)
    throw err
  })
  // The document needn't wait for its code, and people who were let in don't need one.
  void giveCode(link)
  return doc
}

async function giveCode(link: Link) {
  await askForNetwork()
  try {
    const p = await publish(link.session!, link.invite!)
    if (!link.closed && link.role === 'host') update(link.tabId, { ...shown(p), waiting: useCollab.getState()[link.tabId]?.waiting ?? [] })
  } catch (err) {
    if (!link.closed && link.role === 'host') update(link.tabId, { internetError: String((err as Error)?.message ?? err) })
  }
}

/** The session a tab shares its document in, and whether its file on this computer has all of the
 * document (`collabHooks.session`). */
collabHooks.session = (tabId) => {
  const link = links.get(tabId)
  if (link?.role === 'guest' && !link.agent && !link.closed && link.shared && !link.unkept && isTauri) {
    // This person's own document is the same one, whoever has it.
    return { id: link.owns?.session ?? link.shared, all: !!link.engine && link.unsent === undefined && (link.unsentKept ?? true) && (link.unsentThere === true || !link.engine.doc.collabPending()) }
  }
  if (link?.role !== 'host' || link.closed || !link.session || useCollab.getState()[tabId]?.private) return null
  const all = link.live && link.saved === undefined && !useCollab.getState()[tabId]?.unkept && !!link.engine && !link.engine.doc.collabPending()
  return { id: link.session, all }
}
collabHooks.pause = closed
collabHooks.caughtUp = async (tabId) => {
  const caughtUp = (link: Link) => link.live || (link.role === 'guest' && !!link.engine)
  while (links.has(tabId) && (!caughtUp(links.get(tabId)!) || !getEditor(tabId))) await new Promise((r) => setTimeout(r, 10))
}

/**
 * Joins a document someone shared, from its six-digit code or its link: opens it in a new tab
 * once it arrives. With a code, `onWaiting` is called once the person sharing has been asked.
 */
export async function join(codeOrLink: string, name: string, cancelled: () => boolean = () => false, onOpened?: () => void, onWaiting?: () => void): Promise<void> {
  const code = parseCode(codeOrLink)
  const found = code ? await findInvite(code) : { invite: parseInvite(codeOrLink), link: codeOrLink.trim() }
  if (cancelled()) return
  const invite = found.invite
  if (!invite) throw new Error('That isn’t a code or a link. A code is six digits.')
  const link = newLink(name)
  if (invite.p2p) link.shared = sharedId(invite.url)
  // Someone who was let in before: with their own copy, so what they had unsent goes too.
  const kept = link.shared && (await openKept(link.shared, invite.url))
  if (kept) {
    useWorkspace.getState().activate(kept)
    return onOpened?.()
  }
  const tabId = await follow(invite, link, inTab(cancelled, onOpened, (doc) => void keep(link, doc)), {}, onWaiting)
  update(tabId, { invite: found.link })
}

/** Opens a shared document in a new tab, for `follow`. `opened` hears once it's there. */
function inTab(cancelled: () => boolean, onOpened: (() => void) | undefined, opened: (doc: Opened) => void) {
  return (doc: Opened) => {
    // Given up on (the dialog closed) while connecting: leave without opening anything.
    if (cancelled()) throw new Error('Cancelled.')
    const id = openDocument(doc)
    onOpened?.()
    // The share is there once this returns, with who the host is.
    queueMicrotask(() => opened(doc))
    return id
  }
}

/** Puts a document this person is in on their list to come back to, or puts it first there. */
async function keep(link: Link, doc: Opened) {
  if (!link.shared || !link.invite?.p2p || !link.seat) return
  const host = useCollab.getState()[link.tabId]?.peers.find((p) => p.host)?.name || 'Someone'
  const kept = await keepShared({ invite: link.invite.url, seat: link.seat, title: stripExtension(doc.name), kind: doc.kind, name: host })
  // Sharing ended while it was being kept.
  if (kept && link.over) void forgetShared(link.shared)
}

/** The sharing this copy follows is over for good, so there's nothing to come back to. */
function over(link: Link) {
  link.over = true
  if (link.shared) void forgetShared(link.shared)
}

/** Documents being opened from Shared with me, by id, until they're open or it failed. */
const comingBack = new Map<string, { opened: Promise<void>; cancelled: () => boolean }>()

/**
 * Comes back to a document from Shared with me, in a new tab or the one it's in already. Its host
 * isn't asked again. Fails with the host's reason (`reasonFor`), with an `Error` for this computer's
 * own, or with neither when the host can't be reached.
 */
export async function openShared(document: SharedDocument, name: string, cancelled: () => boolean): Promise<void> {
  const { id } = document
  // One that was given up on may still be on its way out.
  const earlier = comingBack.get(id)
  if (earlier && !earlier.cancelled()) await earlier.opened
  const here = [...links.values()].find((l) => l.shared === id && !l.closed)
  if (here) return useWorkspace.getState().activate(here.tabId)
  const opening = { opened: comeBack(id, name, cancelled), cancelled }
  comingBack.set(id, opening)
  try {
    await opening.opened
  } finally {
    if (comingBack.get(id) === opening) comingBack.delete(id)
  }
}

/**
 * Opens the copy this computer kept of a document from Shared with me: at once, also when its host is
 * away. It then follows theirs like one whose connection dropped, at the address `now` when it was just
 * looked up. The tab's id, or null when there's no such copy, or it can't be read.
 */
export function openKept(id: string, now?: string): Promise<string | null> {
  if (!isTauri) return Promise.resolve(null)
  const here = [...links.values()].find((l) => l.shared === id && !l.closed)
  if (here) return Promise.resolve(here.tabId)
  // Asked for from two places at once, it's still one copy.
  const opening = openingKept.get(id) ?? openCopy(id, now).finally(() => openingKept.delete(id))
  openingKept.set(id, opening)
  return opening
}
const openingKept = new Map<string, Promise<string | null>>()

async function openCopy(id: string, now?: string): Promise<string | null> {
  // A page that was reloaded: what the last one had open is closed first.
  await resetNative()
  await lettingGo
  try {
    const { invoke } = await import('@tauri-apps/api/core')
    const kept = decodeBinaryEnvelope(new Uint8Array(await invoke<ArrayBuffer>('shared_kept_open', { id })))
    if (!kept) return null
    const msg = kept.msg as { session: { name: string; kind: string }; seq: number; h: string; client: string; clientKey: string; unsent: Unsent | null }
    const way = await wayBack(id)
    const home = { invite: now ?? way.invite, seat: way.seat }
    const { invite, seat } = home
    const link: Link = { ...newLink(personName()), client: msg.client, clientKey: msg.clientKey, shared: id, seat, invite: { url: invite, token: '', p2p: true }, h: msg.h, queuedSeq: msg.seq, unsent: msg.unsent, recovering: true, home, at: way.meanwhile }
    // It's on this computer, from when whoever had it left.
    link.here = (await held(id).catch(() => null)) ?? undefined
    link.queue = queued(kept)
    const entry = () => useSharedWithMe.getState().documents.find((d) => d.id === id)
    // Right after launch it may not have been read yet.
    if (!entry()) await loadSharedWithMe()
    const host = entry()?.name || 'The person sharing'
    const tabId = openDocument({ bytes: kept.payload, name: msg.session.name, kind: msg.session.kind })
    link.tabId = tabId
    links.set(tabId, link)
    const you: Peer = { client: link.client, name: link.name, color: colorFor(link.name || link.client) }
    useCollab.setState({ [tabId]: { role: 'guest', status: 'connecting', you, invite: null, code: null, addresses: [], peers: [{ client: '', name: host, color: colorFor(host), host: true }], message: `Connecting to ${host}… Keep editing: your changes go once ${host} has it open.` } })
    void keepShared({ invite, seat, title: stripExtension(msg.session.name), kind: msg.session.kind, name: host })
    // Seen or not: its host may be waiting for it.
    wakeTab(tabId)
    return tabId
  } catch (err) {
    // A string is Rust's, for the person: changes of theirs are lost (`Guests::open`).
    if (typeof err === 'string') void showMessage(err, 'Something is missing')
    else console.warn(err)
    letGoOfKept(id)
    return null
  }
}

/** Opens a shared document in a new tab. */
function openDocument({ bytes, name, kind }: Opened): string {
  const file = name.endsWith(`.${kind}`) ? name : `${stripExtension(name)}.${kind}`
  const id = SHAREABLE.has(kind) ? useWorkspace.getState().openUnsaved(bytes, file) : null
  if (!id) throw new Error('Writan can’t open this kind of document.')
  return id
}

async function comeBack(id: string, name: string, cancelled: () => boolean): Promise<void> {
  if (await openKept(id)) return
  const { invite, seat } = await wayBack(id)
  if (cancelled()) return
  const link = newLink(name)
  // From the start, not once it's kept: that takes a while, and can fail.
  link.shared = id
  await follow({ url: invite, token: '', p2p: true }, link, inTab(cancelled, undefined, (doc) => void keep(link, doc)), {}, undefined, { seat, resume: true, attended: true })
}

/** Whether this copy can pick the session back up itself. A person's can; an agent joins again. */
function canReconnect(link: Link): boolean {
  return link.role === 'guest' && !link.agent && !!link.invite && (link.invite.p2p ? !!link.seat : !!link.token)
}

/** The connection dropped after the document opened. Keep the engine's collaboration state, so what was already out with the relay — and what is typed while offline — can go again after reconnecting. */
function lostTransport(link: Link, reason: string, hold = false) {
  if (!canReconnect(link)) {
    finish(link, 'disconnected', `${reason} Your copy is still here; save a copy to keep your changes.`)
    return
  }
  link.connection += 1
  link.transport?.close()
  link.transport = null
  link.live = false
  link.welcomed = false
  link.recovering = true
  link.reconnectTries = 0
  if (link.presenceTimer !== null) window.clearTimeout(link.presenceTimer)
  link.presenceTimer = null
  setPlaces(link.tabId, () => null)
  const host = useCollab.getState()[link.tabId]?.peers.find((p) => p.host)?.name || 'the person sharing'
  update(link.tabId, { status: 'connecting', message: `Lost the connection to ${host}. Reconnecting… Keep editing: your changes go once it’s back.`, waiting: [] })
  if (link.owns) outOfReach(link)
  if (!hold) scheduleReconnect(link)
}

/** The person's own document is with someone who isn't here now. */
function outOfReach(link: Link) {
  const host = hostName(link)
  update(link.tabId, { message: `${host} went on with this document, and can’t be reached now. Keep editing: your changes and theirs come together once they can.` })
}

/** The person sharing closed the document, or hasn't opened it again since their Writan stopped: this
 * copy goes on trying, and says what it waits for. */
function waitForHost(link: Link) {
  if (!link.recovering || link.closed) return
  const host = hostName(link)
  if (link.owns) return outOfReach(link)
  // Everyone's changes go through the host, so until then the guests don't have each other's either.
  const others = useCollab.getState()[link.tabId]?.peers.some((p) => !p.host && !p.agent)
  const what = others ? 'you and the others get each other’s changes' : 'your changes go'
  update(link.tabId, { message: `${host} closed the document. Keep editing: ${what} once ${host === 'The person sharing' ? 'it’s' : `${host} has it`} open again.` })
}

const hostName = (link: Link) => useCollab.getState()[link.tabId]?.peers.find((p) => p.host)?.name || 'The person sharing'

/** This many tries, about ten minutes, come at most 15 seconds apart. */
const OFTEN = 45

/** Tries again soon, then with a backing-off wait. A host that has gone for good is found out when its endpoint answers; one that is only unreachable, or whose Writan is closed, is worth waiting for. That can be until tomorrow, so after a while it's once a minute. */
function scheduleReconnect(link: Link) {
  if (link.closed || !link.recovering || link.reconnectTimer !== null) return
  const wait = Math.min(750 * 2 ** link.reconnectTries, link.reconnectTries < OFTEN ? 15_000 : 60_000)
  link.reconnectTries += 1
  link.reconnectTimer = window.setTimeout(() => {
    link.reconnectTimer = null
    void reconnect(link)
  }, wait)
}

/** Which copy on this computer a connection is for, unless it isn't kept. */
const keeping = (link: Link) => (link.shared && link.invite && !link.agent ? { id: link.shared, client: link.client, clientKey: link.clientKey, ...BUILD } : undefined)

/** Whether another try can't help: the host answered that this copy or document is gone. */
function reconnectFatal(message: string): boolean {
  return /know this copy|isn.t shared|not shared any more|didn.t let you in|removed you|expired|different version/i.test(message)
}

/**
 * The session went on without changes this copy has. This copy goes back to the last one both have (the relay says what
 * some are called there), and brings those it had after that. Its tab opens again with all it had, so the person only
 * notices that undo starts over.
 */
async function together(link: Link, names: unknown) {
  const { tabId, shared: id, engine } = link
  if (link.closed || isWeb || !id || !engine || link.agent || !Array.isArray(names)) return apart(link)
  drop(link)
  const { connection } = link
  finishTyping(tabId)
  engine.doc.collabStage()
  await keepUnsent(link)
  const kept = link.unkept ? null : await backTo(id, names)
  // It closed, or opened another file, meanwhile.
  if (link.closed || link.engine !== engine || link.connection !== connection) return
  if (!kept) return apart(link)
  // With what was typed since it was written down.
  const changes = engine.doc.collabUnsent()
  engine.collab = null
  link.engine = null
  link.sent.clear()
  Object.assign(link, { ...kept.at, seq: 0, unsent: { ...kept.unsent, changes } })
  useWorkspace.getState().reloadBytes(tabId, kept.bytes)
}

/** Has the kept copy go back like that (`Guests::back`). Null when the two have nothing in common, or it can't. */
async function backTo(id: string, names: unknown[]) {
  try {
    const { invoke } = await import('@tauri-apps/api/core')
    const kept = decodeBinaryEnvelope(new Uint8Array(await invoke<ArrayBuffer>('shared_kept_back', { id, names })))
    if (!kept) return null
    const msg = kept.msg as { seq: number; h: string; unsent: Unsent }
    return { bytes: kept.payload, unsent: msg.unsent, at: { h: msg.h, queuedSeq: msg.seq, queue: queued(kept) } }
  } catch (err) {
    console.warn(err)
    return null
  }
}

/** The changes of a kept copy, to apply. Whose each is doesn't matter for those. */
function queued(kept: { msg: Record<string, unknown>; text: string }): Link['queue'] {
  const ops = (kept.msg.ops as unknown[]).length ? rawItems(kept.text, 'ops') : []
  return ops.map((data, i) => ({ data, client: null, seq: i + 1 }))
}

/**
 * The host lost changes this copy has, as when an older copy of their files was put back, and this copy can't bring them.
 * So it stays as a document of its own, and theirs opens beside it.
 */
async function apart(link: Link) {
  if (link.closed || !link.invite) return
  const { tabId, invite, seat, token, name, shared } = link
  const host = hostName(link)
  finishTyping(tabId)
  link.engine?.doc.collabStage()
  const why = `${host} no longer has everything that’s in this copy, so it’s a document of your own now.`
  if (isWeb) return finish(link, 'ended', `${why} Download it to keep it. To see theirs, ask for a new link.`)
  finish(link, 'ended', `${why} Theirs is open in another tab. Save a copy to keep this one.`)
  useWorkspace.setState((s) => ({ tabs: s.tabs.map((t) => (t.id === tabId ? { ...t, title: `${t.title} (your copy)` } : t)) }))
  useWorkspace.getState().activate(tabId)
  const theirs = newLink(name)
  theirs.shared = shared
  await lettingGo
  try {
    await follow({ ...invite, token: token ?? '' }, theirs, inTab(() => false, undefined, (doc) => void keep(theirs, doc)), {}, undefined, seat ? { seat, resume: true } : undefined)
  } catch (err) {
    update(tabId, { message: `${why} Theirs couldn’t be opened (${String((err as Error)?.message ?? err)}). Save a copy to keep this one.` })
  }
}

/** One reconnect attempt. The same client id goes in the hello, so the relay takes the old connection's place and answers with the whole log; `start` applies only what this copy hasn't seen and replays what the relay never took. */
async function reconnect(link: Link, asked = false) {
  if (link.closed || !link.recovering || !link.invite) return
  const connection = ++link.connection
  if (canMove(link) && !asked) await whereabouts(link)
  if (link.closed || link.connection !== connection) return
  if (link.here && link.owns) return void isBack(link, link.here)
  const { here } = link
  const place = here ? undefined : whereNext(link)
  if (!here && !place && link.owns) {
    // Whoever has it says where, with a seat for its owner. Without one there's no use in going there.
    outOfReach(link)
    return scheduleReconnect(link)
  }
  if (here) {
    standIn(link, here)
  } else if (place) {
    link.invite = { url: place.to, token: '', p2p: true }
    link.seat = place.seat
    // It had the document for its owner before.
    if (useCollab.getState()[link.tabId]?.keeper) update(link.tabId, { keeper: undefined })
  }
  const invite = link.invite
  // The attempt is current until another drop starts one after it. It stays current once it's
  // live (`recovering` is false then): its messages are the document's again.
  const current = () => !link.closed && link.connection === connection
  const events = {
    message: (data: string) => {
      if (current() || link.handing) onMessage(link, data)
    },
    binary: (frame: Uint8Array) => {
      if (current()) onBinary(link, frame)
    },
    closed: () => {
      if (!current()) return
      link.transport = null
      if (link.recovering) scheduleReconnect(link)
      else lostTransport(link, 'Lost the connection to the person sharing.')
    },
  }
  try {
    const as = invite.p2p && link.seat ? { seat: link.seat, resume: true } : undefined
    const opened = invite.p2p ? await connectP2p(invite.url, link.name, events, as, keeping(link), place) : await connect(invite.url, events, here && keeping(link)).then((transport) => ({ transport, token: invite.token, seat: '' }))
    if (!current()) {
      opened.transport.close()
      return
    }
    link.transport = opened.transport
    link.token = opened.token
    if (opened.seat) link.seat = opened.seat
    if (place) foundAt(link, place)
    hello(link, opened.token, { since: Math.max(link.seq, link.queuedSeq), h: link.h, ...(here ? { hostKey: here.hostKey } : {}) })
  } catch (err) {
    if (!current()) return
    const at = movedTo(err)
    // Whoever says something older than what's known already is asked again later.
    if (at) {
      // Its Writan can have the seat that whoever said it doesn't know.
      if (!at.seat && canMove(link)) await whereabouts(link, at)
      if (!current()) return
      return found(link, at) ? void reconnect(link) : scheduleReconnect(link)
    }
    // Only the owner can say that it's over, or that this person is out.
    if (place && !place.home && reasonFor(err) === 'no-seat') {
      link.refused = (link.refused ?? new Set()).add(seatAt(place))
      if (link.at?.to === place.to && link.at.seat === place.seat) link.at = undefined
    }
    if (here || (place && !place.home && [...OVER, 'no-seat'].includes(reasonFor(err) ?? ''))) return scheduleReconnect(link)
    const message = String((err as Error)?.message ?? err)
    const reason = reasonFor(err)
    if (reason === 'removed' || /removed you/.test(message)) return removed(link)
    if (reason === 'no-session') return stopped(link)
    if (reason === 'paused') waitForHost(link)
    if (reason === 'version' || /different version/i.test(message)) {
      // The app's copy is kept until the two match, also over its own update. A page only updates by loading anew.
      if (isWeb || !link.shared) {
        finish(link, 'disconnected', `${hostName(link)} has another version of Writan now, so this copy can’t follow the document any more. ${isWeb ? 'Download' : 'Save'} a copy to keep your changes. To edit together again, ask for a new ${isWeb ? 'link' : 'code'}.`)
        return
      }
      update(link.tabId, { message: `${hostName(link)} has another version of Writan now. Keep editing: your changes go once you both have the same one.` })
      return scheduleReconnect(link)
    }
    if (link.owns) outOfReach(link)
    else if (reconnectFatal(message)) {
      finish(link, 'disconnected', 'Couldn’t reconnect to the person sharing. Your copy is still here; save a copy to keep your changes.')
      return
    }
    scheduleReconnect(link)
  }
}

/** Whether its session can go from one computer to another, this one too. */
const canMove = (link: Link) => isTauri && link.role === 'guest' && !link.agent && !!link.shared && (!!link.owns || !!link.home)

/** What's only the owner's to say, that it's over or someone is out, counts for nothing from whoever has the session
 * for them. They hang up next, and this copy looks for it again. */
const distrusts = (link: Link) => link.role === 'guest' && !link.here && !!link.at && link.invite?.url === link.at.to && !link.at.home

/** The session's id, for this computer's own Writan. */
const sessionOf = (link: Link) => link.owns?.session ?? sessionIn(link.home!.invite)

/** Asks this computer's Writan where the session is, after telling it what this copy heard. It can be here: then `link.here`
 * is how to get into it. */
function whereabouts(link: Link, heard: Where | null = null): Promise<unknown> {
  const session = sessionOf(link)
  if (!session) return Promise.resolve()
  const asked = known(session, heard, !!link.owns, link.owns?.file ?? null).then(
    (now) => {
      link.here = now && 'here' in now ? now.here : undefined
      if (now && 'there' in now) found(link, now.there)
    },
    (err) => console.warn(err),
  )
  link.coming = asked
  return asked.finally(() => link.coming === asked && (link.coming = undefined))
}

const seatAt = (at: Where) => `${sharedId(at.to)} ${at.turn} ${at.seat}`

/** Someone says where the session is. False when that isn't news, or doesn't help. */
function found(link: Link, at: Where): boolean {
  // Its owner's computer knows this person by the seat they gave out, and no other gets to see that one. Without a seat
  // anywhere else, someone who knows more has to say it, or this page got one for whoever would go on.
  const home = !at.seat && link.home && sharedId(at.to) === sharedId(link.home.invite) ? link.home : undefined
  const lost = at.signed?.[at.signed.length - 1]?.without?.votes?.[0].turn
  const seat = at.seat || home?.seat || link.seats?.get(lost ?? -1)
  if (!seat) return false
  const next = { ...at, seat, ...(home && { home: true }) }
  // One that this copy knew no seat at isn't worth keeping.
  const now = link.at?.seat ? link.at : undefined
  if (now && (at.turn < now.turn || (at.turn === now.turn && at.to === now.to))) return false
  if (!home && link.refused?.has(seatAt(next))) return false
  if (home) link.home = { ...home, invite: at.to }
  link.at = next
  link.tried = undefined
  return true
}

/** Where to try next: where the session was last, or its owner's. In a browser also whoever could have it by now, as nobody
 * can tell it. */
function whereNext(link: Link): Where | undefined {
  const { at, home, next } = link
  const others = (next?.who ?? []).filter((to) => to !== at?.to && sharedId(to) !== sharedId(home?.invite ?? ''))
  const ways: Where[] = [
    ...(at ? [at] : []),
    ...(home && !at?.home ? [{ turn: 0, to: home.invite, seat: home.seat, home: true }] : []),
    ...others.map((to) => ({ turn: next!.turn, to, seat: next!.seat })),
  ]
  return ways[(link.tried = (link.tried ?? -1) + 1) % ways.length]
}

/** This copy got through to the document there. */
function foundAt(link: Link, at: Where) {
  link.tried = undefined
  if (!at.home) link.at = at
  if (!link.owns && link.shared) void movedShared(link.shared, at.home ? null : at)
}

/** Says where this computer can be reached, so that it counts when whoever has the session is gone without a word. */
async function sayWhere(link: Link) {
  const { transport, shared } = link
  try {
    const at = await reached(shared!, link.client)
    if (link.transport === transport && link.welcomed) transport?.send(JSON.stringify({ t: 'at', ...at }))
  } catch (err) {
    // Getting online can take a while.
    console.warn(err)
    window.setTimeout(() => link.transport === transport && link.welcomed && void sayWhere(link), ASK_AGAIN)
  }
}

/** This computer is offered the session's next turn, as whoever has it leaves or its owner wants it back. */
async function offered(link: Link, offer: string, lock: string, before?: Promise<void>) {
  const { transport } = link
  const say = (msg: Record<string, unknown>) => transport?.send(JSON.stringify({ ...msg, lock }))
  await before
  if (link.offer !== lock) return
  try {
    if (!canHost(link)) throw new Error('This copy isn’t kept.')
    const to = await readyFor(link.shared!, offer, link.owns ? null : link.home ?? null)
    say({ t: 'ready', to })
  } catch (err) {
    console.warn(err)
    say({ t: 'cannot' })
    // It goes on there meanwhile.
    if (link.owns) askBack(link, ASK_AGAIN)
  }
}

/** An offer that's over. */
function forget(link: Link, lock: string) {
  if (link.offer === lock) link.offer = undefined
  const session = sessionOf(link)
  if (session) link.offering = Promise.resolve(link.offering).then(() => dropOffer(session, lock))
}

/** The owner asks whoever has their document for it, once the others have what only this copy had. */
function askBack(link: Link, after = 0) {
  window.clearTimeout(link.askTimer)
  link.askTimer = window.setTimeout(() => {
    if (!link.owns || !link.live) return
    if (link.engine?.doc.collabPending()) return askBack(link, 1000)
    link.transport?.send(JSON.stringify({ t: 'hand-over' }))
  }, after)
}
/** How long they wait after they couldn't have it. */
const ASK_AGAIN = 20_000
/** How long their connection has to last after the others went on without them. */
const STEADY = 60_000

/** How long the others have to come along before they've joined anew. */
const ALONG = 30_000

/** Everyone here goes somewhere else with the session, so nobody is told when they join there. But `left` did leave. */
function comeAlong(link: Link, left: (p: Peer) => boolean | undefined) {
  const peers = useCollab.getState()[link.tabId]?.peers ?? []
  const gone = peers.find(left)
  if (gone) arrive(link.tabId, gone, false)
  link.along = { clients: new Set(peers.filter((p) => p !== gone).map((p) => p.client)), until: Date.now() + ALONG }
  return peers
}

/** The session is somewhere else now, which can be here. */
function moved(link: Link, at: Where) {
  // An agent's copy doesn't come along, as after a dropped connection.
  if (link.agent) return finish(link, 'ended', 'The person sharing closed the document.')
  // Whoever had it left, unless its owner is back.
  const peers = comeAlong(link, (p) => !link.owns && !!at.seat && p.host)
  drop(link)
  const { connection } = link
  // This computer's Writan has to know before anything else, as it's here if the pass is for it.
  void (canMove(link) ? whereabouts(link, at) : Promise.resolve()).then(() => {
    if (link.closed || link.connection !== connection) return
    if (!link.here) {
      found(link, at)
      update(link.tabId, { keeper: undefined, peers: hostedBy(peers, at.name ?? '') })
    }
    update(link.tabId, { waiting: [] })
    void reconnect(link, true)
  })
}

/**
 * The others went on with this person's document, as they couldn't reach this computer (`docs/internals/going-on.md`). Its tab
 * follows it there now, brings what they don't have, and gets it back.
 */
async function overtaken(link: Link, at: Where) {
  const { tabId, path } = link
  const session = link.session!
  const id = `own/${session}`
  const name = at.name || 'Someone'
  const peers = comeAlong(link, () => false)
  drop(link)
  const { connection } = link
  const owns: Link['owns'] = { session, file: path ? [path, ''] : null, lost: Date.now() - link.began > STEADY }
  Object.assign(link, { role: 'guest', shared: id, owns, asGuest: undefined, invite: { url: at.to, token: '', p2p: true }, seat: at.seat || undefined, saved: undefined })
  for (const told of [...link.noting.values()]) told()
  if (at.seat) found(link, at)
  update(tabId, { role: 'guest', own: true, status: 'connecting', invite: null, code: null, addresses: [], away: undefined, waiting: [], peers: hostedBy(peers.filter((p) => p.client !== link.client), name), message: `Getting the latest changes from ${name}…` })
  try {
    // Nobody comes in here any more, and its file is closed.
    await unhost(session, true)
    if (path) owns.file = [path, await digest(await readFile(path)).catch(() => '')]
    await followOwn(session, { id, client: link.client, clientKey: link.clientKey, ...BUILD })
    await keepUnsent(link)
  } catch (err) {
    console.warn(err)
    link.unkept = true
  }
  if (!link.closed && link.connection === connection) void reconnect(link)
}

/** `peers`, with the one called `name` as the host. */
function hostedBy(peers: Peer[], name: string): Peer[] {
  const at = peers.findIndex((p) => p.name === name && !p.agent)
  const all = peers.map((p, i) => ({ ...p, host: i === at }))
  return at < 0 ? [...all, { client: '', name, color: colorFor(name), host: true }] : all
}

/** This copy goes on with someone else's session on its own computer. */
function standIn(link: Link, here: Held) {
  const keeper = useSharedWithMe.getState().documents.find((d) => d.id === link.shared)?.name || hostName(link)
  update(link.tabId, { keeper })
  link.invite = { url: here.localUrl, token: here.token }
}

/** Opens copies that nobody has open, as they have something to bring to where their documents are now. */
export async function bringLeft(ids: string[]) {
  for (const id of ids) {
    const { activeId } = useWorkspace.getState()
    const tabId = await openKept(id)
    if (!tabId) continue
    // Nobody asked for it, so what they're doing stays in front.
    if (activeId !== tabId) useWorkspace.getState().activate(activeId)
    wakeTab(tabId)
  }
}

/** There's news of where a session is on this computer's Writan. */
function heardOf(session: string) {
  for (const link of links.values()) {
    if (!canMove(link) || link.here || link.closed || sessionOf(link) !== session) continue
    const { connection } = link
    // One that's connected hears it from there, unless that computer doesn't know, or stopped before it could say so. When it
    // did, or this copy was about to try anyway, that goes on by itself.
    void whereabouts(link).then(() => {
      const later = (link.at?.turn ?? 0) > (link.turn ?? 0)
      if (link.closed || !canMove(link) || link.connection !== connection || (link.live && !link.here && !later)) return
      if (link.reconnectTimer !== null) window.clearTimeout(link.reconnectTimer)
      link.reconnectTimer = null
      drop(link)
      void reconnect(link, true)
    })
  }
}

/** Lets go of a connection to go on with another, with nothing to say about it unless that takes long. */
function drop(link: Link) {
  link.connection += 1
  link.transport?.close()
  link.transport = null
  link.live = false
  link.welcomed = false
  link.recovering = true
  link.reconnectTries = 0
  if (link.presenceTimer !== null) window.clearTimeout(link.presenceTimer)
  link.presenceTimer = null
  setPlaces(link.tabId, () => null)
}

/** The owner has their document again, and shares it as before. */
async function isBack(link: Link, at: Held) {
  const { shared: kept, owns } = link
  const { role, session, path, onDisk, saved, seat, invite } = link
  link.asGuest = { role, session, path, onDisk, saved, seat, invite, owns, shared: kept, at: link.at }
  const connection = ++link.connection
  const current = () => !link.closed && link.connection === connection
  link.owns = link.at = link.shared = link.offer = undefined
  Object.assign(link, { role: 'host', session: at.session, path: owns?.file?.[0] ?? null, onDisk: owns?.file ? { seq: at.saved ?? 0, sha: owns.file[1] } : null, saved: at.saved, seat: undefined, invite: { url: at.localUrl, token: at.token }, token: at.token })
  const events: TransportEvents = {
    message: (data) => {
      if (current() || link.handing) onMessage(link, data)
    },
    binary: (frame) => {
      if (current()) onBinary(link, frame)
    },
    closed: (reason) => {
      if (!current()) return
      if (link.asGuest) isNotBack(link)
      else finish(link, 'disconnected', `Sharing stopped: ${reason}`, true)
    },
  }
  try {
    const transport = await connect(at.localUrl, events)
    if (!current()) return transport.close()
    link.transport = transport
    hello(link, at.token, { hostKey: at.hostKey, since: Math.max(link.seq, link.queuedSeq), h: link.h })
  } catch (err) {
    console.warn(err)
    if (current()) isNotBack(link)
  }
}

/** This computer let go of it again before the tab was in it. The tab goes on as the guest it was, and hears where it is. */
function isNotBack(link: Link) {
  Object.assign(link, link.asGuest, { asGuest: undefined, here: undefined })
  drop(link)
  scheduleReconnect(link)
}

/** The copy that followed it is of no use any more, once what was only there has arrived. */
function letGoOnceSent(link: Link, kept: string) {
  if (!link.closed && link.engine?.doc.collabPending()) return void window.setTimeout(() => letGoOnceSent(link, kept), 500)
  letGoOfKept(kept, link.tabId, link.unsentWrite)
}

/** A shared document as the relay first sends it. */
export interface Opened {
  bytes: Uint8Array
  name: string
  kind: string
}

/**
 * Follows a shared document as `link`: connects, says hello, and once the relay sends the
 * document, `open` makes a place for it (a tab, or an agent's copy) and returns its id. The
 * place's engine then calls `attach` with that id. Resolves once it's opened.
 */
async function follow(invite: Invite, link: Link, open: (doc: Opened) => string, extra: Record<string, unknown> = {}, onWaiting?: () => void, back?: Back): Promise<string> {
  link.invite = invite
  let first = true
  return new Promise<string>((resolve, reject) => {
    const opened = (doc: Opened) => {
      first = false
      try {
        const id = open(doc)
        resolve(id)
        return id
      } catch (err) {
        reject(err)
        return null
      }
    }
    // Whoever answers can write anything, so none of it is shown until this copy is in.
    const events: TransportEvents = {
      waiting: onWaiting,
      message: (data: string) => {
        if (first) {
          // Until the welcome, an error means the link didn't work.
          const msg = JSON.parse(data) as { t: string; code?: string }
          // It can end before the document has come.
          if (msg.t === 'end') msg.code = 'no-session'
          if (msg.t === 'error' || msg.t === 'end') {
            link.closed = true
            link.transport?.close()
            reject(Object.assign(new Error(ERRORS[msg.code ?? ''] ?? 'Couldn’t join.'), { code: msg.code }))
            return
          }
          onMessage(link, data, opened)
          return
        }
        onMessage(link, data)
      },
      binary: (frame: Uint8Array) => {
        if (first) onBinary(link, frame, opened)
        else onBinary(link, frame)
      },
      closed: (reason: string) => {
        if (first) reject(new Error(invite.p2p ? 'The person sharing closed the connection.' : `Couldn’t join: ${reason}`))
        else if (!link.closed) {
          lostTransport(link, 'Lost the connection to the person sharing.')
        }
      },
    }
    // Through iroh, the token comes once the host has let this copy in. An agent asks with its
    // person's seat, and someone who was let in before comes `back` with their own.
    const as = link.agent && invite.seat ? { seat: invite.seat, agent: link.agent } : back
    const opening = invite.p2p ? connectP2p(invite.url, link.name, events, as, keeping(link)) : connect(invite.url, events).then((transport) => ({ transport, token: invite.token, seat: '' }))
    link.abort = (reason) => {
      if (first) reject(new Error(reason))
    }
    opening
      .then(({ transport, token, seat }) => {
        // Given up on while connecting or waiting to be let in.
        if (link.closed) return transport.close()
        link.transport = transport
        link.token = token
        if (!link.agent && seat) {
          link.seat = seat
          link.home = { invite: invite.url, seat }
        }
        hello(link, token, extra)
      })
      .catch(reject)
  })
}

/** Heard when someone else changes a shared document, by its id (a tab's, or an agent copy's). */
const changeListeners = new Map<string, Set<(client: string) => void>>()

/** Calls `f` with who it was each time someone else changes the document `id`. Returns the undo. */
export function onOthersChange(id: string, f: (client: string) => void): () => void {
  const set = changeListeners.get(id) ?? new Set()
  set.add(f)
  changeListeners.set(id, set)
  return () => {
    set.delete(f)
    if (!set.size) changeListeners.delete(id)
  }
}

/**
 * Where this app connects to a shared tab's document, so an agent can join it too. A document
 * joined with a code needs the seat the host gave this app, and the host lets the agent in
 * like a person; one from a host without seats (Writan 0.14) can't be joined.
 */
export function inviteOf(tabId: string): Invite | null {
  const link = links.get(tabId)
  if (!link || link.closed || !link.invite) return null
  if (!link.invite.p2p) return link.invite
  return link.seat ? { ...link.invite, seat: link.seat } : null
}

/**
 * Joins the document a tab shares or follows as an AI agent: a copy with no tab, whose engine
 * `open` makes. The agent shows to everyone with its name, color and logo, and to everyone on
 * other computers as the tab's person's (“Eli’s Claude”). Resolves to the copy's id, which
 * `useCollab` and `usePresence` use like a tab's.
 */
export async function followAsAgent(tabId: string, who: { name: string; color: string; agent: string }, open: (id: string, doc: Opened) => void): Promise<string> {
  const invite = inviteOf(tabId)
  const owner = links.get(tabId)
  if (!invite || !owner) throw new Error('This document isn’t open to agents.')
  // Since it was opened to them.
  if (useWorkspace.getState().tabs.some((t) => t.id === tabId && isKeptOut(t))) {
    closeIfNoAgents(tabId)
    throw new Error('Agents aren’t let into it any more.')
  }
  const link = newLink(who.name)
  link.agent = who.agent
  link.owner = owner.name
  link.follows = tabId
  const id = `agent:${link.client}`
  ownAgents.add(link.client)
  agentLinks.add(link)
  try {
    return await follow(
      invite,
      link,
      (doc) => {
        open(id, doc)
        return id
      },
      { color: who.color },
    )
  } catch (err) {
    link.closed = true
    agentLinks.delete(link)
    ownAgents.delete(link.client)
    closeIfNoAgents(tabId)
    throw err
  }
}

/** An agent's copy leaves its document. */
export function leaveAsAgent(id: string) {
  const link = links.get(id)
  if (link) {
    link.transport?.send(JSON.stringify({ t: 'bye' }))
    finish(link, 'ended', null)
  }
  if (!useCollab.getState()[id]) return
  useCollab.setState((s) => {
    const { [id]: _gone, ...rest } = s
    return rest
  }, true)
}

/** Stops sharing (the host) or leaves (a guest). The tab stays open. */
export function stop(tabId: string) {
  // The others don't get what hasn't come back from the relay yet: ending drops what still waits
  // for the disk there (`after_the_end` in keep.rs).
  const link = links.get(tabId)
  // Whoever has it for its owner can't end it.
  if (link?.role === 'guest' && (link.here || link.coming)) return leave(tabId, null, false, handingOver(link))
  leave(tabId, ({ role, engine }) => (role === 'host' ? { t: 'end', missing: !!engine?.doc.collabPending() } : { t: 'bye' }))
}

/** A shared tab closed. A guest leaves, and their copy stays for the next time. What's only shared with
 * this computer's agents ends. A document shared with people is only paused: it goes on when it's opened again. */
function closed(tabId: string) {
  const link = links.get(tabId)
  if (link?.role === 'guest' && !link.here && !link.coming) return leave(tabId, () => ({ t: 'bye' }), true)
  if (!link || useCollab.getState()[tabId]?.private) return stop(tabId)
  // Someone else goes on with it, if anyone's here who can. The relay knows, and pauses it otherwise.
  if (!link.live || useCollab.getState()[tabId]?.peers.some((p) => !p.agent)) return leave(tabId, null, true, handingOver(link))
  leave(tabId, () => ({ t: 'pause' }), true)
}

/** How long whoever leaves waits for someone else to have the session. */
const HAND_OVER = 12_000
/** The documents on their way to someone else, and how to stop waiting for each. */
const onTheWay = new Map<Promise<void>, () => void>()
/** Those with a file, by its name, as a path can be written in more than one way. Opening it again waits until it's
 * known where the session went. */
const filesOnTheWay = new Map<string, Promise<void>>()
const fileKey = (path: string) => (path.split(/[\\/]/).pop() ?? path).toLowerCase()
collabHooks.handedOver = (path) => filesOnTheWay.get(fileKey(path)) ?? null

/** Asks the relay for someone else to have the session its host leaves, and waits for that. The tab is gone by then. */
function handingOver(link: Link): Promise<void> {
  const file = link.path && fileKey(link.path)
  let { transport } = link
  // It's still needed once the copy here is finished.
  link.transport = null
  let giveUp = () => {}
  const done = new Promise<void>((resolve) => {
    link.handing = resolve
    if (link.live) transport?.send(JSON.stringify({ t: 'hand-over' }))
    else {
      // This computer has just got it, or is about to, and this copy isn't back in it yet.
      transport?.close()
      const handOn = async () => {
        await link.coming
        if (!link.here) return resolve()
        const { localUrl, token, hostKey } = link.here
        transport = await connect(localUrl, { message: (data) => onMessage(link, data), binary: () => {}, closed: () => resolve() })
        link.transport = transport
        hello(link, token, { since: Math.max(link.seq, link.queuedSeq), h: link.h, hostKey })
        link.transport = null
        transport.send(JSON.stringify({ t: 'hand-over' }))
      }
      handOn().catch(() => resolve())
    }
    giveUp = () => {
      transport?.send(JSON.stringify({ t: 'pause' }))
      window.setTimeout(resolve, 200)
    }
    // They all took too long.
    window.setTimeout(giveUp, HAND_OVER)
  }).finally(() => {
    transport?.close()
    onTheWay.delete(done)
    if (file && filesOnTheWay.get(file) === done) filesOnTheWay.delete(file)
  })
  onTheWay.set(done, giveUp)
  if (file) filesOnTheWay.set(file, done)
  return done
}
collabHooks.handOver = () => {
  for (const [tabId, link] of [...links]) {
    if (!(link.role === 'host' || link.here || link.coming) || useCollab.getState()[tabId]?.private) continue
    const waits = onTheWay.size
    closed(tabId)
    const title = useWorkspace.getState().tabs.find((t) => t.id === tabId)?.title
    // Only seen when someone opens Writan again meanwhile.
    if (onTheWay.size > waits && title) useCollecting.setState({ [tabId]: { title: stripExtension(title), names: [] } })
  }
  return onTheWay.size ? Promise.all(onTheWay.keys()).then(() => useCollecting.setState({}, true)) : null
}

function leave(tabId: string, goodbye: ((link: Link) => Record<string, unknown>) | null, pause = false, after?: Promise<void>) {
  const link = links.get(tabId)
  if (link) {
    if (goodbye) link.transport?.send(JSON.stringify(goodbye(link)))
    finish(link, 'ended', null, pause, after)
  }
  useCollab.setState((s) => {
    const { [tabId]: _gone, ...rest } = s
    return rest
  }, true)
}

/** Brings a kept copy to where it was when it closed: every change it had heard, and then the person's
 * own that the host hadn't got. Only then does it ask for the host, whose answer can be that the copy
 * is the person's own now. */
function catchUp(link: Link, unsent: Unsent | null) {
  const { doc } = link.engine!
  const changed = !!unsent || link.queue.length > 0
  link.unsent = undefined
  const at = unsent ? link.queue.findIndex((op) => op.seq > unsent.seq) : -1
  receive(link, doc, at < 0 ? link.queue : link.queue.slice(0, at))
  // Also with none: the relay knows this client's numbers, and would take the same ones for changes it has.
  const taken = unsent?.brings ? doc.collabAdopt(unsent.brings, unsent.changes, Date.now()) : doc.collabPutBack(unsent?.changes ?? '[]', Date.now())
  if (unsent) {
    const left = (JSON.parse(unsent.changes) as unknown[]).length - taken
    if (left) void showMessage(`${left === 1 ? 'One change' : `${left} changes`} you made before you closed it couldn’t be put back.`, 'Something is missing')
    link.unsentThere = true
    link.unsentKept = !left
  }
  if (at >= 0) receive(link, doc, link.queue.slice(at))
  link.queue = []
  link.seq = link.queuedSeq
  // It goes again once the host is there, unless they have it.
  outAgain(link)
  link.engine!.refresh()
  noteLost(link)
  keepSoon(link)
  void registered(link).then((there) => {
    // The bytes it opened with don't have them, so they count as unsaved.
    if (there && changed) useWorkspace.getState().markDirty(link.tabId, true)
    void reconnect(link)
  })
}

/** Connects a tab's engine, once it's open, to the tab's sharing. Returns the undo. */
export function attach(tabId: string, engine: CollabEngine): () => void {
  const link = links.get(tabId)
  if (!link || link.closed) return () => {}
  link.engine = engine
  engineTabs.set(engine, tabId)
  // From now on changes here are kept to send, even made before the relay's welcome.
  engine.doc.collabStart(link.client)
  engine.collab = { changed: () => flush(link) }
  if (link.unsent !== undefined) catchUp(link, link.unsent)
  start(link)
  return () => {
    if (link.engine !== engine) return
    // The tab closed or loaded other bytes (revert, an older version): this copy can't follow
    // the others any more.
    link.engine = null
    engine.collab = null
    if (link.closed) return
    if (link.role === 'host') stop(tabId)
    else {
      link.transport?.send(JSON.stringify({ t: 'bye' }))
      finish(link, 'ended', null)
    }
  }
}
collabRuntime.attach = attach

/**
 * Puts what a person is still typing in the document, so that it counts as theirs to send. An open
 * cell and speaker notes have `prepareSave`. Everything else that isn't there with each key (a
 * sheet's name, a size, a word being put together in Japanese) goes in when its field loses the
 * keyboard, which gets it right back. What a cell doesn't allow stays as it's being typed, and
 * `refuses` says so.
 */
export function finishTyping(tabId: string) {
  const { activeId, split } = useWorkspace.getState()
  const field = document.activeElement
  if ((activeId === tabId || split?.includes(tabId)) && field instanceof HTMLElement && field.matches('input, textarea') && !field.closest('[role=dialog], [role=alertdialog]')) {
    field.blur()
    if (field.isConnected) field.focus({ preventScroll: true })
  }
  putIn(tabId)
}

/** Puts an open cell and speaker notes in the document. False when the cell doesn't allow what's
 * typed in it: that stays in the cell. */
function putIn(tabId: string): boolean {
  const editor = getEditor(tabId)
  editor?.prepareSave?.()
  return !editor?.refuses?.()
}

/** For a tab following someone else's shared document: waits up to a few seconds for every
 * change made here to reach the relay, which sends it on to them. True once none is left, and
 * nothing is typed that can't go. */
async function settled(tabId: string, within?: number): Promise<boolean> {
  const link = links.get(tabId)
  if (!link || link.role !== 'guest' || keeperOf(tabId) === null) return false
  // Without a connection nothing arrives, and what's kept on this computer goes later all the same. One that's only on its way
  // to whoever has it now is there in a moment.
  const isLost = link.recovering && link.reconnectTries > 0
  const until = Date.now() + (within ?? (isLost && collabHooks.session(tabId) ? 0 : 3000))
  finishTyping(tabId)
  for (;;) {
    const all = putIn(tabId)
    if (link.closed || !link.engine) return false
    // A change with no steps (an `extra` alone) only counts as waiting once it's queued.
    flush(link)
    if (!link.engine.doc.collabPending()) return all
    if (Date.now() >= until) return false
    await new Promise((r) => setTimeout(r, 50))
  }
}
collabHooks.settled = settled

/** The person sharing is about to stop: says so once everything made here has reached them. */
async function sayWhenSettled(link: Link) {
  for (const until = Date.now() + LONGEST; link.live && link.engine && Date.now() < until; ) {
    if (await settled(link.tabId)) return link.transport?.send(JSON.stringify({ t: 'settled' }))
    await new Promise((r) => setTimeout(r, 100))
  }
}

/** Hosts that are stopping, by tab: who hasn't said they're done, when anyone was last heard, and
 * whether the relay has stopped taking the others' changes. */
interface Stopping {
  left: Set<string>
  heard: number
  skip: boolean
  held: boolean
  /** Done collecting. Whoever else stops this tab meanwhile waits for the same. */
  done: Promise<void>
  /** How many are stopping it (quitting while it closes, say). It goes on once all called it off. */
  by: number
}
const stopping = new Map<string, Stopping>()

/** Waiting for the others' last changes ends when nobody has sent anything for this long, so
 * someone asleep holds up nothing. */
const QUIET = 3000
/** However much still comes, it ends after this long: the others' changes `QUIET` before that, so
 * there's time for the answer to `hold` and this copy's own. */
const LONGEST = 15_000
/** What takes less than this isn't worth a word. */
const SHOW_AFTER = 400

/**
 * Before this tab stops sharing: gets what the others have made and not sent yet. Then the relay
 * takes no more from them, so that what's saved next holds everything that counts, and whoever's
 * change came too late still has it as unsent when the end comes, and is told. Returns how to call
 * it off: then the changes that came meanwhile count.
 */
export async function collect(tabId: string): Promise<() => void> {
  const link = links.get(tabId)
  // Its owner just got it back. Once it's connected, it closes like any document they share.
  const arriving = () => link?.role === 'host' && !link.live && !link.closed && useCollab.getState()[tabId]?.own
  for (const until = Date.now() + QUIET; arriving() && Date.now() < until; ) await new Promise((r) => setTimeout(r, 10))
  if (!link || !(link.role === 'host' || link.here) || (!link.live && !stopping.has(tabId))) return () => {}
  let c = stopping.get(tabId)
  if (!c) {
    const others = useCollab.getState()[tabId]?.peers ?? []
    c = { left: new Set(others.map((p) => p.client)), heard: Date.now(), skip: false, held: false, done: Promise.resolve(), by: 0 }
    stopping.set(tabId, c)
    c.done = collecting(link, c)
  }
  const mine = c
  mine.by++
  await mine.done
  let over = false
  return () => {
    if (over) return
    over = true
    if (--mine.by > 0 || stopping.get(tabId) !== mine) return
    stopping.delete(tabId)
    link.transport?.send(JSON.stringify({ t: 'hold', on: false }))
  }
}
collabHooks.collect = collect
collabRuntime.skipCollecting = () => {
  stopping.forEach((c) => (c.skip = true))
  onTheWay.forEach((giveUp) => giveUp())
}

async function collecting(link: Link, c: Stopping) {
  const { tabId } = link
  const began = Date.now()
  const until = began + LONGEST
  finishTyping(tabId)
  if (c.left.size) link.transport?.send(JSON.stringify({ t: 'closing' }))
  const title = useWorkspace.getState().tabs.find((t) => t.id === tabId)?.title ?? ''
  for (;;) {
    const now = Date.now()
    const waiting = (useCollab.getState()[tabId]?.peers ?? []).filter((p) => c.left.has(p.client))
    if (!waiting.length || c.skip || link.closed || now - c.heard > QUIET || now > until - QUIET) break
    if (now - began > SHOW_AFTER) useCollecting.setState({ [tabId]: { title: stripExtension(title), names: waiting.map((p) => p.name) } })
    await new Promise((r) => setTimeout(r, 25))
  }
  // It answers after every change it took before this, so then they're all here. This copy's own
  // go out meanwhile, so the others' copies end with them; the relay is on this computer.
  link.transport?.send(JSON.stringify({ t: 'hold', on: true }))
  flush(link)
  // One goes at a time, which a slow computer needs a while for.
  c.heard = Date.now()
  while (!link.closed && Date.now() < until && Date.now() - c.heard < QUIET) {
    if (c.held && (c.skip || !link.engine?.doc.collabPending())) break
    if (Date.now() - began > SHOW_AFTER && !c.skip) useCollecting.setState({ [tabId]: { title: stripExtension(title), names: [] } })
    await new Promise((r) => setTimeout(r, 5))
  }
  useCollecting.setState(({ [tabId]: _done, ...rest }) => rest, true)
}

/** Tabs that are being stopped or left, so that clicking twice does it once. */
const leaving = new Set<string>()

/** Saving waits for the relay at most this long, for each of the two things it waits for. */
const NOTE_WITHIN = 1000

/** A tab that shares its document is about to be saved: waits a moment for what was done here to
 * be in the session's file (below), so that what's saved has nothing that isn't. */
async function beforeSaving(tabId: string): Promise<void> {
  const link = links.get(tabId)
  // One that comes as sharing starts would change the file it says it started with.
  for (const until = Date.now() + NOTE_WITHIN; link?.starting && !link.closed && !link.live && Date.now() < until; ) await new Promise((r) => setTimeout(r, 5))
  if (link?.role !== 'host' || !link.live) return
  flush(link)
  for (const until = Date.now() + NOTE_WITHIN; link.live && link.engine?.doc.collabPending() && Date.now() < until; ) await new Promise((r) => setTimeout(r, 5))
}
collabHooks.beforeSaving = beforeSaving

/**
 * A shared document is about to be saved. The session's file on this computer
 * (src-tauri/src/collab/store.rs) notes it before, and once it has been, so that it can tell after a
 * crash how far that got, and which file is the document's when it's opened again.
 *
 * Call this at the moment the bytes are taken, since it says how many changes they have. Null when
 * there's nothing to note: nobody shares it, or the bytes have a change the relay hasn't taken, which
 * the session's file couldn't name. Otherwise call the result right before each write, with where it
 * goes, the bytes and the digest of what they replace, and what that gives once they're written.
 */
function saving(tabId: string): ((path: string, bytes: Uint8Array, old: string | null) => Promise<() => void>) | null {
  const link = links.get(tabId)
  if (link?.role !== 'host' || !link.live) return null
  if (!link.engine || link.engine.doc.collabPending()) return null
  const seq = link.seq
  return async (path, bytes, old) => noteSave(link, path, { seq, sha: await digest(bytes) }, old)
}
collabHooks.saving = saving

/** Notes that the document's file is about to be the one at `path`, with `has` in it. Gives what to call once it is. */
async function noteSave(link: Link, path: string, has: { seq: number; sha: string }, old: string | null): Promise<() => void> {
  const id = ++link.saves
  // Only when the document moves to another file (Save As, or another name).
  const to = path === link.path ? {} : { path }
  const send = (msg: Record<string, unknown>) => link.transport?.send(JSON.stringify({ ...msg, ...has, ...to }))
  await new Promise<void>((resolve) => {
    // A slow disk holds up only this save, and only this long.
    const timer = window.setTimeout(() => link.noting.get(id)?.(), NOTE_WITHIN)
    link.noting.set(id, () => {
      window.clearTimeout(timer)
      link.noting.delete(id)
      resolve()
    })
    send({ t: 'save', id, old })
  })
  return () => {
    send({ t: 'saved' })
    link.path = path
    link.onDisk = has
  }
}

/** A shared document's file gets another name. It's noted as a save of what's in it already, so the
 * session's file finds it under either name, wherever a crash comes. */
collabHooks.moving = (tabId) => {
  const link = links.get(tabId)
  if (link?.role !== 'host' || link.closed) {
    // Something else changed the file of a paused one, so that goes on apart from it, if at all.
    return usePausedOffers.getState()[tabId] ? async () => async () => {} : null
  }
  const { path: from, onDisk } = link
  if (!link.live || !from || !onDisk) return 'not yet'
  return async (path) => {
    const there = await noteSave(link, path, onDisk, onDisk.sha)
    return async (moved) => {
      if (moved) return there()
      // It stays where it was, and the name it nearly got may be another document's.
      ;(await noteSave(link, from, onDisk, onDisk.sha))()
    }
  }
}

/** Stops sharing, or leaves, once the changes on their way have arrived. */
export async function stopOnceDone(tabId: string): Promise<void> {
  if (leaving.has(tabId)) return
  leaving.add(tabId)
  try {
    if (await readyToStop(tabId)) stop(tabId)
  } finally {
    leaving.delete(tabId)
  }
}

/** False when a guest would rather stay than leave without their last changes. */
async function readyToStop(tabId: string): Promise<boolean> {
  const link = links.get(tabId)
  if (link?.role === 'host') await collect(tabId)
  if (link?.role !== 'guest' || !link.engine) return true
  // Without a connection there's nothing to wait for.
  if (collabHooks.offline(tabId)) {
    finishTyping(tabId)
    flush(link)
  } else await settled(tabId)
  const host = keeperOf(tabId)
  if (!host) return true
  if (!link.engine?.doc.collabPending()) {
    if (!getEditor(tabId)?.refuses?.()) return true
    return confirmDialog(`The cell you’re typing in doesn’t allow that value, so it hasn’t reached ${host}. To send it, stay and change it first.`, { title: 'Leave without what you’re typing?', okLabel: 'Leave anyway', danger: true })
  }
  return confirmDialog(`Your last changes haven’t reached ${host} yet. If you leave now, they stay only in this copy. ${isWeb ? 'Download' : 'Save'} a copy to keep them.`, { title: 'Leave before your changes are sent?', okLabel: 'Leave anyway', danger: true })
}

// Browser tests can't make QUIC or a WebSocket drop on cue. This does what the drop does in the
// sharing state machine: `hold` keeps automatic retrying off until `reconnect` runs.
if (import.meta.env.DEV || import.meta.env.VITE_TEST_HOOKS) {
  Object.assign(window, {
    __collabTest: {
      collect,
      drop(tabId: string, hold = false): boolean {
        const link = links.get(tabId)
        if (!link || !link.live || link.closed) return false
        const transport = link.transport
        link.transport = null
        transport?.close()
        lostTransport(link, 'Lost the connection to the person sharing.', hold)
        return true
      },
      reconnect(tabId: string): boolean {
        const link = links.get(tabId)
        if (!link || !link.recovering || link.closed) return false
        if (link.reconnectTimer !== null) {
          window.clearTimeout(link.reconnectTimer)
          link.reconnectTimer = null
        }
        void reconnect(link)
        return true
      },
    },
  })
}

// A shared tab that closes, however it closes (before its document finished opening too), leaves its
// session or pauses it.
useWorkspace.subscribe((state, prev) => {
  if (state.tabs === prev.tabs) return
  for (const tabId of [...links.keys()]) {
    // An agent's copy has no tab; it leaves when the agent does.
    if (!tabId.startsWith('agent:') && !state.tabs.some((t) => t.id === tabId)) closed(tabId)
  }
  for (const tabId of Object.keys(usePausedOffers.getState())) if (!state.tabs.some((t) => t.id === tabId)) forgetOffer(tabId)
})
