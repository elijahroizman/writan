// Ask at the caret: the person selects something in a Word document, presentation or workbook,
// presses ⌘J and types what they want. Writan starts the provider they chose in Settings
// (state/provider.ts) as an agent, a run of its provider's own command line with no window
// (src-tauri/src/agent_launch.rs), told which document and what's selected. The agent joins the document through Writan's MCP server like any agent, and its
// caret shows it's working, with a button that stops it (cursors.tsx). Nothing goes anywhere
// until the person presses Enter.

import { create } from 'zustand'
import { useAi } from '../../state/ai'
import { canUseProviders, chosen, native, type Provider } from '../../state/provider'
import { isLocked, useWorkspace } from '../../state/workspace'
import { tabEngines } from '../state'
import { useAgentsStatus } from './status'

/** Agents that can't be given an address of their own for one run, so their session is known by
 * which agent it is and when it came. */
const NO_RUN_ADDRESS: ReadonlySet<string> = new Set<Provider>(['antigravity', 'grok'])

/** Where on screen the box opens: the selection's line, in window pixels, and the document's
 * pane it stays inside of. */
export interface Anchor {
  left: number
  top: number
  bottom: number
  paneLeft: number
  paneRight: number
}

export interface Ask {
  id: string
  agent: Provider
  tab: string
  anchor: Anchor
  /** What the person typed, to ask again if it fails. */
  instruction: string
  /** What was selected, in the words an agent's tools use. */
  selection: string
  state: 'starting' | 'working' | 'done' | 'failed' | 'stopped'
  /** The agent's copy in the document once it joined, as its peer's `client`. */
  client: string | null
  /** At the end: the agent's reply, or what went wrong. */
  note: string | null
}

interface AskState {
  /** The box, while it's open, and what had the focus before it. `text` is a failed ask's, to
   * change or send again. */
  asking: { id: number; tab: string; anchor: Anchor; focus: HTMLElement | null; text?: string; selection?: string } | null
  asks: Record<string, Ask>
}

/** Tells one opening of the box from the next. */
let boxes = 0

export const useAsk = create<AskState>(() => ({ asking: null, asks: {} }))

const KINDS = new Set(['docx', 'pptx', 'xlsx'])

/** Whether Ask works in the tab in front. */
export function canAsk(): boolean {
  const ws = useWorkspace.getState()
  const tab = ws.tabs.find((t) => t.id === ws.activeId)
  // Agents can't open one with a password (`openToAgents`).
  return canUseProviders() && useAi.getState().ask && !!tab && KINDS.has(tab.kind) && tab.password === undefined && !isLocked(tab)
}

/** Opens the box at the selection in the tab in front, or closes it. After an ask that failed there,
 * it opens with what was asked, about what's selected now. */
export function toggleAsk() {
  if (useAsk.getState().asking) return closeAsk()
  if (!canAsk()) return
  const tab = useWorkspace.getState().activeId
  const failed = Object.values(useAsk.getState().asks).findLast((a) => a.tab === tab && a.state === 'failed')
  const focus = document.activeElement instanceof HTMLElement ? document.activeElement : null
  useAsk.setState({ asking: { id: ++boxes, tab, anchor: anchorIn(tab), focus, ...(failed ? { text: failed.instruction } : {}) } })
  if (failed) dismissAsk(failed.id)
}

/** Opens the box again with what a failed ask said, to change or send again about what was selected
 * then, in place of its note. */
export function askAgain(id: string) {
  const a = useAsk.getState().asks[id]
  if (!a) return
  const focus = document.activeElement instanceof HTMLElement && !document.activeElement.closest('.ask-note') ? document.activeElement : null
  useAsk.setState({ asking: { id: ++boxes, tab: a.tab, anchor: a.anchor, focus, text: a.instruction, selection: a.selection } })
  dismissAsk(id)
}

export function closeAsk({ refocus = true } = {}) {
  const asking = useAsk.getState().asking
  if (!asking) return
  useAsk.setState({ asking: null })
  if (!refocus) return
  // Back to where the person was.
  asking.focus?.focus({ preventScroll: true })
}

