// Settings › AI agents. For now: letting AI agents into open documents through Writan's MCP server,
// and setting that up in the agent someone uses. Later AI settings go on this page too.

import { Bot, Check, Copy } from 'lucide-react'
import { useEffect, useState } from 'react'
import { AGENT_IDS, AGENTS, type AgentId } from '../collab/agents/identity'
import { useAgentsStatus } from '../collab/agents/status'
import { type CliStatus, cliStatus, confirmDialog, isTauri, setCliInstalled, showError } from '../lib/platform'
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

/** The browser's standalone relay has a secret in its address (`/mcp/<token>`): most of it is
 * hidden on screen. The app's address has none and shows whole. */
function masked(url: string) {
  return url.replace(/(\/mcp\/)([^/?#]{4})[^/?#]*/, '$1$2••••••')
}

export function AiPage() {
  const agents = useAi((s) => s.agents)
  const messages = useAi((s) => s.messages)
  const background = useAi((s) => s.background)
  const { setAgents, setMessages, setBackground } = useAi.getState()
  const status = useAgentsStatus()
  const on = agents && status.state === 'on'
  const [tailnet, setTailnet] = useTailnet(on)
  // The app's server listens on this computer only, and Tailscale passes it to the tailnet. The
  // browser's standalone relay listens on the network, with a secret in its address. No hint
  // until Tailscale has said whether it shares the server.
  const reach = !isTauri ? 'Anyone with the address' : !tailnet ? null : tailnet.on ? 'Anyone on this computer or your tailnet' : 'Anyone on this computer'
  // Bumped after any row changes, so every row checks its agent again.
  const [changes, setChanges] = useState(0)
  const changed = () => setChanges((n) => n + 1)
  return (
    <>
      {on && status.local && (
        <SettingsSection title="Agents" hint="Connect adds Writan’s MCP server. Start a new session in the agent afterwards.">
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
                Add the address as a remote MCP server.
              </span>
            </span>
            <span className="settings-inline">
              <CopyButton text={status.local} label="Copy address" />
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
              <span className="settings-label">Run MCP in the background</span>
              <span className="settings-hint">Keep MCP running after you quit and start it at login so agents can open Writan.</span>
            </span>
            <span className="plugin-control">
              <Switch label="Run MCP in the background" checked={background} onChange={setBackground} />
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
        <SettingsSection title="MCP server" hint={reach ? `${reach} can edit the documents you have open.` : undefined}>
          <div className="plugin-row">
            <span className="plugin-text">
              <span className="settings-label">Address</span>
              <code className="settings-hint settings-code">{masked(status.local)}</code>
            </span>
            <span className="settings-inline">
              <CopyButton text={status.local} label="Copy address" />
            </span>
          </div>
          {isTauri && tailnet && <TailnetRow tailnet={tailnet} setTailnet={setTailnet} />}
          {isTauri && <CommandRow />}
        </SettingsSection>
      )}
    </>
  )
}

/** The `writan` command runs this server (`writan mcp`, which the login item runs too) and
 * says where it is (`writan status`). On a Mac it's installed from here. */
function CommandRow() {
  const [status, setStatus] = useState<CliStatus | null>(null)
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    void cliStatus().then(setStatus, () => {})
  }, [])
  if (!status) return null
  const usable = status.installed && !status.outdated
  const install = async () => {
    setBusy(true)
    try {
      await setCliInstalled(true)
    } catch (err) {
      await showError(String(err), 'Couldn’t install the command')
    } finally {
      setStatus(await cliStatus())
      setBusy(false)
    }
  }
  return (
    <div className="plugin-row">
      <span className="plugin-text">
        <span className="settings-label">Command line</span>
        <span className="settings-hint">
          <code>writan status</code> shows this address. <code>writan mcp</code> runs the server in your terminal.
        </span>
      </span>
      {!usable && status.supported && !status.taken && (
        <span className="settings-inline">
          <Button disabled={busy} onClick={() => void install()}>
            {busy ? <Spinner size={14} /> : null} {status.outdated ? 'Update command' : 'Install command'}
          </Button>
        </span>
      )}
    </div>
  )
}

/** Whether agents on the person's other devices reach the MCP server through Tailscale
 * (src-tauri/src/collab/tailnet.rs). */
interface Tailnet {
  installed: boolean
  running: boolean
  on: boolean
  /** Without `/mcp`: `https://macbook.tail1234.ts.net:47815`. */
  url: string | null
}

/** Whether Tailscale passes the MCP server on, asked once the server is on, in the app. */
function useTailnet(on: boolean) {
  const [tailnet, setTailnet] = useState<Tailnet | null>(null)
  useEffect(() => {
    if (!isTauri || !on) return
    let live = true
    void import('@tauri-apps/api/core')
      .then(({ invoke }) => invoke<Tailnet>('agents_tailnet'))
      .then((t) => live && setTailnet(t))
      // Not known: as if Tailscale weren't here, so the row stays hidden.
      .catch(() => live && setTailnet({ installed: false, running: false, on: false, url: null }))
    return () => {
      live = false
    }
  }, [on])
  return [tailnet, setTailnet] as const
}

/**
 * One button that lets agents on your other devices in through Tailscale, at this computer's name
 * on the tailnet. Hidden where Tailscale isn't installed.
 */
function TailnetRow({ tailnet, setTailnet }: { tailnet: Tailnet; setTailnet: (t: Tailnet) => void }) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  if (!tailnet.installed) return null
  const url = tailnet.on && tailnet.url ? `${tailnet.url}/mcp` : null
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
        {url ? <code className="settings-hint settings-code">{url}</code> : <span className="settings-hint">{hint}</span>}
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
  /** Its command is here, found the way Connect and Ask at the caret find it. */
  present: boolean
}

