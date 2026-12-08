// Settings › AI agents. For now: letting AI agents into open documents through Writan's MCP server,
// and setting that up in the agent someone uses. Later AI settings go on this page too.

import { Bot, Check, Copy, RefreshCw } from 'lucide-react'
import { useEffect, useState } from 'react'
import { AGENT_IDS, AGENTS, type AgentId } from '../collab/agents/identity'
import { useAgentsStatus } from '../collab/agents/status'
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

/** An MCP address with most of its secret hidden, for showing on screen. */
function masked(url: string) {
  return url.replace(/(\/mcp\/)([^/?#]{4})[^/?#]*/, '$1$2••••••')
}

export function AiPage() {
  const agents = useAi((s) => s.agents)
  const messages = useAi((s) => s.messages)
  const launch = useAi((s) => s.launch)
  const token = useAi((s) => s.token)
  const { setAgents, setMessages, setLaunch, newAddress } = useAi.getState()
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
            <AgentRow key={id} id={id} url={status.local!} changes={changes} onChange={changed} />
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
            <span className="settings-hint">Agents such as Claude Code and Codex join the documents you have open.</span>
            {agents && status.state === 'error' && <span className="settings-hint error">{status.message}</span>}
          </span>
          <span className="plugin-control">
            {agents && status.state === 'starting' ? <Spinner size={16} /> : <Switch label="Let agents into your documents" checked={agents} onChange={setAgents} />}
          </span>
        </div>
        {isTauri && agents && (
          <div className="plugin-row">
            <span className="plugin-text">
              <span className="settings-label">Let agents open Writan</span>
              <span className="settings-hint">When Writan is closed, an agent that needs it opens it.</span>
            </span>
            <span className="plugin-control">
              <Switch label="Let agents open Writan" checked={launch} onChange={setLaunch} />
            </span>
          </div>
        )}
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
          {isTauri && <TailnetRow token={token} />}
        </SettingsSection>
      )}
    </>
  )
}

/** Whether agents on the person's other devices reach the MCP server through Tailscale
 * (src-tauri/src/collab/tailnet.rs). */
interface Tailnet {
  installed: boolean
  running: boolean
  on: boolean
  /** Without `/mcp/<token>`: `https://macbook.tail1234.ts.net:47815`. */
  url: string | null
}

/**
 * One button that lets agents on your other devices in through Tailscale, at this computer's name
 * on the tailnet. Hidden where Tailscale isn't installed.
 */
function TailnetRow({ token }: { token: string }) {
  const [tailnet, setTailnet] = useState<Tailnet | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    let live = true
    void import('@tauri-apps/api/core')
      .then(({ invoke }) => invoke<Tailnet>('agents_tailnet'))
      .then((t) => live && setTailnet(t))
      .catch(() => {})
    return () => {
      live = false
    }
  }, [])
  if (!tailnet?.installed) return null
  const url = tailnet.on && tailnet.url ? `${tailnet.url}/mcp/${token}` : null
  const set = async (on: boolean) => {
    setBusy(true)
    setError(null)
    try {
      const { invoke } = await import('@tauri-apps/api/core')
      setTailnet(await invoke<Tailnet>('agents_tailnet_set', { on }))
    } catch (err) {
      setError(String((err as Error)?.message ?? err))
    } finally {
      setBusy(false)
    }
  }
  const hint = !tailnet.running ? 'Tailscale isn’t connected.' : busy && !url ? 'If Tailscale asks, finish in your browser.' : 'For agents on your other devices.'
  return (
    <div className="plugin-row">
      <span className="plugin-text">
        <span className="settings-label">On Tailscale</span>
        {url ? <code className="settings-hint settings-code">{masked(url)}</code> : <span className="settings-hint">{hint}</span>}
        {error && <span className="settings-hint error">{error}</span>}
      </span>
      <span className="settings-inline">
        {url && <CopyButton text={url} label="Copy" />}
        {url ? (
          <Button variant="quiet" disabled={busy} onClick={() => void set(false)}>
            {busy ? <Spinner size={14} /> : null} Turn off
          </Button>
        ) : (
          <Button disabled={busy || !tailnet.running} onClick={() => void set(true)}>
            {busy ? <Spinner size={14} /> : null} Share on Tailscale
          </Button>
        )}
      </span>
    </div>
  )
}

