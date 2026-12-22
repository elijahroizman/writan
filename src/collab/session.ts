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
import { showDialog } from '../lib/dialogs'
import { confirmDialog, isTauri, isWeb, showMessage } from '../lib/platform'
import { personName, useName } from '../state/name'
import { collabHooks, digest, diskDigest, getEditor, stripEntries, useWorkspace, wakeTab } from '../state/workspace'
import {
  colorFor,
  collabRuntime,
  engineTabs,
  keeperOf,
  SHAREABLE,
  useArrivals,
  useLost,
  useCollab,
  useCollecting,
  usePlaces,
  usePresence,
  type Arrival,
  type CollabDoc,
  type CollabEngine,
  type JoinRequest,
  type Lost,
  type Peer,
  type Place,
  type Share,
} from './state'
import { noteAgentEdit } from './agentEdits'
import { BINARY_MAGIC } from './connect'
import { approveJoin, connect, connectP2p, findInvite, host, onHostEvents, parseCode, parseInvite, pauseHost, publish, removeClient, rotateCode, unhost, type Invite, type Published, type Transport, type TransportEvents } from './transport'
import { forgetPaused, resumePaused, type Paused } from './paused'
import { BUILD } from './version'

export {
  colorFor,
  keeperOf,
  SHAREABLE,
  useArrivals,
  useLost,
  useCollab,
  usePlaces,
  usePresence,
  type Arrival,
  type CollabDoc,
  type CollabEngine,
  type JoinRequest,
  type Lost,
  type Peer,
  type Place,
  type Share,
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
export function decodeBinaryEnvelope(frame: Uint8Array): { msg: Record<string, unknown>; payload: Uint8Array } | null {
  if (frame.byteLength < 5 || frame[0] !== BINARY_MAGIC) return null
  const headLen = new DataView(frame.buffer, frame.byteOffset, frame.byteLength).getUint32(1, false)
  if (5 + headLen > frame.byteLength) return null
  try {
    const msg = JSON.parse(utf8.decode(frame.subarray(5, 5 + headLen))) as Record<string, unknown>
    return { msg, payload: frame.slice(5 + headLen) }
  } catch {
    return null
  }
}

function toBase64(bytes: Uint8Array) {
  let s = ''
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000))
  return btoa(s)
}

function fromBase64(text: string) {
  const s = atob(text)
  const out = new Uint8Array(s.length)
  for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i)
  return out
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
    presenceMode: null,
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
    epoch: '',
    h: '',
    next: null,
    stopped: false,
    asleep: false,
    pausing: false,
    clean: false,
    saves: 0,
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
  /** The last presence sent, a send waiting to go, and whether it was armed by a move or an edit. */
  presence: string | null
  presenceTimer: number | null
  presenceMode: 'move' | 'edit' | null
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
  /** For an agent's copy: which agent, and whose (the name of the person whose tab it
   * follows), sent in the hello; and that tab. */
  agent?: string
  owner?: string
  follows?: string
  /** For a guest through iroh: what this app's agents join the same document with. */
  seat?: string
  /** The relay's number of the last change applied here, and of the last one waiting to be. */
  seq: number
  queuedSeq: number
  /** Which history of the document this copy follows, and the name of the last change heard in
   * it, from the relay (`History` in store.rs). Empty with one from before there were names. */
  epoch: string
  h: string
  /** The sharer stopped, rather than this copy leaving or being removed. */
  stopped: boolean
  /** The sharer closed the document, and hasn't opened it again. */
  asleep: boolean
  /** For a host whose tab closes: sharing goes on when the document is open again. */
  pausing: boolean
  /** For a host that goes on sharing: its file has everything the relay is about to send. */
  clean: boolean
  /** The copy in a tab beside this one that will go on instead of it (`startOver`). */
  next: Link | null
  /** For an agent's copy: who came or went since it last heard. */
  comings: Coming[]
  /** Who was here and left, by client, so their changes can be put to names. */
  gone: Map<string, Peer>
  /** For a host sharing what only its agents were in: getting its code, once. */
  publishing?: Promise<void>
  /** For a host: how many saves of its file it noted, and what waits for the relay to note one, by
   * its number. */
  saves: number
  noting: Map<number, () => void>
  /** Until the welcome: gives up joining, for `finish`. */
  abort?: (reason: string) => void
}

/** Moving the caret sends where it is at most this often. */
const PRESENCE_EVERY = 50

/** Coalesce caret presence during rapid typing bursts so edits do not double frame traffic. */
const PRESENCE_AFTER_EDIT = 120

const links = new Map<string, Link>()

function update(tabId: string, patch: Partial<Share>) {
  const now = useCollab.getState()[tabId]
  if (now) useCollab.setState({ [tabId]: { ...now, ...patch } })
}

function hello(link: Link, token: string, extra: Record<string, unknown> = {}) {
  // The color asked for, from the name so a person tends to keep theirs from one document to
  // the next; the relay gives another if someone has it. An agent asks for its own.
  const color = link.agent ? (extra.color as string) : colorFor(link.name || link.client)
  link.transport?.send(JSON.stringify({ t: 'hello', v: 1, binary: true, token, client: link.client, clientKey: link.clientKey, name: link.name, ...extra, color, ...(link.agent ? { agent: link.agent, owner: link.owner } : {}) }))
}