async function agentInstalled(id: AgentId): Promise<AgentInstalled | null> {
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<AgentInstalled>('agents_installed', { agent: id }).catch(() => null)
}

/** Runs `check` now and each time the window comes back to the front: an agent installed in a
 * terminal meanwhile shows up. */
function useCheckOnFocus(check: () => void, deps: unknown[]) {
  useEffect(() => {
    check()
    window.addEventListener('focus', check)
    return () => window.removeEventListener('focus', check)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, deps)
}

/** The agents whose command is on this computer, or null until Writan knows. None outside the app. */
export function useInstalledAgents(): AgentId[] | null {
  const [ids, setIds] = useState<AgentId[] | null>(isTauri ? null : [])
  useCheckOnFocus(() => {
    if (!isTauri) return
    void Promise.all(AGENT_IDS.map(agentInstalled)).then((all) => {
      const found = AGENT_IDS.filter((_, i) => all[i]?.present)
      setIds((had) => (had && had.join() === found.join() ? had : found))
    })
  }, [])
  return ids
}

/**
 * One agent's setup, for Settings › AI and the onboarding: what Writan has added to it, and
 * adding or taking out its MCP server. `url` gives the MCP address to add. `changes` counts
 * changes anywhere, so each row checks its agent again.
 */
export function useAgentSetup(id: AgentId, url: () => Promise<string>, changes: number, onChange: () => void) {
  const agent = AGENTS[id]
  const [installed, setInstalled] = useState<AgentInstalled | null>(null)
  const [busy, setBusy] = useState<'connect' | 'remove' | null>(null)
  const [note, setNote] = useState<{ text: string; error: boolean } | null>(null)

  useCheckOnFocus(() => {
    if (isTauri) void agentInstalled(id).then(setInstalled)
  }, [id, changes])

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

  return {
    agent,
    installed,
    busy,
    note,
    connect: () =>
      run('connect', async (invoke) => {
        await addMcp(invoke)
        return `Connected ${agent.product}.`
      }),
    remove: async () => {
      if (!(await confirmDialog(`Takes Writan’s MCP server back out of ${agent.product}. Everything else stays.`, { title: `Remove Writan from ${agent.product}?`, okLabel: 'Remove', danger: true }))) return
      await run('remove', (invoke) => invoke<string>('agents_remove', { agent: id }))
    },
  }
}

/**
 * One agent: Connect adds Writan's MCP server to it, and then it says Connected. There's nothing
 * to update by hand: each time agents start, Writan brings an agent's address up to date
 * (agents_sync in src-tauri/src/agents.rs).
 */
function AgentRow({ id, url, changes, onChange }: { id: AgentId; url: string; changes: number; onChange: () => void }) {
  const { agent, installed, busy, note, connect, remove } = useAgentSetup(id, async () => url, changes, onChange)
  const connected = !!installed?.mcp
  const hint = !isTauri ? 'Set up agents in the app.' : installed && !installed.present && !connected ? 'Not installed' : null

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
        {connected && (
          <Button variant="quiet" disabled={!isTauri || busy !== null} onClick={() => void remove()} aria-label={`Remove Writan from ${agent.product}`}>
            {busy === 'remove' ? <Spinner size={14} /> : null} Remove
          </Button>
        )}
      </span>
    </div>
  )
}
