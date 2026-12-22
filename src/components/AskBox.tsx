// Ask at the caret (collab/agents/ask.ts): the box at the selection where the person types what
// they want and picks the agent, and, until the agent's caret shows in the document, a note in its
// place that it's starting, with Stop. A run that fails says why there.

import { ArrowUp, Square, X } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from 'react'
import { ask, askAgain, closeAsk, connectedAgents, dismissAsk, lastAgent, stopAsk, useAsk, type Anchor, type Ask, type AskAgent } from '../collab/agents/ask'
import { AGENTS } from '../collab/agents/identity'
import { useAgentsStatus } from '../collab/agents/status'
import { useAi } from '../state/ai'
import { useSettings } from '../state/settings'
import { useWorkspace } from '../state/workspace'
import { Spinner } from './ui'
import './ask.css'

/** Room for three agents' logos and a line of what to do. */
const WIDTH = 420
/** What each logo past three adds (ask.css: `.ask-agent` and the gap). */
const LOGO = 30

/** Fixed-position style for something at `anchor`, kept inside the document's pane where it's
 * wide enough, and inside the window. Wider than WIDTH only where the pane has room. */
function at(anchor: Anchor, wide: number, height: number): CSSProperties {
  const right = Math.min(window.innerWidth, anchor.paneRight)
  const width = Math.min(wide, Math.max(WIDTH, right - anchor.paneLeft - 24))
  const left = Math.max(12, Math.max(anchor.paneLeft + 12, Math.min(anchor.left - 14, right - width - 12)))
  // Under the line, or above it when there's no room under.
  const below = anchor.bottom + 8
  const top = below + height > window.innerHeight - 12 ? Math.max(12, anchor.top - height - 8) : below
  return { left, top, width }
}

function Logo({ agent }: { agent: AskAgent }) {
  const a = AGENTS[agent]
  return (
    <span className="ask-logo" aria-hidden>
      <img src={a.logo} alt="" draggable={false} style={{ transform: `scale(${a.logoScale ?? 1})` }} />
    </span>
  )
}

export default function AskLayer() {
  const asking = useAsk((s) => s.asking)
  const asks = useAsk((s) => s.asks)
  const active = useWorkspace((s) => s.activeId)
  // The box closes when its tab isn't in front any more.
  useEffect(() => {
    if (asking && asking.tab !== active) closeAsk()
  }, [asking, active])
  return (
    <>
      {asking && <AskBox key={`${asking.tab} ${asking.id}`} tab={asking.tab} anchor={asking.anchor} text={asking.text} agent={asking.agent} selection={asking.selection} />}
      {Object.values(asks)
        .filter((a) => a.tab === active)
        .map((a) => (
          <AskNote key={a.id} ask={a} />
        ))}
    </>
  )
}