/** The selection's place on screen. Each editor keeps its text field at the caret or the current
 * cell, so an input method opens there; with none in view, the top of the document. The box
 * stays over the document, which scrolls, rather than the panels beside it. */
function anchorIn(tab: string): Anchor {
  const view = document.querySelector<HTMLElement>(`.view[data-report-tab="${CSS.escape(tab)}"]`)
  const el = document.activeElement
  const input = el instanceof HTMLElement && el.closest('[data-engine-input]') && view?.contains(el) ? el : null
  let doc: HTMLElement | null = input?.parentElement ?? null
  while (doc && doc !== view && !/(auto|scroll)/.test(getComputedStyle(doc).overflowY)) doc = doc.parentElement
  const area = (doc ?? view)?.getBoundingClientRect() ?? new DOMRect(0, 0, window.innerWidth, window.innerHeight)
  const bounds = { paneLeft: area.left, paneRight: area.right }
  // In a presentation with shapes picked and no text caret, the field isn't at them: their outlines are.
  const picked = view && !view.querySelector('.sc-caret') ? [...view.querySelectorAll('.sc-box')].map((b) => b.getBoundingClientRect()) : []
  const at = picked.length
    ? new DOMRect(Math.min(...picked.map((r) => r.left)), Math.min(...picked.map((r) => r.top)), 0, Math.max(...picked.map((r) => r.bottom)) - Math.min(...picked.map((r) => r.top)))
    : input?.getBoundingClientRect()
  if (at && at.bottom > area.top && at.top < area.bottom && at.left >= area.left && at.left < area.right) {
    return { left: at.left, top: at.top, bottom: at.bottom, ...bounds }
  }
  return { left: area.left + area.width / 2 - 200, top: area.top + 48, bottom: area.top + 48, ...bounds }
}

/** Antigravity and Grok Build find Writan's tools only once they're set up with them, as Connect in
 * Settings does. The others are told where they are on each run. */
export async function connectIfNeeded(agent: Provider, url: string): Promise<void> {
  if (!NO_RUN_ADDRESS.has(agent)) return
  const { invoke } = await native()
  if (!(await invoke<{ mcp: boolean }>('agents_installed', { agent })).mcp) await invoke('agents_install_mcp', { agent, url })
}

/** The MCP address, if an ask may run now. */
function allowed(): string {
  const { local, state } = useAgentsStatus.getState()
  if (!useAi.getState().ask) throw new Error('Turn on Ask at the caret in Settings › AI agents.')
  if (!useAi.getState().agents || state !== 'on' || !local) throw new Error('Turn on Let agents into your documents in Settings › AI agents.')
  return local
}

/** Asks the chosen provider to do `instruction` at the selection in `tab`, or `about` an earlier one. Resolves once the ask is under way. */
export async function ask(tab: string, instruction: string, anchor: Anchor, about?: string): Promise<void> {
  allowed()
  const agent = chosen()
  const { documents } = await import('./tools')
  const doc = documents().find((d) => d.document === tab)
  if (!doc) throw new Error('Agents can’t work in this document.')
  const id = crypto.randomUUID()
  const selection = about ?? (await selectionIn(tab, doc.kind))
  const prompt = promptFor(doc.document, doc.title, instruction, selection)
  // Again: it may have been turned off meanwhile. From here on, turning it off stops the run.
  const local = allowed()
  const url = `${local}?agent=${agent}&ask=${id}`
  const path = useWorkspace.getState().tabs.find((t) => t.id === tab)?.path
  // The document's folder, so "the numbers from Q3.xlsx next to it" means something.
  const cwd = path && !path.startsWith('browser:') ? path.replace(/[\\/][^\\/]*$/, '') || null : null
  // Such an agent is known by joining the document, so two starting in one would be mixed up.
  // Checked and recorded together, with nothing to wait for between.
  if (NO_RUN_ADDRESS.has(agent) && Object.values(useAsk.getState().asks).some((a) => a.agent === agent && a.tab === tab && a.state === 'starting')) {
    // The agents' names and logos load with the first agent, not with Writan.
    throw new Error(`${(await import('./identity')).AGENTS[agent].name} is still starting here. Ask again once it’s in the document.`)
  }
  useAsk.setState((s) => ({ asks: { ...s.asks, [id]: { id, agent, tab, anchor, instruction, selection, state: 'starting', client: null, note: null } } }))
  await listening()
  // Finding the command can take a few seconds (a login shell): the note shows meanwhile, with Stop.
  void native()
    .then(async ({ invoke }) => {
      await connectIfNeeded(agent, local)
      await invoke('agents_launch', { run: id, agent, url, prompt, cwd })
    })
    .catch((err) => ended(id, 'failed', String((err as Error)?.message ?? err)))
}