/** The biggest change the relay takes (`MAX_FRAME` in relay.rs), less what it adds to it. */
const MAX_CHANGE = (64 << 20) - (64 << 10)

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
    const text = `${before}"media":${JSON.stringify(pictures.map((m) => ({ ...m, bytes: toBase64(m.bytes) })))}${after}`
    if (!tooBig(text)) {
      for (const m of used) link.media.delete(m)
      return text
    }
  }
  if (!link.agent) void showMessage(`A change to a shared document can be at most ${Math.floor(MAX_CHANGE / 1e6)} MB. This one was taken out again, so everyone still has the same document. If it’s a picture, make it smaller first.`, 'That’s too big to share')
  const extra = JSON.stringify(steps.extra ?? null).length < 1 << 20 ? steps.extra : undefined
  return JSON.stringify({ id, base, steps: { steps: link.agent ? [{ k: 'too-big' }] : [], media: [], extra } })
}

/** Sends what changed here, then where the caret is if that changed. */
function flush(link: Link) {
  if (!link.engine || link.closed) return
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
  // After a change the others get the caret again even if it didn't move: what they had was
  // in a document without that change, and may not have fit theirs. Coalesce presence across
  // rapid typing bursts so edits do not schedule an immediate 0 ms presence frame per keystroke;
  // replace any pending 50 ms move timer when an edit batch starts, and keep the 120 ms timer
  // for subsequent edits in the same burst.
  if (sent) {
    link.presence = null
    if (link.presenceMode === 'move' && link.presenceTimer !== null) {
      window.clearTimeout(link.presenceTimer)
      link.presenceTimer = null
      link.presenceMode = null
    }
    if (link.presenceTimer === null) {
      link.presenceMode = 'edit'
      link.presenceTimer = window.setTimeout(() => sendPresence(link), PRESENCE_AFTER_EDIT)
    }
  } else if (link.presenceTimer === null) {
    link.presenceMode = 'move'
    link.presenceTimer = window.setTimeout(() => sendPresence(link), PRESENCE_EVERY)
  }
}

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
  link.presenceMode = null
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
  return { client, name, color: p.color as string, host: !!p.host, ...(agent ? { agent } : {}), ...(owner ? { owner } : {}) }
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

/** Goes live once the relay has welcomed this copy and its engine is open. */
function start(link: Link) {
  const engine = link.engine
  if (!engine || !link.welcomed || link.live || link.closed) return
  link.live = true
  // Applied one after another as the relay ordered them; whoever keeps track of whose changes
  // are whose hears after each.
  const heard = appliedListeners.get(link.tabId)
  for (const client of new Set(link.queue.map((op) => op.client))) if (agentBehind(link, client)) engine.doc.collabWatch(client!)
  link.queue.forEach((op, i) => {
    engine.doc.collabReceive(op.data)
    const agent = agentBehind(link, op.client)
    if (agent) noteAgentEdit(link.tabId, agent, op.seq)
    if (heard && op.client && op.client !== link.client) for (const f of heard) f(op.client, op.seq, link.queue.length - 1 - i)
  })
  link.queue = []
  link.seq = link.queuedSeq
  // A change that was out with the relay when the connection dropped goes again, unless the
  // welcome's log already had it (the echo, not the change, was what got lost). This happens
  // before `refresh`, whose change notice sends what was typed while disconnected: that has to
  // follow these, not go twice beside them.
  if (link.recovering) for (const frame of [...link.sent.values()]) link.transport?.send(frame)
  engine.refresh()
  link.recovering = false
  link.reconnectTries = 0
  flush(link)
  update(link.tabId, { status: 'live', message: null })
  if (link.clean) void allSaved(link)
}

/** The sharer stopped. The tab stays, with a bar that says so and offers to save it (App.tsx,
 * web/WebApp.tsx). */
function ended(link: Link) {
  link.stopped = true
  const keep = isWeb ? 'download' : 'save'
  finishTyping(link.tabId)
  link.engine?.doc.collabStage()
  const host = keeperOf(link.tabId) ?? 'the person sharing'
  const pending = link.engine?.doc.collabPending()
  const refused = getEditor(link.tabId)?.refuses?.() ? ` What you’re typing in a cell didn’t reach ${host}, because the cell doesn’t allow it.` : ''
  finish(link, 'ended', `Sharing has stopped${pending ? `, and your last changes didn’t reach ${host}` : ''}.${refused} This copy is yours now; ${keep} a copy to keep ${pending ? 'them' : 'it'}.`)
}

/**
 * A guest came back, and the relay doesn't have the last change they heard: the sharer's file of
 * the session lost its end, say. So this copy may be the only one that has some of the document,
 * and it's left alone. The document as the sharer has it opens beside, by joining again with the
 * same seat. Only once that has everything does this copy stop following, as the person's own. If
 * it doesn't get there, it goes, and this copy tries to come back as before.
 */
