import { create } from 'zustand'

/**
 * Bringing agents set up before to the current address and skill (agents_sync in
 * src-tauri/src/agents.rs), which runs each time agents start.
 */
export interface AgentsSync {
  /** Which start of agents this sync is for: 0 before any, then one more each time agents start. */
  run: number
  running: boolean
  /** Agent id to why it couldn't be brought up to date. */
  failed: Record<string, string>
  /** Why the whole sync failed, if it did. */
  error: string | null
  /**
   * Agents set up again (Connect or Remove worked) since this sync started, at the address agents
   * reach Writan at now. Neither their own failure nor the whole sync's error applies to them.
   */
  repaired: string[]
  /**
   * Agents whose skill file a Connect of another agent rewrote, with the address it was for. Their
   * next check, asked after that Connect, says whether it repaired them too (`recheckDone`).
   */
  recheck?: Record<string, string>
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

export const NO_SYNC: AgentsSync = { run: 0, running: false, failed: {}, error: null, repaired: [], recheck: {} }

/** Agents that read Writan's skill from one file (`skills` in src-tauri/src/agents.rs). */
const SHARED_SKILL = [['codex', 'pi']]

export const useAgentsStatus = create<AgentsStatus>(() => ({ state: 'off', local: null, network: [], message: null, sync: NO_SYNC }))

/** What Writan has put in an agent (agents_installed in src-tauri/src/agents.rs). */
export interface AgentInstalled {
  mcp: boolean
  skill: boolean
  /** The agent has run here: its own folder is in the home folder. */
  present: boolean
  /** Its server points at another address than the one agents reach Writan at now. */
  stale: boolean
  /** Its `writan` server isn't one Writan wrote, such as a command set up by hand: not checked. */
  custom?: boolean
}

/**
 * Record that `id` was set up again since the last sync, so what that sync said no longer applies.
 * `address` is the bridge address (`local`) agents were on when it was set up. A Connect or Remove
 * that started before agents moved to a new address doesn't repair what the new one's sync found.
 */
export function markRepaired(id: string, address: string | null) {
  const { state, local, sync } = useAgentsStatus.getState()
  if (state !== 'on' || !address || address !== local) return
  const { [id]: _, ...failed } = sync.failed
  useAgentsStatus.setState({ sync: { ...sync, failed, repaired: sync.repaired.includes(id) ? sync.repaired : [...sync.repaired, id] } })
}

/**
 * Record that `id` was connected at `address`. That repairs it, and wrote the skill file the agents
 * it shares one with read, so each of those has its next check decide whether it was repaired too.
 */
export function markConnected(id: string, address: string | null) {
  markRepaired(id, address)
  const { state, local, sync } = useAgentsStatus.getState()
  if (state !== 'on' || !address || address !== local) return
  const others = (SHARED_SKILL.find((group) => group.includes(id)) ?? []).filter((other) => other !== id)
  if (!others.length) return
  useAgentsStatus.setState({ sync: { ...sync, recheck: { ...sync.recheck, ...Object.fromEntries(others.map((other) => [other, address])) } } })
}

/**
 * A check of `id`, asked at `url` after a Connect of another agent rewrote its skill (`address` is
 * what `recheck` held when it was asked), came back with `installed`. Set up at that address with
 * nothing stale or set up by hand, its sync failure no longer applies: that Connect wrote the
 * current skill, and the address is the current one. Otherwise the failure stays.
 */
export function recheckDone(id: string, address: string, url: string | null, installed: AgentInstalled | null) {
  const { sync } = useAgentsStatus.getState()
  if (sync.recheck?.[id] !== address) return
  const { [id]: _, ...recheck } = sync.recheck
  useAgentsStatus.setState({ sync: { ...sync, recheck } })
  const current = url === `${address}?agent=${id}` && !!installed?.mcp && installed.skill && !installed.stale && !installed.custom
  if (current) markRepaired(id, address)
}

/**
 * How Settings shows one agent. `connected` only when its server and skill are there, its address
 * is the current one, the last sync didn't fail, and agents can be reached. `problem` says why
 * Settings doesn't call it connected. `updating` while the sync runs, since it may still rewrite
 * the agent's address or skill, and while `checking`: no check asked after the sync ended has come
 * back, so `installed` may describe an older address or skill. Neither Connected nor Connect shows
 * until one has. `bridgeError` is why agents can't reach Writan, when they can't: an agent set up
 * here shows it instead. `unverified` when its server is one Writan didn't write, so Writan can't
 * check it.
 */
export function agentState(
  installed: AgentInstalled | null,
  sync: AgentsSync,
  id: string,
  checking = false,
  bridgeError: string | null = null,
): { connected: boolean; partly: boolean; updating: boolean; problem: string | null; unverified: boolean } {
  const mcp = !!installed?.mcp
  const skill = !!installed?.skill
  const updating = !bridgeError && (checking || sync.running)
  const settled = !sync.running && !sync.repaired.includes(id)
  // Shown even with no server left: Claude Code's remove can work and its add then fail.
  const failed = settled ? (sync.failed[id] ?? null) : null
  const error = settled && mcp ? sync.error : null
  // `stale` and `custom` come from a check that may be about an older address while `checking`.
  const stale = mcp && !sync.running && !checking && !!installed?.stale
  const down = mcp || skill ? bridgeError : null
  const problem = down ?? failed ?? error ?? (stale ? 'Set up with an old address. Connect it again.' : null)
  const unverified = mcp && !updating && !checking && !!installed?.custom && !problem
  const connected = mcp && skill && !updating && !problem && !unverified
  return { connected, partly: !connected && !updating && (mcp || skill), updating, problem, unverified }
}