/** Stops an ask's agent. */
export async function stopAsk(id: string) {
  const { invoke } = await native()
  // Its end comes as agent-run-ended; one that already ended is just let go.
  if (!(await invoke<boolean>('agents_stop', { run: id }).catch(() => false))) ended(id, 'stopped', null)
}

/** Lets go of an ended ask's note. */
export function dismissAsk(id: string) {
  useAsk.setState((s) => {
    const { [id]: _gone, ...asks } = s.asks
    return { asks }
  })
}

/** Each ask's MCP session, once its agent connected, to leave the document when its run ends. */
const sessions = new Map<string, { end(): void }>()

/**
 * The ask an agent's MCP session is for: the one its address names, when it connects. An agent
 * whose run can't have an address of its own is known when it joins a document: the oldest of its
 * asks in that document still waiting for it.
 */
export function claimAsk(ask: string | null | undefined, agent: string | null, session: { end(): void }, joining?: string): string | null {
  const asks = useAsk.getState().asks
  const mine = ask ? asks[ask] : Object.values(asks).find((a) => a.agent === agent && a.tab === joining && NO_RUN_ADDRESS.has(a.agent) && a.state === 'starting' && !sessions.has(a.id))
  if (!mine || mine.state !== 'starting' || sessions.has(mine.id)) return null
  sessions.set(mine.id, session)
  return mine.id
}

/** An ask's agent joined a document as `client`. */
export function askJoined(id: string, tab: string, client: string) {
  useAsk.setState((s) => {
    const a = s.asks[id]
    if (!a || a.tab !== tab || a.state !== 'starting') return s
    return { asks: { ...s.asks, [id]: { ...a, state: 'working', client } } }
  })
}

function ended(id: string, state: 'done' | 'failed' | 'stopped', note: string | null) {
  const session = sessions.get(id)
  sessions.delete(id)
  // A run that's over leaves the document, even if the agent didn't say so.
  session?.end()
  if (!useAsk.getState().asks[id]) return
  if (state === 'stopped' || (state === 'done' && !note)) return dismissAsk(id)
  useAsk.setState((s) => ({ asks: { ...s.asks, [id]: { ...s.asks[id], state, client: null, note } } }))
}

// A tab that closes takes its asks along: their agents stop, and their notes go.
useWorkspace.subscribe((state, prev) => {
  if (state.tabs === prev.tabs) return
  for (const a of Object.values(useAsk.getState().asks)) {
    if (state.tabs.some((t) => t.id === a.tab)) continue
    if (a.state === 'starting' || a.state === 'working') void stopAsk(a.id)
    else dismissAsk(a.id)
  }
})

// Turning it off, or agents, stops what's running: an agent that only lost its way into the document
// would go on. A failed one's note goes too, with its Try again.
useAi.subscribe((now, before) => {
  if ((now.ask && now.agents) || !(before.ask && before.agents)) return
  closeAsk({ refocus: false })
  for (const a of Object.values(useAsk.getState().asks)) {
    if (a.state === 'starting' || a.state === 'working') void stopAsk(a.id)
    else if (a.state === 'failed') dismissAsk(a.id)
  }
})

let listener: Promise<unknown> | null = null

/** Hears when runs end, from the first ask on. */
function listening() {
  listener ??= native().then(({ listen }) =>
    listen<{ run: string; code: number | null; stopped: boolean; reply: string; error: string }>('agent-run-ended', ({ payload: p }) => {
      if (p.stopped) return ended(p.run, 'stopped', null)
      if (p.code === 0) return ended(p.run, 'done', lastLine(p.reply))
      ended(p.run, 'failed', lastLine(p.error) || lastLine(p.reply) || `It stopped with code ${p.code ?? 'unknown'}.`)
    }),
  )
  return listener
}

