import './settings.css'
import './setup.css'
import { AppWindow, ChartColumn, Check, RefreshCw, Sigma, SquareTerminal } from 'lucide-react'
import type { ReactNode } from 'react'
import { useEffect, useRef, useState } from 'react'
import type { AgentId } from '../collab/agents/identity'
import { useAgentsStatus } from '../collab/agents/status'
import { canSetDefaults, defaultStatus, makeDefault } from '../lib/defaults'
import type { CliStatus } from '../lib/platform'
import { cliStatus, isLinux, isMac, isTauri, openExternal, setCliInstalled, showError } from '../lib/platform'
import { PRESET_THEMES } from '../lib/themeRuntime'
import { PLUGINS } from '../plugins/catalog'
import { useAi } from '../state/ai'
import { useAppearance } from '../state/appearance'
import { analyticsShownOn, setAnalytics, track, useAnalytics } from '../state/analytics'
import { enabledKinds, usePlugins } from '../state/plugins'
import { useSetup } from '../state/setup'
import { INSTALL_CHOICES, offerTexInstall, refreshTex } from '../lib/tex'
import { useTex } from '../state/tex'
import type { UpdateChannel } from '../state/updateChannel'
import { getUpdateChannel, setUpdateChannel } from '../state/updateChannel'
import { useWorkspace } from '../state/workspace'
import { useAgentSetup, useInstalledAgents } from './AiSettings'
import { disablePlugin } from './PluginList'
import { ModePicker, ThemeGrid } from './ThemePicker'
import { Button, LinkButton, Logo, Modal, Segmented, Spinner, StepDots, Switch } from './ui'

const PRIVACY_URL = 'https://github.com/elijahroizman/writan/blob/main/PRIVACY.md'

type Step = 'welcome' | 'look' | 'agents' | 'details'

/** What happened on the way, for `onboarding_finished`. */
interface Progress {
  connected: Set<AgentId>
  cli: boolean
  /** The steps reached. */
  seen: Set<Step>
}

/**
 * The first run (state/setup.ts), and again from Settings › General › Show the tour again. Up to
 * four steps in the panel under the tabs: welcome, a look, AI agents, and the last details
 * (default apps, the terminal command, LaTeX, the update channel and usage data). AI agents lists
 * only the agents installed here, and there's no such step when there are none. Back and Continue
 * move between them and Enter continues. There's no skipping: the last step asks about usage
 * data, and the update channel and that choice are recorded when it finishes.
 */
export default function SetupScreen() {
  const progress = useRef<Progress>({ connected: new Set(), cli: false, seen: new Set(['welcome']) })
  const agents = useInstalledAgents()
  // While Writan is still looking, the step stays: it's usually done long before anyone gets there.
  const steps: Step[] = agents?.length === 0 ? ['welcome', 'look', 'details'] : ['welcome', 'look', 'agents', 'details']
  const [current, setCurrent] = useState<Step>('welcome')
  // The step after it, if the one shown has just gone: only the agents step can go.
  const step = steps.includes(current) ? steps.indexOf(current) : steps.indexOf('details')
  const gone = !steps.includes(current)
  useEffect(() => {
    if (!gone) return
    progress.current.seen.add('details')
    setCurrent('details')
  }, [gone])
  const [channel, setChannel] = useState<UpdateChannel>(getUpdateChannel)
  const [analytics, setAnalyticsOn] = useState(() => analyticsShownOn(useAnalytics.getState().choice))
  const root = useRef<HTMLDivElement>(null)
  const last = step === steps.length - 1
  const furthest = Math.max(...steps.map((s, i) => (progress.current.seen.has(s) ? i : 0)))

  const finish = () => {
    setAnalytics(analytics)
    setUpdateChannel(channel)
    const p = progress.current
    track('onboarding_finished', {
      steps_seen: steps.filter((s) => p.seen.has(s)).length,
      steps_total: steps.length,
      agents_connected: p.connected.size,
      latex_enabled: !!usePlugins.getState().enabled.latex,
      cli_installed: p.cli,
      upgraded: useSetup.getState().upgraded,
    })
    useSetup.getState().finish()
  }

  const show = (next: number) => {
    progress.current.seen.add(steps[next])
    setCurrent(steps[next])
  }
  const next = () => (last ? finish() : show(step + 1))

  // Each step starts on Continue, so Enter moves on.
  useEffect(() => root.current?.querySelector<HTMLButtonElement>('.welcome-go')?.focus(), [current])

  // Enter continues, unless a control or another dialog has the key.
  const keys = useRef({ next })
  keys.current = { next }
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.isComposing || e.metaKey || e.ctrlKey || e.altKey) return
      const target = e.target as HTMLElement | null
      if (target && target !== document.body && !root.current?.contains(target)) return
      if (e.key === 'Enter' && !target?.closest('button, a, input, select, textarea, [role="switch"], [role="radio"]')) {
        e.preventDefault()
        keys.current.next()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  return (
    <Modal dim="blur" layer="welcome">
      <div ref={root} className="welcome" role="dialog" aria-modal="true" aria-labelledby="welcome-title" data-step={steps[step]}>
        <div className="welcome-flow">
          <div className="welcome-page" key={steps[step]}>
            {steps[step] === 'welcome' && <WelcomeStep />}
            {steps[step] === 'look' && <LookStep />}
            {steps[step] === 'agents' && <AgentsStep ids={agents} onConnected={(id) => progress.current.connected.add(id)} />}
            {steps[step] === 'details' && (
              <DetailsStep channel={channel} onChannel={setChannel} analytics={analytics} onAnalytics={setAnalyticsOn} onCliInstalled={() => (progress.current.cli = true)} />
            )}
          </div>

          <div className="welcome-nav">
            <span className="welcome-nav-start" />
            <StepDots count={steps.length} current={step} onPick={(i) => i <= furthest && show(i)} />
            <span className="welcome-nav-end">
              {step > 0 && (
                <Button variant="quiet" onClick={() => show(step - 1)}>
                  Back
                </Button>
              )}
              <Button variant="primary" className="welcome-go" onClick={next}>
                {last ? 'Start writing' : 'Continue'}
              </Button>
            </span>
          </div>
        </div>
      </div>
    </Modal>
  )
}

