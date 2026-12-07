// The page's side of Writan's MCP server (src-tauri/src/collab/mcp.rs). Agents' `tools/list` and
// `tools/call` arrive here over a WebSocket to the relay's server, which only this computer can
// open, and the answers go back the same way. The connection goes through transport.ts like a
// shared document's, so in the browser it reaches the standalone relay the same way.

import { isTauri } from '../../lib/platform'
import { browserRelay, connect, type Transport } from '../connect'
import { resetNative } from '../state'
import { track } from '../../state/analytics'
import { agentOf } from '../../lib/analytics/events'
import { NO_SYNC, useAgentsStatus, type AgentsStatus } from './status'
import type { AgentSession } from './tools'

export { useAgentsStatus, type AgentsStatus }

let toolsPromise: Promise<typeof import('./tools')> | null = null
const loadTools = () => (toolsPromise ??= import('./tools'))
let identityPromise: Promise<typeof import('./identity')> | null = null
const loadIdentity = () => (identityPromise ??= import('./identity'))

let bridge: Transport | null = null
/** Bumped by every start and stop, so a start that a later one overtook lets its connection go. */
let generation = 0
/** How many times agents have started, so a check can tell which sync it came after. */
let syncs = 0
const sessions = new Map<string, AgentSession>()

interface Call {
  t: 'call'
  id: number
  session: string
  agent: string | null
  client: string
  /** Whether the agent connected from this computer. */
  local?: boolean
  method: string
  params: { name?: string; arguments?: Record<string, unknown> } | null
}

async function answer(call: Call): Promise<unknown> {
  const [{ AgentSession, listTools, RENAMED, runTool, ToolError, TOOLS }, { agentFrom }] = await Promise.all([loadTools(), loadIdentity()])
  if (call.method === 'tools/list') return { tools: listTools() }
  let session = sessions.get(call.session)
  if (!session) {
    const agent = agentFrom(call.agent, call.client)
    session = new AgentSession(agent)
    sessions.set(call.session, session)
    track('agent_connected', { agent: agentOf(agent.id), local: call.local === true })
  }
  const name = call.params?.name ?? ''
  if (!TOOLS.some((t) => t.name === name)) return { content: [{ type: 'text', text: `Writan has no tool ${name}.${RENAMED[name] ? ` Use ${RENAMED[name]}.` : ''}` }], isError: true }
  try {
    const { text, pictures = [] } = await runTool(session, name, call.params?.arguments ?? {}, call.local === true)
    return { content: [{ type: 'text', text }, ...pictures.map((p) => ({ type: 'image', data: p.data, mimeType: p.mimeType }))] }
  } catch (err) {
    // A mistake the agent can fix comes back as the tool's answer, so it can try again.
    const text = err instanceof ToolError ? err.message : `Something went wrong: ${String((err as Error)?.message ?? err)}`
    return { content: [{ type: 'text', text }], isError: true }
  }
}

/** A message from the relay's server, answered on the connection it came on. */
function onMessage(data: string, from: () => Transport | null) {
  let msg: Call | { t: 'end'; session: string }
  try {
    msg = JSON.parse(data)
  } catch {
    return
  }
  if (msg.t === 'end') {
    sessions.get(msg.session)?.end()
    sessions.delete(msg.session)
    return
  }
  if (msg.t !== 'call') return
  const call = msg
  void answer(call).then((result) => from()?.send(JSON.stringify({ t: 'result', id: call.id, result })))
}

/**
 * Lets agents in: starts the MCP server (the relay's, which starts if nothing is shared yet) with
 * `token` in its URL, and connects this page to it.
 */