async function startOver(link: Link) {
  link.connection += 1
  link.transport?.close()
  link.transport = null
  if (link.next || !link.invite) return
  const { tabId } = link
  const next: Link = { ...newLink(link.name), seat: link.seat }
  link.next = next
  const ws = useWorkspace.getState
  try {
    await follow(link.invite, next, ({ bytes, name, kind }) => {
      if (link.closed) throw new Error('Cancelled.')
      const id = openBeside(tabId, bytes, name.endsWith(`.${kind}`) ? name : `${stripExtension(name)}.${kind}`)
      if (!id) throw new Error('Writan can’t open this kind of document.')
      // Its editor loads though nobody looks at it yet.
      wakeTab(id)
      return id
    })
    for (const until = Date.now() + OPENING; !next.live; await new Promise((r) => setTimeout(r, 25))) {
      if (next.closed || next.recovering || link.closed || Date.now() > until) throw new Error('It didn’t open.')
    }
    if (link.closed) throw new Error('Cancelled.')
  } catch {
    if (next.tabId) dropTab(next)
    else finish(next, 'ended', null)
    link.next = null
    if (link.closed) return
    if (next.stopped) ended(link)
    else scheduleReconnect(link)
    return
  }
  const { invite, peers } = useCollab.getState()[tabId] ?? { invite: null, peers: [] }
  update(next.tabId, { invite })
  finishTyping(tabId)
  link.engine?.doc.collabStage()
  if (Math.max(link.seq, link.queuedSeq) === 0 && !link.engine?.doc.collabPending() && !getEditor(tabId)?.refuses?.()) {
    // It never had more than what was opened.
    const front = ws().activeId === tabId
    dropTab(link)
    if (front) ws().activate(next.tabId)
    return
  }
  const host = peers.find((p) => p.host)?.name ?? useCollab.getState()[next.tabId]?.peers.find((p) => p.host)?.name ?? 'The person sharing'
  finish(link, 'ended', `${host}’s document no longer has everything you saw in it. This is your own copy, with all of that and what you typed. ${host}’s is in the next tab.`)
  ws().markDirty(tabId, true)
}

/** Opens an unsaved document in the tab next to another, which stays in front. Its id. */
function openBeside(tabId: string, bytes: Uint8Array, name: string): string | null {
  const ws = useWorkspace.getState
  const { activeId } = ws()
  const id = ws().openUnsaved(bytes, name)
  if (!id) return null
  ws().activate(activeId)
  ws().moveTab(id, stripEntries(ws().tabs, activeId).findIndex((e) => e.members.some((t) => t.id === tabId)) + 1)
  return id
}

/** Leaves, and closes the tab without asking: nothing in it is the person's. */
function dropTab(link: Link) {
  link.transport?.send(JSON.stringify({ t: 'bye' }))
  finish(link, 'ended', null)
  const { markDirty, closeTab } = useWorkspace.getState()
  markDirty(link.tabId, false)
  void closeTab(link.tabId)
}

/** Stops sharing on this copy: it goes on as an ordinary unsaved document. */
function finish(link: Link, status: Share['status'], message: string | null) {
  if (link.closed) return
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
  if (link.role === 'host' && !link.agent && link.session) void (link.pausing ? pauseHost : unhost)(link.session)
  if (link.presenceTimer !== null) window.clearTimeout(link.presenceTimer)
  if (link.reconnectTimer !== null) window.clearTimeout(link.reconnectTimer)
  link.presenceTimer = null
  link.presenceMode = null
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
  finish(link, 'ended', `${keeperOf(link.tabId) ?? 'The person sharing'} removed you from this document${pending ? ', and your last changes didn’t reach the others' : ''}.${refused} This copy is yours now; ${isWeb ? 'download' : 'save'} a copy to keep it.`)
}

const ERRORS: Record<string, string> = {
  'bad-token': 'This invite isn’t valid any more. Ask for a new code.',
  'no-session': 'This document isn’t being shared any more.',
  'not-ready': 'This document isn’t being shared any more.',
  paused: 'The person sharing doesn’t have this document open right now.',
  // Only a copy with nowhere to start over hears it (`startOver`).
  'resync-required': 'The shared document changed too much while you were disconnected. Join again to go on.',
  version: 'The person sharing has a different version of Writan.',
}

function onMessage(link: Link, data: string, opened?: (snapshot: { bytes: Uint8Array; name: string; kind: string }) => string | null) {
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
  handleMessage(link, decoded.msg, null, opened, decoded.payload)
}