/** `text`, `agent` and `selection` are a failed ask's, to change or send again. */
function AskBox({ tab, anchor, text: before = '', agent: asked, selection }: { tab: string; anchor: Anchor; text?: string; agent?: AskAgent; selection?: string }) {
  const [agents, setAgents] = useState<AskAgent[] | null>(null)
  const [agent, setAgent] = useState<AskAgent | null>(null)
  const [text, setText] = useState(before)
  const [error, setError] = useState<string | null>(null)
  const [sending, setSending] = useState(false)
  const input = useRef<HTMLTextAreaElement>(null)
  const box = useRef<HTMLDivElement>(null)
  const [height, setHeight] = useState(52)
  const allowed = useAi((s) => s.agents)
  const on = useAgentsStatus((s) => s.state) === 'on' && allowed

  useEffect(() => {
    let live = true
    void connectedAgents().then((found) => {
      if (!live) return
      setAgents(found)
      const last = asked ?? lastAgent()
      setAgent(last && found.includes(last) ? last : (found[0] ?? null))
    })
    return () => {
      live = false
    }
  }, [])
  useEffect(() => input.current?.focus(), [agents])
  // Like a menu: a click anywhere else, or Esc wherever the focus is, closes it.
  useEffect(() => {
    const down = (e: PointerEvent) => {
      // The click goes on to where it landed, which takes the focus.
      if (!box.current?.contains(e.target as Node)) closeAsk({ refocus: false })
    }
    const key = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return
      e.preventDefault()
      e.stopPropagation()
      closeAsk()
    }
    window.addEventListener('pointerdown', down, true)
    window.addEventListener('keydown', key, true)
    return () => {
      window.removeEventListener('pointerdown', down, true)
      window.removeEventListener('keydown', key, true)
    }
  }, [])
  useLayoutEffect(() => {
    if (box.current) setHeight(box.current.offsetHeight)
  })
  // The field grows with what's typed, to a few lines.
  useLayoutEffect(() => {
    const el = input.current
    if (!el) return
    el.style.height = 'auto'
    el.style.height = `${Math.min(el.scrollHeight, 120)}px`
  }, [text])

  const settings = () => {
    closeAsk()
    useSettings.getState().setOpen(true, 'ai')
  }
  const send = async () => {
    if (!agent || !text.trim() || sending) return
    setSending(true)
    setError(null)
    try {
      await ask(tab, agent, text, anchor, selection)
      closeAsk()
    } catch (err) {
      setError(String((err as Error)?.message ?? err))
      setSending(false)
    }
  }

  const blocked = !on ? 'Let agents into your documents in Settings › AI agents first.' : agents && !agents.length ? 'Connect an agent in Settings › AI agents first.' : null

  return (
    <div
      ref={box}
      className="ask-box"
      role="dialog"
      aria-label="Ask an agent"
      style={at(anchor, WIDTH + LOGO * Math.max(0, (agents?.length ?? 0) - 3), height)}
    >
      {blocked ? (
        <div className="ask-blocked">
          <span>{blocked}</span>
          <button type="button" className="ask-link" onClick={settings} autoFocus>
            Open Settings
          </button>
        </div>
      ) : (
        <div className="ask-row">
          {agents && agents.length > 1 && (
            <div className="ask-agents" role="radiogroup" aria-label="Agent">
              {agents.map((a) => (
                <button
                  key={a}
                  type="button"
                  role="radio"
                  aria-checked={a === agent}
                  className={`ask-agent ${a === agent ? 'on' : ''}`}
                  title={AGENTS[a].product}
                  aria-label={AGENTS[a].product}
                  onClick={() => {
                    setAgent(a)
                    input.current?.focus()
                  }}
                >
                  <Logo agent={a} />
                </button>
              ))}
            </div>
          )}
          {agents && agents.length === 1 && agent && <Logo agent={agent} />}
          <textarea
            ref={input}
            className="ask-input"
            rows={1}
            value={text}
            disabled={!agents || sending}
            placeholder={agent ? `Ask ${AGENTS[agent].name} to…` : 'Ask…'}
            aria-label="What should the agent do?"
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault()
                void send()
              }
            }}
          />
          <button type="button" className="ask-send" aria-label="Send" disabled={!agent || !text.trim() || sending} onClick={() => void send()}>
            {sending ? <Spinner size={14} /> : <ArrowUp size={15} />}
          </button>
        </div>
      )}
      {error && <div className="ask-error">{error}</div>}
    </div>
  )
}

/** Whether the stop button on the agent's caret (cursors.tsx) can be clicked: drawn, and not
 * scrolled out of view or under a panel. Checked twice a second: carets move without telling this. */
function useInView(ask: string | null): boolean {
  const [seen, setSeen] = useState(false)
  useEffect(() => {
    if (!ask) return setSeen(false)
    const check = () =>
      setSeen(
        [...document.querySelectorAll(`.peer-stop[data-ask="${CSS.escape(ask)}"]`)].some((stop) => {
          const r = stop.getBoundingClientRect()
          const hit = r.width ? document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2) : null
          return !!hit && stop.contains(hit)
        }),
      )
    check()
    const t = window.setInterval(check, 500)
    return () => window.clearInterval(t)
  }, [ask])
  return seen
}

/** An ask whose agent is starting, or working with its caret out of view, or that ended with
 * something to say. While its caret is in view, the caret says it's working. */
function AskNote({ ask: a }: { ask: Ask }) {
  const name = AGENTS[a.agent].name
  const caretShown = useInView(a.state === 'working' ? a.id : null)
  // A reply goes after a while; a failure stays until it's read and closed.
  useEffect(() => {
    if (a.state !== 'done') return
    const t = window.setTimeout(() => dismissAsk(a.id), 8000)
    return () => window.clearTimeout(t)
  }, [a.state, a.id])
  const starting = a.state === 'starting' || a.state === 'working'
  if (a.state === 'working' && caretShown) return null
  return (
    <div className={`ask-note ${a.state}`} role="status" style={at(a.anchor, WIDTH, 44)}>
      <Logo agent={a.agent} />
      <span className="ask-note-text">{a.state === 'working' ? `${name} is working…` : starting ? `${name} is starting…` : a.state === 'failed' ? `${name} couldn’t do it. ${a.note ?? ''}` : a.note}</span>
      {starting ? (
        <button type="button" className="ask-note-button" onClick={() => void stopAsk(a.id)} aria-label={`Stop ${name}`} title={`Stop ${name}`}>
          <Square size={10} fill="currentColor" />
        </button>
      ) : (
        <>
          {a.state === 'failed' && (
            <button type="button" className="ask-link" onClick={() => askAgain(a.id)}>
              Try again
            </button>
          )}
          <button type="button" className="ask-note-button" onClick={() => dismissAsk(a.id)} aria-label="Close" title="Close">
            <X size={13} />
          </button>
        </>
      )}
    </div>
  )
}