/** A step's title and its one line. */
function Head({ title, line }: { title: ReactNode; line?: ReactNode }) {
  return (
    <header className="welcome-head">
      <h1 id="welcome-title">{title}</h1>
      {line && <p>{line}</p>}
    </header>
  )
}

/* ───────────────────────── Welcome ───────────────────────── */

function WelcomeStep() {
  const theme = useWorkspace((s) => s.theme)
  return (
    <div className="welcome-hello">
      <Logo size={64} variant={theme === 'light' ? 'light' : 'dark'} />
      <Head title="Welcome to Writan" line="Word, PowerPoint, Excel and PDF, on your computer." />
    </div>
  )
}

/* ───────────────────────── Look ───────────────────────── */

function LookStep() {
  // On Omarchy, its own theme comes first.
  const omarchy = useAppearance((s) => s.omarchy)
  return (
    <>
      <Head title="Pick a look" line="You can change it any time in Settings." />
      <div className="welcome-look">
        <ModePicker />
        <ThemeGrid themes={omarchy ? [omarchy, ...PRESET_THEMES] : PRESET_THEMES} />
      </div>
    </>
  )
}

/* ───────────────────────── AI agents ───────────────────────── */

/** The MCP address, turning agents on first if someone had turned them off. */
async function agentsAddress(): Promise<string> {
  if (!useAi.getState().agents) useAi.getState().setAgents(true)
  const ready = (s: ReturnType<typeof useAgentsStatus.getState>) => (s.state === 'on' && s.local) || (s.state === 'error' && new Error(s.message ?? 'Agents can’t connect.'))
  const now = ready(useAgentsStatus.getState())
  const settled =
    now ||
    (await new Promise<string | Error>((resolve) => {
      const timer = window.setTimeout(() => (stop(), resolve(new Error('Agents didn’t start. Try again from Settings › AI agents.'))), 20_000)
      const stop = useAgentsStatus.subscribe((s) => {
        const r = ready(s)
        if (!r) return
        stop()
        window.clearTimeout(timer)
        resolve(r)
      })
    }))
  if (settled instanceof Error) throw settled
  return settled
}

/** The agents installed here, `ids`, each with a button that connects it. Null while Writan is
 * still looking. The rest are in Settings › AI agents. */
function AgentsStep({ ids, onConnected }: { ids: AgentId[] | null; onConnected: (id: AgentId) => void }) {
  const [changes, setChanges] = useState(0)
  const changed = () => setChanges((n) => n + 1)
  return (
    <>
      <Head title="AI agents" line="They edit beside you. Connect one now or later in Settings." />
      <div className="welcome-agents">
        {ids === null && <Spinner size={16} />}
        {ids?.map((id) => (
          <AgentConnect key={id} id={id} changes={changes} onChange={changed} onConnected={onConnected} />
        ))}
      </div>
    </>
  )
}