function handleMessage(
  link: Link,
  msg: Record<string, unknown>,
  rawData: string | null,
  opened?: (snapshot: { bytes: Uint8Array; name: string; kind: string }) => string | null,
  binaryPayload?: Uint8Array,
) {
  switch (msg.t) {
    case 'welcome': {
      const raw = msg.peers as Record<string, unknown>[]
      const peers = raw.map(peerOf)
      // An older relay doesn't hand out colors; then this copy keeps the one it asked for.
      const you: Peer = { client: link.client, name: link.name, color: (msg.color as string) || colorFor(link.name || link.client), host: link.role === 'host' }
      if (opened) {
        const session = msg.session as { name: string; kind: string }
        const bytes = binaryPayload ?? fromBase64(msg.snapshot as string)
        const tabId = opened({ bytes, name: session.name, kind: session.kind })
        if (!tabId) return finish(link, 'disconnected', 'Writan can’t open this kind of document.')
        link.tabId = tabId
        links.set(tabId, link)
        const now = useCollab.getState()[tabId]
        if (now) update(tabId, { you, peers })
        else useCollab.setState({ [tabId]: { role: 'guest', status: 'connecting', you, invite: null, code: null, addresses: [], peers, message: null } })
      } else {
        update(link.tabId, { peers, you })
      }
      raw.forEach((p, i) => p.presence != null && place(link.tabId, peers[i], p.presence))
      // Who left before this copy came, for the changes they made (Writan after 0.15.3).
      if (Array.isArray(msg.gone)) for (const g of msg.gone as Record<string, unknown>[]) if (typeof g.client === 'string' && typeof g.name === 'string') link.gone.set(g.client, peerOf({ ...g, color: '' }))
      // Who was let in before this copy went on sharing: they can come back, and be removed.
      if (Array.isArray(msg.away)) setAway(link, () => (msg.away as Record<string, unknown>[]).map((p) => peerOf({ ...p, color: colorFor(String(p.name)) })).slice(-MAX_AWAY))
      link.asleep = false
      // On a reconnect the welcome carries only ops past what this copy already applied or queued.
      // Preserve any ops queued before `attach` so a pre-attach drop never replays earlier history.
      const ops = msg.ops as Record<string, unknown>[]
      link.epoch = typeof msg.epoch === 'string' ? msg.epoch : ''
      link.h = typeof msg.h === 'string' ? msg.h : ''
      for (const op of ops) if (op.client === link.client && typeof op.id === 'string') link.sent.delete(op.id)
      const seenSeq = Math.max(link.seq, link.queuedSeq)
      const fresh = ops
        .map((op) => ({ data: JSON.stringify(op), client: typeof op.client === 'string' ? op.client : null, seq: Number(op.seq) || 0 }))
        .filter((op) => opened || op.seq > seenSeq)
      if (opened) link.queue = fresh
      else for (const op of fresh) link.queue.push(op)
      link.queuedSeq = Math.max(link.queuedSeq, Number(msg.seq) || 0)
      link.welcomed = true
      start(link)
      return
    }
    case 'op':
      if (!rawData) return
      if (typeof msg.h === 'string') link.h = msg.h
      if (msg.client === link.client && typeof msg.id === 'string') link.sent.delete(msg.id)
      if (msg.client !== link.client) for (const f of changeListeners.get(link.tabId) ?? []) f(msg.client as string)
      if (stopping.has(link.tabId)) stopping.get(link.tabId)!.heard = Date.now()
      if (!link.live || !link.engine) {
        link.queue.push({ data: rawData, client: typeof msg.client === 'string' ? msg.client : null, seq: Number(msg.seq) || 0 })
        link.queuedSeq = Number(msg.seq) || link.queuedSeq
        return
      }
      const agent = agentBehind(link, typeof msg.client === 'string' ? msg.client : null)
      if (agent) link.engine.doc.collabWatch(agent.client)
      if (link.engine.doc.collabReceive(rawData)) link.engine.refresh()
      link.seq = Number(msg.seq) || link.seq
      if (agent) noteAgentEdit(link.tabId, agent, link.seq)
      if (msg.client !== link.client) for (const f of appliedListeners.get(link.tabId) ?? []) f(msg.client as string, link.seq, 0)
      // The next change made here goes once the last one is back.
      flush(link)
      return
    case 'join': {
      const peers = useCollab.getState()[link.tabId]?.peers ?? []
      const peer = peerOf(msg)
      // Someone already here is renamed (the host who shared what only their agents were in).
      const known = peers.some((p) => p.client === peer.client)
      update(link.tabId, { peers: known ? peers.map((p) => (p.client === peer.client ? peer : p)) : [...peers, peer] })
      if (known) setPlaces(link.tabId, (now) => (now[peer.client] ? { ...now, [peer.client]: { ...now[peer.client], peer } } : now))
      else {
        arrive(link.tabId, peer, true)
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
      update(link.tabId, { peers: peers.filter((p) => p.client !== msg.client) })
      if (gone) {
        arrive(link.tabId, gone, false)
        link.gone.set(gone.client, gone)
        // An agent joins again with its person's seat, so they're who to remove.
        if (!gone.agent) setAway(link, (away) => [...away, gone].slice(-MAX_AWAY))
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
    case 'noted':
      link.noting.get(msg.id as number)?.()
      return
    case 'unkept':
      update(link.tabId, { unkept: msg.why as Share['unkept'] })
      return
    case 'kept':
      update(link.tabId, { unkept: undefined })
      return
    case 'pause':
      // An agent's copy that just left can still hear it.
      if (link.closed || link.role === 'host') return
      link.asleep = true
      return lostTransport(link, 'The person sharing closed the document.')
    case 'end':
      // An agent's copy that just left can still hear it, and its document is freed by then.
      if (link.closed) return
      return msg.reason === 'removed' ? removed(link) : ended(link)
    case 'error': {
      const code = msg.code as string
      if (code === 'bad-message' && link.welcomed) return
      if (code === 'removed' && link.recovering) return removed(link)
      if (code === 'resync-required' && link.recovering && canReconnect(link)) return void startOver(link)
      if (code === 'no-session' && link.recovering) return ended(link)
      // The relay closes the connection now, and the next try comes after that.
      if (code === 'paused' && link.recovering) return asleep(link)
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

/** Heard after someone else's change is applied, by a shared document's id. */
const appliedListeners = new Map<string, Set<(client: string, seq: number, left: number) => void>>()

/**
 * Calls `f` after each change someone else made has been applied to document `id`, with whose it
 * was and the relay's number for it: the changes from before this copy joined too, with how many
 * of those are still to be applied. Returns the undo.
 */
export function onApplied(id: string, f: (client: string, seq: number, left: number) => void): () => void {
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
    const others = (now.waiting ?? []).filter((r) => r.request !== req.request)
    update(tabId, { waiting: req.waiting ? [...others, req] : others })
  },
  published(session, p) {
    const tabId = hostTab(session)
    if (tabId) update(tabId, shown(p))
  },
})

/** Gives a shared tab a new code; the old one stops working. */
export async function newCode(tabId: string): Promise<void> {
  const link = links.get(tabId)
  if (!link || link.role !== 'host' || !link.session) return
  const { code } = await rotateCode(link.session)
  update(tabId, { code, message: null })
}

/** How many people who aren't here the host's panel lists. */
const MAX_AWAY = 100

function setAway(link: Link, f: (away: Peer[]) => Peer[]) {
  if (link.role === 'host') update(link.tabId, { away: f(useCollab.getState()[link.tabId]?.away ?? []) })
}

/** Whether the host can remove a peer: anyone but the agents on this computer. */
export const canRemove = (peer: Peer) => !ownAgents.has(peer.client)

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
  while (!getEditor(tabId) && Date.now() < until && useWorkspace.getState().tabs.some((t) => t.id === tabId)) await new Promise((r) => setTimeout(r, 25))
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
      // What the others start from is what's saved: anything done since the panel saved it
      // (while the relay started) is saved first. Agents alone start from what's there, saved
      // or not, and it stays unsaved.
      if (isPrivate) unsaved = !!now?.dirty
      else if (now?.path && now.dirty && !((await useWorkspace.getState().save(tabId)) && !useWorkspace.getState().tabs.find((t) => t.id === tabId)?.dirty)) {
        throw new Error('Save the document to share it. Everyone edits the saved file with you.')
      }
      // For the session's file (src-tauri/src/collab/store.rs): where the document is saved, and
      // what's there, unless this copy has more than that.
      const path = useWorkspace.getState().tabs.find((t) => t.id === tabId)?.path
      if (path) file = { path, sha: unsaved ? null : await diskDigest(tabId) }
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
      closed: (reason) => finish(link, 'disconnected', `Sharing stopped: ${reason}`),
    })
    if (link.closed) {
      transport.close()
      return
    }
    link.transport = transport
    if (isTauri) {
      // Desktop hosts always connect to their own built-in local relay, which speaks binary envelopes.
      const color = colorFor(link.name || link.client)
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
            snapshot: { name: title, kind: tab.kind, file: { ...file, ...BUILD } },
          },
          bytes,
        ),
      )
    } else {
      // Browser dev/test hosts may connect to an external or legacy relay that only accepts text hellos.
      hello(link, hosting.local.token, { hostKey: hosting.hostKey, snapshot: { name: title, kind: tab.kind, bytes: toBase64(bytes), file: { ...file, ...BUILD } } })
    }
  } catch (err) {
    if (link.session) void unhost(link.session)
    if (link.closed) return
    finish(link, 'disconnected', String((err as Error)?.message ?? err))
    throw err
  }
}

