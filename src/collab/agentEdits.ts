// Undoing an AI agent's edits, for the person whose document it works in. An agent works in a
// copy of its own (session.ts), so the person's undo doesn't reach what it did. Their engine keeps
// the changes since an agent's first (crates/office-engine/src/trail.rs) and takes an agent's
// back on its own, merged around everyone else's. This keeps which agents made edits in each tab
// and when, so the last edit can go by itself. It stays after the agent leaves, until the tab's
// document closes or is opened again.

import { create } from 'zustand'
import { tabEngines, type CollabEngine, type Peer } from './state'

/** Changes less than this apart are one edit: a tool can make many, one for each cell it writes. */
const ONE_EDIT = 1500
/** Edits kept apart for each agent. Past it, the oldest join. */
const EDITS_KEPT = 200

export interface AgentEdits {
  /** As people here see it (“Claude”, “Yoav’s Claude”). An agent that left and came back is one. */
  name: string
  agent: string
  color: string
  /** The copies it worked in. */
  clients: string[]
  /** Each edit's first change, by the relay's number, and when its last came. */
  edits: { from: number; at: number }[]
}

/** The agents that have edited each tab's document, by tab id. */
export const useAgentEdits = create<Record<string, AgentEdits[]>>(() => ({}))

/** The tab whose agents' edits can be picked from to undo, and whether it opened because the
 * person had nothing of their own to undo. */
export const useAgentUndo = create<{ tabId: string | null; asked: boolean }>(() => ({ tabId: null, asked: false }))

/** An agent's change, the relay's `seq`, was applied to a tab's document. */
export function noteAgentEdit(tabId: string, peer: Peer, seq: number, now = Date.now()) {
  if (!peer.agent) return
  // Before anyone asks for it.
  void loadAgentUndo(tabId)
  const all = useAgentEdits.getState()[tabId] ?? []
  const old = all.find((a) => a.name === peer.name)
  const last = old?.edits.at(-1)
  let edits = old?.edits ?? []
  if (last && now - last.at < ONE_EDIT) edits = [...edits.slice(0, -1), { ...last, at: now }]
  else edits = [...edits, { from: seq, at: now }]
  if (edits.length > EDITS_KEPT) edits = [edits[0], ...edits.slice(2)]
  const clients = old?.clients.includes(peer.client) ? old.clients : [...(old?.clients ?? []), peer.client]
  const next: AgentEdits = { name: peer.name, agent: peer.agent, color: peer.color || old?.color || '', clients, edits }
  useAgentEdits.setState({ [tabId]: old ? all.map((a) => (a === old ? next : a)) : [...all, next] })
}

/** The tab's document closed, or was opened again from other bytes. */
export function forgetAgentEdits(tabId: string) {
  if (useAgentUndo.getState().tabId === tabId) useAgentUndo.setState({ tabId: null })
  if (useAgentEdits.getState()[tabId]) useAgentEdits.setState(({ [tabId]: _gone, ...rest }) => rest, true)
}

/** What undoing did, or would: `changed` is 0 when there's nothing (left) to undo, and `kept`
 * counts what stays because someone else has changed the same thing since. */
export interface Undone {
  changed: number
  kept: number
}

function undo(engine: CollabEngine, a: AgentEdits, from: number, dry: boolean): Undone {
  const [changed, kept] = engine.doc.collabUndo(a.clients.join('\n'), from, dry)
  return { changed, kept }
}

/** Loads the code for undoing agents' edits in a tab. Null when it's there already. */
export function loadAgentUndo(tabId: string): Promise<void> | null {
  const engine = tabEngines.get(tabId)
  return !engine || engine.commandsHere ? null : engine.loadCommands().catch((err) => console.warn('[engine]', err))
}

/** What undoing all of an agent's edits in a tab would do. */
export function agentEditsLeft(tabId: string, a: AgentEdits): Undone {
  const engine = tabEngines.get(tabId)
  return engine ? undo(engine, a, 0, true) : { changed: 0, kept: 0 }
}

/** Takes back an agent's edits in a tab, the last or all of them, as one change of the person's
 * that their own undo takes back. Nobody else's edits change. */
export function undoAgentEdits(tabId: string, a: AgentEdits, which: 'last' | 'all'): Undone {
  const engine = tabEngines.get(tabId)
  if (!engine) return { changed: 0, kept: 0 }
  let from = 0
  if (which === 'last') {
    // The last that's still there: those after it are undone already.
    from = a.edits.findLast((edit) => undo(engine, a, edit.from, true).changed)?.from ?? 0
  }
  const done = undo(engine, a, from, false)
  // The refresh tells the engine's listeners, which send the change.
  if (done.changed) engine.refresh()
  return done
}

/** The person undid with nothing of their own left to undo: offers the agents' edits. */
export async function offerAgentUndo(tabId: string) {
  if (!useAgentEdits.getState()[tabId]) return
  await loadAgentUndo(tabId)
  const agents = useAgentEdits.getState()[tabId]
  if (agents?.some((a) => agentEditsLeft(tabId, a).changed)) useAgentUndo.setState({ tabId, asked: true })
}