function Done({ children = 'Done' }: { children?: ReactNode }) {
  return (
    <span className="welcome-done">
      <Check size={14} /> {children}
    </span>
  )
}

function AgentConnect({ id, changes, onChange, onConnected }: { id: AgentId; changes: number; onChange: () => void; onConnected: (id: AgentId) => void }) {
  const { agent, installed, busy, note, connect } = useAgentSetup(id, agentsAddress, changes, onChange)
  // Set up before, but agents are turned off in Settings › AI agents: it can't connect until they're on.
  const agentsOn = useAi((s) => s.agents)
  const configured = !!installed?.mcp
  const [waking, setWaking] = useState(false)
  const [wakeError, setWakeError] = useState<string | null>(null)
  const turnOn = async () => {
    setWaking(true)
    setWakeError(null)
    try {
      await agentsAddress()
      onConnected(id)
    } catch (err) {
      setWakeError(err instanceof Error ? err.message : String(err))
    } finally {
      setWaking(false)
    }
  }
  useEffect(() => {
    if (note && !note.error) onConnected(id)
  }, [note, id, onConnected])
  return (
    <div className="welcome-agent">
      <span className="agent-logo" aria-hidden>
        <img src={agent.logo} alt="" style={{ transform: `scale(${agent.logoScale ?? 1})` }} />
      </span>
      <span className="welcome-agent-text">
        <span>{agent.product}</span>
        {note?.error && <span className="welcome-hint error">{note.text}</span>}
        {wakeError && <span className="welcome-hint error">{wakeError}</span>}
        {configured && !agentsOn && !wakeError && <span className="welcome-hint">Set up, but agents are turned off.</span>}
      </span>
      {configured && agentsOn ? (
        <Done>Connected</Done>
      ) : configured ? (
        <Button disabled={!isTauri || waking} onClick={() => void turnOn()} aria-label={`Turn on agents for ${agent.product}`}>
          {waking ? <Spinner size={14} /> : null} Turn on
        </Button>
      ) : (
        <Button disabled={!isTauri || busy !== null} onClick={() => void connect()} aria-label={`Connect ${agent.product}`}>
          {busy ? <Spinner size={14} /> : null} Connect
        </Button>
      )}
    </div>
  )
}

/* ───────────────────────── Last details ───────────────────────── */

/** One row of the last step: a gray icon, a name and a hint, and its control. */
function Row({ icon, title, hint, children }: { icon: ReactNode; title: ReactNode; hint?: ReactNode; children?: ReactNode }) {
  return (
    <div className="welcome-row">
      <span className="welcome-row-icon" aria-hidden>
        {icon}
      </span>
      <span className="welcome-row-text">
        <span>{title}</span>
        {hint && <span className="welcome-hint">{hint}</span>}
      </span>
      {children && <span className="welcome-row-control">{children}</span>}
    </div>
  )
}

function DetailsStep({
  channel,
  onChannel,
  analytics,
  onAnalytics,
  onCliInstalled,
}: {
  channel: UpdateChannel
  onChannel: (c: UpdateChannel) => void
  analytics: boolean
  onAnalytics: (on: boolean) => void
  onCliInstalled: () => void
}) {
  return (
    <>
      <Head title="Last details" line="All of these are in Settings too." />
      <div className="welcome-rows">
        {canSetDefaults && <DefaultsRow />}
        <CommandRow onInstalled={onCliInstalled} />
        <LatexRow />
        <Row icon={<RefreshCw size={16} strokeWidth={1.75} />} title="Updates" hint={channel === 'stable' ? 'Tested releases.' : 'New features as soon as they land. May break things.'}>
          <Segmented
            value={channel}
            onChange={onChannel}
            options={[
              { value: 'stable', label: 'Stable' },
              { value: 'nightly', label: 'Nightly' },
            ]}
          />
        </Row>
        <Row
          icon={<ChartColumn size={16} strokeWidth={1.75} />}
          title="Send anonymous usage data"
          hint={<LinkButton onClick={() => void openExternal(PRIVACY_URL)}>What Writan collects</LinkButton>}
        >
          <Switch checked={analytics} onChange={onAnalytics} label="Help make Writan better" />
        </Row>
      </div>
    </>
  )
}