/** How long the title bar says that a document is shared again. */
const SAY_AGAIN = 8000

/**
 * Goes on sharing a tab's document, which was paused when its tab last closed or Writan quit
 * (`resumeShared` in paused.ts found it). The relay has the document as everyone left it, and that
 * takes the place of what the tab read from the file. Whoever was let in before comes back by
 * themselves.
 */
export async function goOn(tabId: string, paused: Paused): Promise<void> {
  const ws = useWorkspace.getState
  const tabNow = () => ws().tabs.find((t) => t.id === tabId)
  let found = paused
  if (found.t === 'changed') {
    const tab = tabNow()
    if (!tab?.path) return
    ws().activate(tabId)
    const choice = await showDialog({
      kind: 'warning',
      title: `“${tab.title}” was changed outside Writan while sharing was paused`,
      message: 'Keep the shared version to go on sharing with everyone. Your next save then replaces the file. Or use the file as it is now: sharing ends, and changes that are only in the shared version are deleted.',
      buttons: [
        { label: 'Use the File', value: 'file', danger: true },
        { label: 'Keep the Shared Version', value: 'shared', primary: true },
      ],
      // It asks again when the document is next opened.
      cancelValue: 'later',
    })
    if (choice === 'file') return forgetPaused(found.session)
    if (choice !== 'shared') return
    const again = await resumePaused(tabNow()?.path ?? tab.path, await diskDigest(tabId), true)
    if (again?.t !== 'open') return
    found = again
  }
  const { session, token, hostKey, localUrl, saved } = found
  if (!tabNow() || !getEditor(tabId) || links.has(tabId)) return pauseHost(session)
  const name = personName() || 'The person sharing'
  const link: Link = { ...newLink(name), tabId, role: 'host', session, token, invite: { url: localUrl, token }, clean: saved }
  links.set(tabId, link)
  useCollab.setState({ [tabId]: { role: 'host', status: 'connecting', you: null, invite: null, code: null, addresses: [], peers: [], message: null, waiting: [], again: true } })
  let own: Promise<Uint8Array> | null = null
  const opened = ({ bytes }: Opened) => {
    const tab = tabNow()!
    // What crash recovery kept of it while it was shared is all in the shared version. Anything else
    // that isn't saved was done here since. An editor takes its bytes before its first await.
    if (tab.dirty && !tab.wasShared) own = getEditor(tabId)?.getBytes() ?? null
    ws().reloadBytes(tabId, bytes, !saved)
    return tabId
  }
  const lost = (reason: string) => {
    link.pausing = true
    finish(link, 'disconnected', `Sharing stopped: ${reason}`)
  }
  try {
    const transport = await connect(localUrl, {
      message: (data) => onMessage(link, data, link.welcomed ? undefined : opened),
      binary: (frame) => onBinary(link, frame, link.welcomed ? undefined : opened),
      closed: lost,
    })
    if (link.closed) return transport.close()
    link.transport = transport
    hello(link, token, { hostKey })
    for (const until = Date.now() + OPENING; !link.live; await new Promise((r) => setTimeout(r, 25))) {
      if (link.closed) return
      if (Date.now() > until) throw new Error('Opening the document took too long.')
    }
  } catch (err) {
    return lost(String((err as Error)?.message ?? err))
  }
  window.setTimeout(() => update(tabId, { again: false }), SAY_AGAIN)
  const mine = await (own as Promise<Uint8Array> | null)?.catch(() => null)
  const tab = tabNow()
  if (mine && tab && openBeside(tabId, mine, `${tab.title} (your changes).${tab.kind}`)) {
    void showMessage('It has everyone’s changes from while it was shared. What you had changed in it since is in a copy in the next tab.', `“${tab.title}” is shared again`)
  }
  await letBackIn(link)
}

