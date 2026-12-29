// The page's side of Writan's MCP server (src-tauri/src/collab/mcp.rs). Agents' `tools/list` and
// `tools/call` arrive here over a WebSocket to the server, which only this computer can open, and
// the answers go back the same way. In the app the server runs on its own and can keep running after
// Writan quits (background.rs); in the browser it's the standalone relay's. The connection goes
// through transport.ts like a shared document's. The page also sends the server its list of
// tools, which the server gives agents while Writan is closed.

import { isTauri } from '../../lib/platform'
import { parseRemotePath } from '../../lib/remote'
import { useWorkspace } from '../../state/workspace'
import { browserRelay, connect, type Transport } from '../connect'
import { resetNative } from '../state'
import { track } from '../../state/analytics'
import { agentOf } from '../../lib/analytics/events'
import { inOrder, useAgentsStatus, type AgentsStatus } from './status'
import type { AgentSession } from './tools'

export { useAgentsStatus, type AgentsStatus }

let toolsPromise: Promise<typeof import('./tools')> | null = null
const loadTools = () => (toolsPromise ??= import('./tools'))
let identityPromise: Promise<typeof import('./identity')> | null = null
const loadIdentity = () => (identityPromise ??= import('./identity'))

let bridge: Transport | null = null
/** Bumped by every start and stop, so a start that a later one overtook lets its connection go. */
let generation = 0
const sessions = new Map<string, AgentSession>()

interface Call {
  t: 'call'
  id: number
  session: string
  agent: string | null
  /** The ask Writan started the agent for (`?ask=` in its address; agents/ask.ts). */
  ask?: string | null
  client: string
  /** Whether the agent connected from this computer, or from `machine` when it's set. */
  local?: boolean
  /** Set for an agent on another computer this one opens files from (lib/remote.ts). */
  machine?: string
  method: string
  params: { name?: string; arguments?: Record<string, unknown> } | null
}

/** Runs a call and gives its answer. `open` says whether agents are still let in the way it came. */
async function answer(call: Call, open: () => boolean): Promise<unknown> {
  const [{ AgentSession, RENAMED, runTool, ToolError, TOOLS }, { agentFrom }] = await Promise.all([loadTools(), loadIdentity()])
  // Turned off while those loaded: a new session now would be one nothing ends.
  if (!open()) return { content: [{ type: 'text', text: 'Agents aren’t let in any more.' }], isError: true }
  if (call.method === 'tools/list') return { tools: TOOLS }
  // Another computer's agents start their own sessions, which can't share an id with this one's.
  const key = call.machine ? `${call.machine}/${call.session}` : call.session
  let session = sessions.get(key)
  if (!session) {
    const agent = agentFrom(call.agent, call.client)
    session = new AgentSession(agent)
    // An agent on another computer sees only the documents opened from it, and its own.
    if (call.machine) session.machine = call.machine
    sessions.set(key, session)
    // Sessions come rarely, so ask.ts loads only once an agent connects.
    if (call.ask) session.ask = (await import('./ask')).claimAsk(call.ask, agent.id, session)
    track('agent_connected', { agent: agentOf(agent.id), local: call.local === true })
  }
  const name = call.params?.name ?? ''
  if (!TOOLS.some((t) => t.name === name)) return { content: [{ type: 'text', text: `Writan has no tool ${name}.${RENAMED[name] ? ` Use ${RENAMED[name]}.` : ''}` }], isError: true }
  try {
    // For an agent on another computer, `local` is that computer's check: whether it's on it.
    const { text, pictures = [] } = await runTool(session, name, call.params?.arguments ?? {}, call.local === true)
    return { content: [{ type: 'text', text }, ...pictures.map((p) => ({ type: 'image', data: p.data, mimeType: p.mimeType }))] }
  } catch (err) {
    // A mistake the agent can fix comes back as the tool's answer, so it can try again.
    const text = err instanceof ToolError ? err.message : `Something went wrong: ${String((err as Error)?.message ?? err)}`
    return { content: [{ type: 'text', text }], isError: true }
  }
}

/** A message from the relay's server, answered on the connection it came on. */
function onMessage(data: string, from: () => Pick<Transport, 'send'> | null, open: () => boolean, machine?: string) {
  let msg: Call | { t: 'end'; session: string }
  try {
    msg = JSON.parse(data)
  } catch {
    return
  }
  if (msg.t === 'end') {
    const key = machine ? `${machine}/${msg.session}` : msg.session
    sessions.get(key)?.end()
    sessions.delete(key)
    return
  }
  if (msg.t !== 'call') return
  // Only the channel says which computer a call came from.
  const call: Call = machine ? { ...msg, machine } : { ...msg, machine: undefined }
  void answer(call, open).then((result) => from()?.send(JSON.stringify({ t: 'result', id: call.id, result })))
}

/** Tells the server which tools there are, for agents that ask while Writan is closed. */
async function sendTools(to: Transport | null) {
  if (!to) return
  const { TOOLS } = await loadTools()
  if (bridge === to) to.send(JSON.stringify({ t: 'tools', tools: TOOLS }))
}

/**
 * Lets agents in: starts the MCP server, and connects this page to it. The app's server is at
 * `/mcp`; the browser's standalone relay is at `/mcp/<token>`. With `background`, an agent's call
 * while Writan is closed opens it.
 */
