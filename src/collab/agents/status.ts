import { create } from 'zustand'

/**
 * Bringing agents set up before to the current address and skill (agents_sync in
 * src-tauri/src/agents.rs), which runs each time agents start.
 */
export interface AgentsSync {
  running: boolean
  /** Agent id to why it couldn't be brought up to date. */
  failed: Record<string, string>
  /** Why the whole sync failed, if it did. */
  error: string | null
}

/** Whether agents can connect, and where. */
export interface AgentsStatus {
  state: 'off' | 'starting' | 'on' | 'error'
  /** The MCP URL on this computer, and on the network, without the agent part. */
  local: string | null
  network: string[]
  message: string | null
  sync: AgentsSync
}

export const NO_SYNC: AgentsSync = { running: false, failed: {}, error: null }

export const useAgentsStatus = create<AgentsStatus>(() => ({ state: 'off', local: null, network: [], message: null, sync: NO_SYNC }))

/** What Writan has put in an agent (agents_installed in src-tauri/src/agents.rs). */
export interface AgentInstalled {
  mcp: boolean
  skill: boolean
  /** The agent has run here: its own folder is in the home folder. */
  present: boolean
  /** Its server points at another address than the one agents reach Writan at now. */
  stale: boolean
}

/**
 * How Settings shows one agent. `connected` only when its server and skill are there, its address
 * is the current one, and the last sync didn't fail. `problem` says why Settings doesn't call it
 * connected. `updating` while the sync that would fix an old address is still running.
 */
export function agentState(installed: AgentInstalled | null, sync: AgentsSync, id: string): { connected: boolean; partly: boolean; updating: boolean; problem: string | null } {
  const mcp = !!installed?.mcp
  const skill = !!installed?.skill
  const updating = mcp && !!installed?.stale && sync.running
  const failed = sync.running ? null : (sync.failed[id] ?? null)
  const problem = mcp && !sync.running && (failed || installed?.stale || sync.error) ? (failed ?? sync.error ?? 'Set up with an old address. Connect it again.') : null
  const connected = mcp && skill && !updating && !problem
  return { connected, partly: !connected && !updating && (mcp || skill), updating, problem }
}