/** Has whoever was let in before find this computer again. Tried for as long as it's shared. */
async function letBackIn(link: Link) {
  while (!link.closed) {
    try {
      const p = await publish(link.session!, link.invite!)
      if (!link.closed) update(link.tabId, shown(p))
      return
    } catch (err) {
      console.warn('Sharing again:', err)
      await new Promise((r) => setTimeout(r, 30_000))
    }
  }
}

/** The file has all of what this copy just got from the relay, so there's nothing to save. */
async function allSaved(link: Link) {
  link.clean = false
  const { seq, tabId } = link
  while (!getEditor(tabId)) {
    if (link.closed) return
    await new Promise((r) => setTimeout(r, 10))
  }
  // Unless something was done since.
  if (link.seq !== seq || link.engine?.doc.collabPending()) return
  getEditor(tabId)?.markSaved?.()
  useWorkspace.getState().markDirty(tabId, false)
}

/**
 * Joins a document someone shared, from its six-digit code or its link: opens it in a new tab
 * once it arrives. With a code, `onWords` gets the two words to compare with the person sharing,
 * once they've been asked.
 */
export async function join(codeOrLink: string, name: string, cancelled: () => boolean = () => false, onOpened?: () => void, onWords?: (words: string) => void): Promise<void> {
  const code = parseCode(codeOrLink)
  const found = code ? await findInvite(code) : { invite: parseInvite(codeOrLink), link: codeOrLink.trim() }
  if (cancelled()) return
  const invite = found.invite
  if (!invite) throw new Error('That isn’t a code or a link. A code is six digits.')
  const tabId = await follow(invite, newLink(name), ({ bytes, name: fileName, kind }) => {
    // Given up on (the dialog closed) while connecting: leave without opening anything.
    if (cancelled()) throw new Error('Cancelled.')
    const file = fileName.endsWith(`.${kind}`) ? fileName : `${stripExtension(fileName)}.${kind}`
    const id = SHAREABLE.has(kind) ? useWorkspace.getState().openUnsaved(bytes, file) : null
    if (!id) throw new Error('Writan can’t open this kind of document.')
    onOpened?.()
    return id
  }, {}, onWords)
  update(tabId, { invite: found.link })
}