export async function startAgents(token: string, background = false): Promise<void> {
  stopBridge()
  const mine = generation
  useAgentsStatus.setState({ state: 'starting', message: null })
  try {
    let base: string
    let key: string
    let path: string
    if (isTauri) {
      // Queued at once, so a switch flipped while this waits comes after it.
      const info = await inOrder(async (invoke) => {
        await resetNative()
        return invoke<{ port: number; bridgeKey: string }>('agents_enable', { background })
      })
      base = `127.0.0.1:${info.port}`
      key = info.bridgeKey
      path = '/mcp'
    } else {
      // The browser uses the standalone relay (cargo run -p collab-relay -- --mcp …).
      base = browserRelay().replace(/^wss?:\/\//, '')
      key = localStorage.getItem('workspace.agentsBridgeKey') ?? ''
      path = `/mcp/${token}`
    }
    let t: Transport | null = null
    t = await connect(`ws://${base}/bridge/${key}`, {
      message: (data) => onMessage(data, () => t, () => mine === generation),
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
    void sendTools(t)
    const local = `http://${base}${path}`
    useAgentsStatus.setState({ state: 'on', local, message: null })
    if (isTauri) {
      // After an update (or a new port), an agent set up before may hold an older address, like
      // one with the secret older versions put in it, or the skill older versions installed:
      // bring its address up to date and take that skill out.
      const { invoke } = await import('@tauri-apps/api/core')
      void invoke<string[]>('agents_sync', { url: local })
        .then((updated) => updated.length && console.info(`Agents updated: ${updated.join(', ')}`))
        .catch(() => {})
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
  useAgentsStatus.setState({ state: 'off', local: null, message: null })
  if (isTauri) {
    await inOrder((invoke) => invoke('agents_disable')).catch(() => {})
  }
}

interface Followed {
  agents: boolean
  token: string
  background: boolean
}

/** Keeps agents' access as Settings › AI has it: on at launch if it was on, and following the
 * switches and the address from then on. Returns the undo. */
export function followAiSettings(settings: { getState(): Followed; subscribe(f: (s: Followed, prev: Followed) => void): () => void }): () => void {
  const { agents, token, background } = settings.getState()
  if (agents) void startAgents(token, background)
  return settings.subscribe((s, prev) => {
    if (s.agents !== prev.agents || s.token !== prev.token) {
      if (s.agents) void startAgents(s.token, s.background)
      else if (prev.agents) void stopAgents()
      return
    }
    if (s.agents && isTauri && s.background !== prev.background) {
      void inOrder((invoke) => invoke('agents_set_background', { on: s.background })).catch((err) => {
        useAgentsStatus.setState({ state: 'error', message: String(err) })
      })
    }
  })
}

// ── Agents on the person's other computers

let bridgeCalls: Promise<unknown> = Promise.resolve()

/** Tells the app about bridges, one call at a time in the order the page asked, so that after a quick
 * switch off and on it has what was said last. */
function tellBridges(cmd: 'remote_bridge' | 'remote_bridge_machines', args: Record<string, unknown>) {
  bridgeCalls = bridgeCalls.then(async () => (await import('@tauri-apps/api/core')).invoke(cmd, args)).catch(() => {})
}

/**
 * Lets agents on servers and paired computers (lib/remote.ts) into the documents opened from those computers.
 * Their calls reach this page through the app (`remote_bridge`), each with the machine it came
 * from, and the answers go back with `remote_bridge_send`. Only computers this page has tabs
 * from get a bridge (`remote_bridge_machines`), so their agents reach the app that has their
 * files open. `refresh` asks the app to reach them again, after a new one is added. `stop` turns
 * those agents away at once, and has the app close the bridges.
 */
export function startRemoteBridge(): { refresh(): void; stop(): void } {
  let stopped = false
  let unwatch = () => {}
  /** Tells the app the computers again, even if they're the same. */
  let retell = () => {}
  const heard = new Set<string>()
  let register: Promise<(() => void) | null> = (async () => {
    const { Channel, invoke } = await import('@tauri-apps/api/core')
    const reply = (machine: string) => ({
      send: (data: string | Uint8Array) => {
        if (stopped || typeof data !== 'string') return
        void invoke('remote_bridge_send', { machine, data }).catch(() => {})
      },
    })
    const events = new Channel<{ machine: string; data: string }>((m) => {
      if (stopped || !m?.machine) return
      if (!heard.has(m.machine)) {
        heard.add(m.machine)
        // That computer lists these tools to its agents.
        void loadTools().then(({ TOOLS }) => reply(m.machine).send(JSON.stringify({ t: 'tools', tools: TOOLS })))
      }
      onMessage(m.data, () => reply(m.machine), () => !stopped, m.machine)
    })
    const again = () => tellBridges('remote_bridge', { events })
    if (stopped) return null
    again()
    // The computers this page has tabs from, restored ones included, told again when they change.
    // Told once even without any: a page before this one may have had some.
    let told: string | null = null
    let seen: unknown = null
    const tell = () => {
      const tabs = useWorkspace.getState().tabs
      if (tabs === seen) return
      seen = tabs
      const machines = [...new Set(tabs.flatMap((t) => parseRemotePath(t.path ?? '')?.id ?? []))].sort()
      if (stopped || machines.join() === told) return
      told = machines.join()
      tellBridges('remote_bridge_machines', { machines })
    }
    tell()
    unwatch = useWorkspace.subscribe(tell)
    // A computer paired again was forgotten in between, and the app dropped it from the set.
    retell = () => {
      told = null
      seen = null
      tell()
    }
    return again
  })()
  return {
    refresh: () => {
      register = register.then((again) => {
        if (!stopped) {
          again?.()
          retell()
        }
        return again
      })
    },
    stop: () => {
      stopped = true
      unwatch()
      for (const [key, s] of sessions) {
        if (!s.machine) continue
        s.end()
        sessions.delete(key)
      }
      tellBridges('remote_bridge_machines', { machines: [] })
    },
  }
}
