// Settings › AI agents. For now: letting AI agents into open documents through Writan's MCP server,
// and setting that up in the agent someone uses. Later AI settings go on this page too.

import { Bot, Check, Copy, RefreshCw } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { AGENT_IDS, AGENTS, type AgentId } from '../collab/agents/identity'
import { agentState, markConnected, markRepaired, recheckDone, useAgentsStatus, type AgentInstalled } from '../collab/agents/status'
import SKILL from '../collab/agents/SKILL.md?raw'
import { confirmDialog, isTauri } from '../lib/platform'
import { useAi } from '../state/ai'
import { Button, SettingsSection, Spinner, Switch } from './ui'

function CopyButton({ text, label = 'Copy' }: { text: string; label?: string }) {
  const [copied, setCopied] = useState(false)
  return (
    <Button
      onClick={() => {
        void navigator.clipboard.writeText(text).catch(() => {})
        setCopied(true)
        window.setTimeout(() => setCopied(false), 1500)
      }}
    >
      {copied ? <Check size={14} /> : <Copy size={14} />} {copied ? 'Copied' : label}
    </Button>
  )
}

/** An address in 100.64.0.0/10, the range Tailscale gives each device. */
const onTailscale = (url: string) => /^http:\/\/100\.(6[4-9]|[7-9]\d|1[01]\d|12[0-7])\./.test(url)