/** Whether this copy can pick the session back up itself. A person's can; an agent joins again. */
function canReconnect(link: Link): boolean {
  return link.role === 'guest' && !link.agent && !!link.invite && !!link.token && (!link.invite.p2p || !!link.seat)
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
  link.presenceMode = null
  setPlaces(link.tabId, () => null)
  const host = hostName(link)
  update(link.tabId, { status: 'connecting', message: `Lost the connection to ${host}. Reconnecting… Keep editing: your changes go once it’s back.`, waiting: [] })
  if (link.asleep) asleep(link)
  if (!hold) scheduleReconnect(link)
}

const hostName = (link: Link) => useCollab.getState()[link.tabId]?.peers.find((p) => p.host)?.name || 'the person sharing'

/** The sharer closed the document, or quit. It goes on once they open it again. */
function asleep(link: Link) {
  link.asleep = true
  const host = hostName(link)
  update(link.tabId, { message: `${host[0].toUpperCase()}${host.slice(1)} closed the document. Keep editing: your changes go once ${host} opens it again.` })
}

/** Tries again soon, then with a backing-off wait. A host that has gone for good is found out when its endpoint answers; one that is only unreachable is worth waiting for. */
function scheduleReconnect(link: Link) {
  if (link.closed || !link.recovering || link.reconnectTimer !== null) return
  const wait = Math.min(750 * 2 ** link.reconnectTries, link.asleep ? 30_000 : 15_000)
  link.reconnectTries += 1
  link.reconnectTimer = window.setTimeout(() => {
    link.reconnectTimer = null
    void reconnect(link)
  }, wait)
}

/** Whether another try can't help: the host answered that this copy or document is gone. */
function reconnectFatal(message: string): boolean {
  return /know this copy|didn.t let you in|expired|different version/i.test(message)
}