export async function startAgents(token: string): Promise<void> {
  stopBridge()
  const mine = generation
  useAgentsStatus.setState({ state: 'starting', message: null, sync: NO_SYNC })
  try {
    let base: string
    let key: string
    let network: string[] = []
    if (isTauri) {
      await resetNative()
      const { invoke } = await import('@tauri-apps/api/core')
      const info = await invoke<{ port: number; bridgeKey: string; addresses: string[] }>('agents_enable', { token })
      base = `127.0.0.1:${info.port}`
      key = info.bridgeKey
      network = info.addresses.map((a) => `http://${a}:${info.port}/mcp/${token}`)
    } else {
      // The browser uses the standalone relay (cargo run --example collab_relay -- --mcp …).
      base = browserRelay().replace(/^wss?:\/\//, '')
      key = localStorage.getItem('workspace.agentsBridgeKey') ?? ''
    }
    let t: Transport | null = null
    t = await connect(`ws://${base}/bridge/${key}`, {
      message: (data) => onMessage(data, () => t),
      closed: (reason) => {
        // Only the connection in use: one that a newer start replaced closes quietly.
        if (!t || bridge !== t) return
        bridge = null
        endSessions()
        if (useAgentsStatus.getState().state === 'on') useAgentsStatus.setState({ state: 'error', message: `Agents can’t reach Writan any more: ${reason}` })
      },
    })
    if (mine !== generation) {
      t.close()
      return
    }
    bridge = t
    useAgentsStatus.setState({ state: 'on', local: `http://${base}/mcp/${token}`, network, message: null, sync: { ...NO_SYNC, run: ++syncs, running: isTauri } })
    if (isTauri) {
      // After an update (or a new address or port), an agent set up before may hold an older
      // address or skill: bring the ones that have one up to date. Settings › AI shows the ones
      // that couldn't be, rather than calling them connected.
      const [{ invoke }, { default: skill }] = await Promise.all([
        import('@tauri-apps/api/core'),
        import('./SKILL.md?raw'),
      ])
      void invoke<{ updated: string[]; failed: { agent: string; message: string }[] }>('agents_sync', { url: `http://${base}/mcp/${token}`, skill })
        .then(({ updated, failed }) => {
          if (updated.length) console.info(`Agents updated: ${updated.join(', ')}`)
          return { failed: Object.fromEntries(failed.map((f) => [f.agent, f.message])) as Record<string, string>, error: null as string | null }
        })
        .catch((err) => ({ failed: {} as Record<string, string>, error: String((err as Error)?.message ?? err) }))
        .then(({ failed, error }) => {
          // An agent set up again while it ran keeps that: Connect wrote the current address.
          if (mine !== generation) return
          const now = useAgentsStatus.getState().sync
          for (const id of now.repaired) delete failed[id]
          useAgentsStatus.setState({ sync: { ...now, running: false, failed, error } })
        })
    }
  } catch (err) {
    if (mine === generation) useAgentsStatus.setState({ state: 'error', message: String((err as Error)?.message ?? err) })
  }
}

function endSessions() {
  for (const s of sessions.values()) s.end()
  sessions.clear()
}

function stopBridge() {
  generation++
  bridge?.close()
  bridge = null
  endSessions()
}

/** Stops letting agents in; the ones in documents leave them. */
export async function stopAgents(): Promise<void> {
  stopBridge()
  useAgentsStatus.setState({ state: 'off', local: null, network: [], message: null, sync: NO_SYNC })
  if (isTauri) {
    const { invoke } = await import('@tauri-apps/api/core')
    await invoke('agents_disable').catch(() => {})
  }
}

/** Keeps agents' access as Settings › AI has it: on at launch if it was on, and following the
 * switch and the address from then on. Returns the undo. */
export function followAiSettings(settings: { getState(): { agents: boolean; token: string }; subscribe(f: (s: { agents: boolean; token: string }, prev: { agents: boolean; token: string }) => void): () => void }): () => void {
  const { agents, token } = settings.getState()
  if (agents) void startAgents(token)
  return settings.subscribe((s, prev) => {
    if (s.agents === prev.agents && s.token === prev.token) return
    if (s.agents) void startAgents(s.token)
    else if (prev.agents) void stopAgents()
  })
}