/** What Writan has put in an agent, and whether the agent is on this computer. */
export interface AgentInstalled {
  mcp: boolean
  skill: boolean
  /** The agent has run here: its own folder is in the home folder. */
  present: boolean
}

/**
 * One agent's setup, for Settings › AI and the onboarding: what Writan has added to it, and
 * adding or taking out its MCP server and skill. `url` gives the MCP address to add, with the
 * agent in it. `changes` counts changes anywhere, as Pi and Codex share one skill file.
 */
export function useAgentSetup(id: AgentId, url: () => Promise<string>, changes: number, onChange: () => void) {
  const agent = AGENTS[id]
  const [installed, setInstalled] = useState<AgentInstalled | null>(null)
  const [busy, setBusy] = useState<'connect' | 'remove' | null>(null)
  const [note, setNote] = useState<{ text: string; error: boolean } | null>(null)

  const check = async () => {
    if (!isTauri) return
    const { invoke } = await import('@tauri-apps/api/core')
    setInstalled(await invoke<AgentInstalled>('agents_installed', { agent: id }).catch(() => null))
  }
  useEffect(() => void check(), [id, changes])

  const run = async (what: NonNullable<typeof busy>, job: (invoke: typeof import('@tauri-apps/api/core').invoke) => Promise<string>) => {
    setBusy(what)
    setNote(null)
    try {
      const { invoke } = await import('@tauri-apps/api/core')
      setNote({ text: await job(invoke), error: false })
    } catch (err) {
      setNote({ text: String((err as Error)?.message ?? err), error: true })
    } finally {
      setBusy(null)
      onChange()
    }
  }

  const addMcp = async (invoke: typeof import('@tauri-apps/api/core').invoke) => invoke<string>('agents_install_mcp', { agent: id, url: await url() })
  const addSkill = (invoke: typeof import('@tauri-apps/api/core').invoke) => invoke<string>('agents_install_skill', { agent: id, skill: SKILL })

  return {
    agent,
    installed,
    busy,
    note,
    /** Adds both, the MCP server first. */
    connect: () =>
      run('connect', async (invoke) => {
        await addMcp(invoke)
        await addSkill(invoke)
        return `Connected ${agent.product}.`
      }),
    remove: async () => {
      if (!(await confirmDialog(`Takes Writan’s MCP server and skill back out of ${agent.product}. Everything else stays.`, { title: `Remove Writan from ${agent.product}?`, okLabel: 'Remove', danger: true }))) return
      await run('remove', (invoke) => invoke<string>('agents_remove', { agent: id }))
    },
  }
}

/**
 * One agent: Connect adds Writan's MCP server and skill to it, and then it says Connected. There's
 * nothing to update by hand: each time agents start, Writan brings an agent's address and skill
 * up to date (agents_sync in src-tauri/src/agents.rs).
 */
function AgentRow({ id, url, changes, onChange }: { id: AgentId; url: string; changes: number; onChange: () => void }) {
  const { agent, installed, busy, note, connect, remove } = useAgentSetup(id, async () => url, changes, onChange)
  const connected = !!installed?.mcp && !!installed?.skill
  const partly = !connected && (!!installed?.mcp || !!installed?.skill)
  const hint = !isTauri ? 'Set up agents in the app.' : installed && !installed.present && !connected && !partly ? 'Not installed' : null

  return (
    <div className="plugin-row">
      <span className="agent-logo" aria-hidden>
        <img src={agent.logo} alt="" style={{ transform: `scale(${agent.logoScale ?? 1})` }} />
      </span>
      <span className="plugin-text">
        <span className="settings-label">{agent.product}</span>
        {hint && <span className="settings-hint">{hint}</span>}
        {note?.error && <span className="settings-hint error">{note.text}</span>}
      </span>
      <span className="settings-inline">
        {connected ? (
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