/** An MCP address with most of its secret hidden, for showing on screen. */
function masked(url: string) {
  return url.replace(/(\/mcp\/)([^/?#]{4})[^/?#]*/, '$1$2••••••')
}

export function AiPage() {
  const agents = useAi((s) => s.agents)
  const messages = useAi((s) => s.messages)
  const { setAgents, setMessages, newAddress } = useAi.getState()
  const status = useAgentsStatus()
  const on = agents && status.state === 'on'
  // Pi and Codex share one skill file, so a change in one row can change another's.
  const [changes, setChanges] = useState(0)
  const changed = () => setChanges((n) => n + 1)
  return (
    <>
      {on && status.local && (
        <SettingsSection title="Agents" hint="Connect adds Writan’s MCP server and skill. Start a new session in the agent afterwards.">
          {AGENT_IDS.map((id) => (
            <AgentRow key={id} id={id} url={`${status.local}?agent=${id}`} changes={changes} onChange={changed} />
          ))}
          <div className="plugin-row">
            <span className="agent-logo generic" aria-hidden>
              <Bot size={16} />
            </span>
            <span className="plugin-text">
              <span className="settings-label">Another AI</span>
              <span className="settings-hint">
                Add the address as a remote MCP server, and the skill as <code>writan/SKILL.md</code>.
              </span>
            </span>
            <span className="settings-inline">
              <CopyButton text={SKILL} label="Copy skill" />
            </span>
          </div>
        </SettingsSection>
      )}
      <SettingsSection title="Permissions">
        <div className="plugin-row">
          <span className="plugin-text">
            <span className="settings-label">Let agents into your documents</span>
            <span className="settings-hint">Agents such as Claude Code and Codex join the documents you have open, while Writan is open.</span>
            {agents && status.state === 'error' && <span className="settings-hint error">{status.message}</span>}
          </span>
          <span className="plugin-control">
            {agents && status.state === 'starting' ? <Spinner size={16} /> : <Switch label="Let agents into your documents" checked={agents} onChange={setAgents} />}
          </span>
        </div>
        <div className="plugin-row">
          <span className="plugin-text">
            <span className="settings-label">Let agents message each other</span>
            <span className="settings-hint">They split up the work in the document’s chat, which everyone in it can read.</span>
          </span>
          <span className="plugin-control">
            <Switch label="Let agents message each other" checked={messages} onChange={setMessages} />
          </span>
        </div>
      </SettingsSection>
      {on && status.local && (
        <SettingsSection title="MCP server" hint="Anyone with the address can edit the documents you have open.">
          <div className="plugin-row">
            <span className="plugin-text">
              <span className="settings-label">Address</span>
              <code className="settings-hint settings-code">{masked(status.local)}</code>
            </span>
            <span className="settings-inline">
              <CopyButton text={status.local} label="Copy address" />
              <Button
                onClick={() =>
                  void confirmDialog('Agents set up with the current address won’t be able to connect until you set them up again.', { title: 'Make a new address?', okLabel: 'New Address' }).then(
                    (ok) => ok && newAddress(),
                  )
                }
              >
                <RefreshCw size={14} /> New address
              </Button>
            </span>
          </div>
          {status.network.map((url) => (
            <div key={url} className="plugin-row">
              <span className="plugin-text">
                <span className="settings-label">{onTailscale(url) ? 'On Tailscale' : 'On your network'}</span>
                <code className="settings-hint settings-code">{masked(url)}</code>
              </span>
              <span className="settings-inline">
                <CopyButton text={url} label="Copy" />
              </span>
            </div>
          ))}
        </SettingsSection>
      )}
    </>
  )
}

/**
 * One agent's setup, for Settings › AI and the onboarding: what Writan has added to it, and
 * adding or taking out its MCP server and skill. `url` gives the MCP address to add, with the
 * agent in it. `changes` counts changes anywhere, as Pi and Codex share one skill file.
 */
export function useAgentSetup(id: AgentId, url: () => Promise<string>, changes: number, onChange: () => void) {
  const agent = AGENTS[id]
  // What agents_installed said, the address it compared with, which sync it was asked during or
  // after, and its number. A check asked during the sync, or before it, is out of date once the
  // sync ends.
  const [checked, setChecked] = useState<{ installed: AgentInstalled | null; url: string | null; run: number; running: boolean; n: number } | null>(null)
  // How many checks have been asked, and how many had been when the last Connect or Remove ended.
  // A check asked before then may describe the agent as it was before it.
  const asked = useRef(0)
  const [changedAt, setChangedAt] = useState(0)
  const [busy, setBusy] = useState<'connect' | 'remove' | null>(null)
  const [note, setNote] = useState<{ text: string; error: boolean } | null>(null)
  // The address agents reach Writan at now, to tell an agent set up with an older one. Only while
  // agents are on: when they're off, no address is current, so none is out of date.
  const local = useAgentsStatus((s) => (s.state === 'on' ? s.local : null))
  const sync = useAgentsStatus((s) => s.sync)
  const bridge = useAgentsStatus((s) => s.state)
  const bridgeError = useAgentsStatus((s) => (s.state === 'error' ? (s.message ?? 'Agents can’t connect.') : null))
  const want = local ? `${local}?agent=${id}` : null
  const installed = checked?.installed ?? null
  // A Connect error from before agents failed doesn't hide why they can't reach Writan now.
  const [seenBridgeError, setSeenBridgeError] = useState(bridgeError)
  if (bridgeError !== seenBridgeError) {
    setSeenBridgeError(bridgeError)
    if (bridgeError && note?.error) setNote(null)
  }

  useEffect(() => {
    if (!isTauri) return
    let live = true
    void (async () => {
      const n = ++asked.current
      const recheck = useAgentsStatus.getState().sync.recheck?.[id]
      const { invoke } = await import('@tauri-apps/api/core')
      const next = await invoke<AgentInstalled>('agents_installed', { agent: id, url: want }).catch(() => null)
      if (!live) return
      if (recheck) recheckDone(id, recheck, want, next)
      setChecked({ installed: next, url: want, run: sync.run, running: sync.running, n })
    })()
    return () => {
      live = false
    }
  }, [id, changes, want, sync.run, sync.running])

  /** Runs `job`, which returns what it did and the bridge address it set the agent up for. */
  const run = async (what: NonNullable<typeof busy>, job: (invoke: typeof import('@tauri-apps/api/core').invoke) => Promise<{ text: string; address: string | null }>) => {
    setBusy(what)
    setNote(null)
    try {
      const { invoke } = await import('@tauri-apps/api/core')
      const { text, address } = await job(invoke)
      setNote({ text, error: false })
      // Set up again at the current address: what the last sync said about it no longer applies.
      // One set up for an address agents have since moved from repairs nothing.
      if (what === 'connect') markConnected(id, address)
      else markRepaired(id, address)
    } catch (err) {
      setNote({ text: String((err as Error)?.message ?? err), error: true })
    } finally {
      setChangedAt(asked.current)
      setBusy(null)
      onChange()
    }
  }

  const addSkill = (invoke: typeof import('@tauri-apps/api/core').invoke) => invoke<string>('agents_install_skill', { agent: id, skill: SKILL })

  return {
    agent,
    installed,
    /** Connected, set up only partly, or set up but broken; see agentState. Busy while agents start,
     * and until a check for the current address, asked after the sync and after the last Connect or
     * Remove ended, has come back. */
    ...agentState(
      installed,
      sync,
      id,
      isTauri && (bridge === 'starting' || checked?.url !== want || checked.run !== sync.run || checked.running !== sync.running || checked.n <= changedAt),
      bridgeError,
    ),
    busy,
    note,
    /** Adds both, the MCP server first. */
    connect: () =>
      run('connect', async (invoke) => {
        const written = await url()
        await invoke<string>('agents_install_mcp', { agent: id, url: written })
        await addSkill(invoke)
        return { text: `Connected ${agent.product}.`, address: written.replace(/\?agent=.*$/, '') }
      }),
    remove: async () => {
      if (!(await confirmDialog(`Takes Writan’s MCP server and skill back out of ${agent.product}. Everything else stays.`, { title: `Remove Writan from ${agent.product}?`, okLabel: 'Remove', danger: true }))) return
      const { state, local: at } = useAgentsStatus.getState()
      await run('remove', async (invoke) => ({ text: await invoke<string>('agents_remove', { agent: id }), address: state === 'on' ? at : null }))
    },
  }
}

/** An agent whose `writan` server someone set up by hand: Writan leaves it alone. */
export const UNVERIFIED = 'Set up by hand. Writan can’t check it.'

/**
 * One agent: Connect adds Writan's MCP server and skill to it, and then it says Connected. There's
 * nothing to update by hand: each time agents start, Writan brings an agent's address and skill
 * up to date (agents_sync in src-tauri/src/agents.rs). One it couldn't update shows why, and
 * Connect sets it up again.
 */
function AgentRow({ id, url, changes, onChange }: { id: AgentId; url: string; changes: number; onChange: () => void }) {
  const { agent, installed, connected, partly, updating, problem, unverified, busy, note, connect, remove } = useAgentSetup(id, async () => url, changes, onChange)
  const hint = !isTauri ? 'Set up agents in the app.' : unverified ? UNVERIFIED : installed && !installed.present && !connected && !partly ? 'Not installed' : null

  return (
    <div className="plugin-row">
      <span className="agent-logo" aria-hidden>
        <img src={agent.logo} alt="" style={{ transform: `scale(${agent.logoScale ?? 1})` }} />
      </span>
      <span className="plugin-text">
        <span className="settings-label">{agent.product}</span>
        {hint && <span className="settings-hint">{hint}</span>}
        {note?.error ? <span className="settings-hint error">{note.text}</span> : problem && <span className="settings-hint error">{problem}</span>}
      </span>
      <span className="settings-inline">
        {updating ? (
          <Spinner size={14} />
        ) : connected ? (
          <span className="agent-connected">
            <Check size={14} /> Connected
          </span>
        ) : (
          <Button disabled={!isTauri || busy !== null} onClick={() => void connect()} aria-label={`Connect ${agent.product}`}>
            {busy === 'connect' ? <Spinner size={14} /> : null} Connect
          </Button>
        )}
        {(connected || partly) && (
          <Button variant="quiet" disabled={!isTauri || busy !== null} onClick={() => void remove()} aria-label={`Remove Writan from ${agent.product}`}>
            {busy === 'remove' ? <Spinner size={14} /> : null} Remove
          </Button>
        )}
      </span>
    </div>
  )
}