/** One reconnect attempt. The same client id goes in the hello, so the relay takes the old connection's place and answers with the whole log; `start` applies only what this copy hasn't seen and replays what the relay never took. */
async function reconnect(link: Link) {
  if (link.closed || !link.recovering || !link.invite || !link.token) return
  const invite = link.invite
  const connection = ++link.connection
  // The attempt is current until another drop starts one after it. It stays current once it's
  // live (`recovering` is false then): its messages are the document's again.
  const current = () => !link.closed && link.connection === connection
  const events = {
    message: (data: string) => {
      if (current()) onMessage(link, data)
    },
    binary: (frame: Uint8Array) => {
      if (current()) onBinary(link, frame)
    },
    closed: () => {
      if (!current()) return
      link.transport = null
      link.welcomed = false
      if (link.recovering) scheduleReconnect(link)
      else lostTransport(link, 'Lost the connection to the person sharing.')
    },
  }
  try {
    const as = invite.p2p && link.seat ? { seat: link.seat, resume: true } : undefined
    const opened = invite.p2p ? await connectP2p(invite.url, link.name, events, as) : await connect(invite.url, events).then((transport) => ({ transport, token: invite.token, seat: '' }))
    if (!current()) {
      opened.transport.close()
      return
    }
    link.transport = opened.transport
    link.token = opened.token
    if (opened.seat) link.seat = opened.seat
    hello(link, opened.token, { since: Math.max(link.seq, link.queuedSeq), ...(link.epoch && link.h ? { epoch: link.epoch, h: link.h } : {}) })
  } catch (err) {
    if (!current()) return
    const message = String((err as Error)?.message ?? err)
    if (/removed you/.test(message)) return removed(link)
    // They stopped sharing while this copy was away.
    if (/isn.t shared any more/.test(message)) return ended(link)
    if (/have this document open/.test(message)) asleep(link)
    if (reconnectFatal(message)) {
      const why = /different version/.test(message) ? 'The person sharing has a different version of Writan now, so this copy can’t follow theirs any more.' : 'Couldn’t reconnect to the person sharing.'
      finish(link, 'disconnected', `${why} Your copy is still here; save a copy to keep your changes.`)
      return
    }
    scheduleReconnect(link)
  }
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
async function follow(invite: Invite, link: Link, open: (doc: Opened) => string, extra: Record<string, unknown> = {}, onWords?: (words: string) => void): Promise<string> {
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
    // Whoever answers can say anything until the two words are compared, so nothing they write is
    // shown: it could be "your words are …".
    const events: TransportEvents = {
      words: onWords,
      message: (data: string) => {
        if (first) {
          // Until the welcome, an error means the link didn't work.
          const msg = JSON.parse(data) as { t: string; code?: string }
          // It can end before the document has come.
          if (msg.t === 'end') msg.code = 'no-session'
          if (msg.t === 'error' || msg.t === 'end') {
            link.closed = true
            link.transport?.close()
            reject(new Error(ERRORS[msg.code ?? ''] ?? 'Couldn’t join.'))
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
    // person's seat.
    const as = link.agent && invite.seat ? { seat: invite.seat, agent: link.agent } : link.seat ? { seat: link.seat, resume: true } : undefined
    const opening = invite.p2p ? connectP2p(invite.url, link.name, events, as) : connect(invite.url, events).then((transport) => ({ transport, token: invite.token, seat: '' }))
    link.abort = (reason) => {
      if (first) reject(new Error(reason))
    }
    opening
      .then(({ transport, token, seat }) => {
        // Given up on while connecting or waiting to be let in.
        if (link.closed) return transport.close()
        link.transport = transport
        link.token = token
        if (!link.agent && seat) link.seat = seat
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
  const link = links.get(tabId)
  if (!link) {
    useCollab.setState((s) => {
      const { [tabId]: _gone, ...rest } = s
      return rest
    }, true)
    return
  }
  link.transport?.send(JSON.stringify({ t: link.role === 'host' ? 'end' : 'bye' }))
  finish(link, 'ended', null)
  useCollab.setState((s) => {
    const { [tabId]: _gone, ...rest } = s
    return rest
  }, true)
}

/** A shared tab closes: a host's sharing pauses, and goes on when the document is open again
 * (`goOn`). What only agents are in ends, and a guest leaves. */
function pause(tabId: string) {
  const link = links.get(tabId)
  if (link?.role === 'host' && !useCollab.getState()[tabId]?.private) {
    link.pausing = true
    link.transport?.send(JSON.stringify({ t: 'pause' }))
    finish(link, 'ended', null)
  }
  stop(tabId)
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
  start(link)
  return () => {
    if (link.engine !== engine) return
    // The tab closed or loaded other bytes (revert, an older version): this copy can't follow
    // the others any more. One that closed has paused by now (below).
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
async function settled(tabId: string): Promise<boolean> {
  const link = links.get(tabId)
  if (!link || link.role !== 'guest' || keeperOf(tabId) === null) return false
  const until = Date.now() + 3000
  finishTyping(tabId)
  for (;;) {
    const all = putIn(tabId)
    if (link.closed || !link.engine) return false
    // A change with no steps (an `extra` alone) only counts as waiting once it's queued.
    flush(link)
    if (!link.engine.doc.collabPending()) return all
    if (Date.now() > until) return false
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
  if (!link || link.role !== 'host' || (!link.live && !stopping.has(tabId))) return () => {}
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
collabRuntime.skipCollecting = () => stopping.forEach((c) => (c.skip = true))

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
  if (link?.role !== 'host' || !link.live) return
  flush(link)
  for (const until = Date.now() + NOTE_WITHIN; link.live && link.engine?.doc.collabPending() && Date.now() < until; ) await new Promise((r) => setTimeout(r, 5))
}
collabHooks.beforeSaving = beforeSaving

/**
 * A shared document's own file at `path` is about to be replaced. The session's file on this
 * computer (src-tauri/src/collab/store.rs) notes it before, and once it has been, so that it can
 * tell after a crash how far that got.
 *
 * Call this at the moment the bytes are taken, since it says how many changes they have. After a
 * Save As, `path` is another file than before, and the document's from then on. Null when there's
 * nothing to note: the bytes have a change the relay hasn't taken, which the session's file couldn't
 * name. Otherwise call the result right before each write,
 * with the bytes and the digest of what they replace, and what that gives once they're written.
 */
function saving(tabId: string, path: string): ((bytes: Uint8Array, old: string | null) => Promise<() => void>) | null {
  const link = links.get(tabId)
  if (link?.role !== 'host' || !link.live) return null
  if (!link.engine || link.engine.doc.collabPending()) return null
  const seq = link.seq
  return async (bytes, old) => {
    const sha = await digest(bytes)
    const id = ++link.saves
    const send = (msg: Record<string, unknown>) => link.transport?.send(JSON.stringify({ ...msg, seq, sha, path }))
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
    return () => send({ t: 'saved' })
  }
}
collabHooks.saving = saving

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
    return confirmDialog(`The cell you’re typing in doesn’t allow that value, so it hasn’t reached ${host}. To send it, stay and change it first.`, { title: 'Leave without what you’re typing?', okLabel: 'Leave Anyway', danger: true })
  }
  return confirmDialog(`Your last changes haven’t reached ${host} yet. If you leave now, they stay only in this copy. ${isWeb ? 'Download' : 'Save'} a copy to keep them.`, { title: 'Leave before your changes are sent?', okLabel: 'Leave Anyway', danger: true })
}

// Browser tests can't make QUIC or a WebSocket drop on cue. This does what the drop does in the
// sharing state machine: `hold` keeps automatic retrying off until `reconnect` runs.
if (import.meta.env.DEV || import.meta.env.VITE_TEST_HOOKS) {
  Object.assign(window, {
    __collabTest: {
      collect,
      leave: stop,
      pending: (tabId: string) => !!links.get(tabId)?.engine?.doc.collabPending(),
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

// A shared tab that closes, however it closes (before its document finished opening too), pauses
// its sharing, or leaves someone else's.
useWorkspace.subscribe((state, prev) => {
  if (state.tabs === prev.tabs) return
  for (const tabId of [...links.keys()]) {
    // An agent's copy has no tab; it leaves when the agent does.
    if (!tabId.startsWith('agent:') && !state.tabs.some((t) => t.id === tabId)) pause(tabId)
  }
})