/** Makes Writan the default for every file type it opens that isn't already. */
function DefaultsRow() {
  const enabled = usePlugins((s) => s.enabled)
  const kinds = enabledKinds(enabled)
  const [already, setAlready] = useState<Record<string, boolean | null>>({})
  const [busy, setBusy] = useState(false)
  const [windowsNote, setWindowsNote] = useState(false)
  const missing = kinds.filter((k) => !already[k.id])
  const refresh = () => void defaultStatus(kinds.map((k) => k.id)).then(setAlready, () => {})

  useEffect(() => {
    refresh()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const apply = async () => {
    setBusy(true)
    try {
      setWindowsNote(await makeDefault(missing.map((k) => k.id)))
    } catch (err) {
      await showError(String(err))
    } finally {
      setBusy(false)
      refresh()
    }
  }

  // Each type by its extension, except pictures, which come in many and go last: “.tex and image files”.
  const exts = [...kinds.filter((k) => k.id !== 'image').map((k) => `.${k.extensions[0]}`), ...(kinds.some((k) => k.id === 'image') ? ['image'] : [])]
  return (
    <Row
      icon={<AppWindow size={16} strokeWidth={1.75} />}
      title="Make Writan the default app"
      hint={
        windowsNote
          ? 'Choose Writan for each file type in the Windows Settings window that opened.'
          : `For ${exts.slice(0, -1).join(', ')} and ${exts[exts.length - 1]} files${isMac ? ' in Finder' : isLinux ? ' in your file manager' : ''}.`
      }
    >
      {missing.length === 0 ? (
        <Done />
      ) : (
        <Button disabled={busy} onClick={() => void apply()}>
          {busy ? <Spinner size={14} /> : null} Make default
        </Button>
      )}
    </Row>
  )
}

/** The LaTeX plugin's switch, and the TeX install offer while it's on and there's no TeX. */
function LatexRow() {
  const enabled = usePlugins((s) => s.enabled)
  const progress = usePlugins((s) => s.progress)
  const error = usePlugins((s) => s.errors)
  const tex = useTex((s) => s.status)
  const installing = useTex((s) => s.installing)
  const { enable } = usePlugins.getState()
  const plugin = PLUGINS.find((p) => p.services?.includes('tex'))
  const on = !!(plugin && enabled[plugin.id])
  useEffect(() => {
    if (on) void refreshTex()
  }, [on])
  if (!plugin) return null
  const needsTex = on && tex && !tex.installed
  return (
    <Row
      icon={<Sigma size={16} strokeWidth={1.75} />}
      title="Write LaTeX"
      hint={
        error[plugin.id] ? (
          <span className="error">{error[plugin.id]}</span>
        ) : needsTex ? (
          installing ? (
            'Installing TeX…'
          ) : (
            'TeX isn’t installed yet, so documents can’t compile.'
          )
        ) : (
          'Edit .tex files with the PDF beside them.'
        )
      }
    >
      {needsTex &&
        (installing ? (
          <Button onClick={() => useTex.setState({ offer: true })}>Show progress</Button>
        ) : (
          INSTALL_CHOICES.length > 0 && <Button onClick={() => void offerTexInstall()}>Install TeX…</Button>
        ))}
      {progress[plugin.id] ? <Spinner size={16} /> : <Switch label={`Use ${plugin.name}`} checked={on} onChange={(v) => void (v ? enable(plugin.id) : disablePlugin(plugin.id))} />}
    </Row>
  )
}

/** The `writan` command: a button on a Mac, a note on Windows and Linux, where the installer
 * puts it on the PATH. */
function CommandRow({ onInstalled }: { onInstalled: () => void }) {
  const [status, setStatus] = useState<CliStatus | null>(null)
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    void cliStatus().then(setStatus, () => {})
  }, [])
  if (!status || (!status.supported && !status.installed)) return null
  const install = async () => {
    setBusy(true)
    try {
      if (await setCliInstalled(true)) onInstalled()
    } catch (err) {
      await showError(String(err), 'Couldn’t install the command')
    } finally {
      setStatus(await cliStatus())
      setBusy(false)
    }
  }
  return (
    <Row
      icon={<SquareTerminal size={16} strokeWidth={1.75} />}
      title="Terminal command"
      hint={
        status.taken ? (
          `Something else is already at ${status.path}.`
        ) : (
          <>
            <code>writan .</code> opens the folder you’re in.{status.supported && !status.installed && ' Asks for your password.'}
          </>
        )
      }
    >
      {status.supported && !status.taken && (!status.installed || status.outdated) ? (
        <Button disabled={busy} onClick={() => void install()}>
          {busy ? <Spinner size={14} /> : null} {status.outdated ? 'Update' : 'Install'}
        </Button>
      ) : status.installed ? (
        <Done>Installed</Done>
      ) : null}
    </Row>
  )
}