/** The last thing a command said, short enough for a note. */
function lastLine(text: string): string | null {
  const t = text.trim()
  if (!t) return null
  const para = t.split(/\n\s*\n/).pop()!.replace(/\s+/g, ' ').trim()
  return para.length > 280 ? `${para.slice(0, 279)}…` : para
}

/** What the agent is told. */
export function promptFor(document: string, title: string, instruction: string, selection: string): string {
  return [
    `I'm working in Writan, in “${title}”, and I asked you this about what I have selected there:`,
    '',
    instruction.trim(),
    '',
    `What I have selected: ${selection}.`,
    '',
    `Do it in that document with Writan's MCP tools, as document "${document}". I'm not watching a terminal, so don't ask me anything: read the part you need, make the change, and keep to what I asked. When you're done, call leave_document and reply with one short sentence saying what you did.`,
  ].join('\n')
}

/** How much selected text goes in the prompt. */
const MAX_TEXT = 4000

/** The person's selection in a tab, in the words an agent's tools use. */
async function selectionIn(tab: string, kind: 'docx' | 'pptx' | 'xlsx'): Promise<string> {
  const engine = tabEngines.get(tab)
  if (!engine) return 'nothing yet: the document hasn’t opened'
  let at: Record<string, unknown>
  try {
    at = JSON.parse(engine.presence())
  } catch {
    return 'not known'
  }
  if (kind === 'docx') return wordSelection(engine as unknown as { doc: { paragraphs(): string } }, at, (await import('./ids')).idsOf)
  const { describe } = await import('./tools')
  const place = describe(kind, engine as never, at)
  // Words picked inside a shape's text.
  const words = kind === 'pptx' && at.e ? (engine as unknown as { doc: { copyText(): string } }).doc.copyText() : ''
  return words ? `${place}, this text:\n“${words.length > MAX_TEXT ? `${words.slice(0, MAX_TEXT)}…` : words}”` : place
}

/** In Word: the paragraphs by number and id, and the text selected or the caret's place. */
function wordSelection(e: { doc: { paragraphs(): string } }, at: Record<string, unknown>, idsOf: (texts: string[]) => (string | null)[]): string {
  if (at.s !== 'b') return 'in a header, footer or note'
  const paras = JSON.parse(e.doc.paragraphs()) as { path: number[]; text: string }[]
  const ids = idsOf(paras.map((p) => p.text))
  const same = (a: number[], b: number[]) => a.length === b.length && a.every((x, i) => x === b[i])
  const [ap, ao] = at.a as [number[], number]
  const [fp, fo] = at.f as [number[], number]
  let [i, io, j, jo] = [paras.findIndex((p) => same(p.path, ap)), ao, paras.findIndex((p) => same(p.path, fp)), fo]
  if (i < 0 || j < 0) return 'not known'
  if (i > j || (i === j && io > jo)) [i, io, j, jo] = [j, jo, i, io]
  const name = (n: number) => `paragraph ${n + 1}${ids[n] ? ` (${ids[n]})` : ''}`
  // Offsets are bytes of UTF-8.
  const bytes = (n: number) => new TextEncoder().encode(paras[n].text)
  const cut = (n: number, from: number, to?: number) => new TextDecoder().decode(bytes(n).slice(from, to))
  if (i === j && io === jo) {
    const before = cut(i, 0, io)
    return `the caret in ${name(i)}${before ? `, after “${before.slice(-60)}”` : ', at its start'}`
  }
  const text = i === j ? cut(i, io, jo) : [cut(i, io), ...paras.slice(i + 1, j).map((p) => p.text), cut(j, 0, jo)].join('\n')
  const shown = text.length > MAX_TEXT ? `${text.slice(0, MAX_TEXT)}…` : text
  return `${i === j ? name(i) : `${name(i)} to ${name(j)}`}, this text:\n“${shown}”`
}
