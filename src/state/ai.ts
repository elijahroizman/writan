// Settings › AI agents: the main switch, and one for each thing Writan does with AI. Which provider
// does it is in state/provider.ts. Writan's own small models, which send nothing, aren't under these,
// except the one that names documents.

import { create } from 'zustand'
import { bytesToBase64Url } from '../lib/base64'
import { isTauri } from '../lib/platform'

const KEY = 'workspace.ai'

/** The features with a switch of their own. */
export interface AiFeatures {
  /** Agents can connect to Writan's MCP server. On in the app unless turned off; a choice saved
   * before it was (Writan 0.15 and earlier saved `false` without asking) is kept. The browser
   * version needs a standalone relay for it, so there it's off until turned on. */
  agents: boolean
  /** Ask at the caret (collab/agents/ask.ts), which also needs `agents`: its agent joins like any. */
  ask: boolean
  /** New documents are named after their text (lib/autoTitle.ts), on this computer. Off until turned on. Choosing a
   * provider used to turn it on, which wasn't a choice about names, so it's off for those people too. */
  naming: boolean
}

interface AiSettings {
  /** The main switch. Off, every feature is. */
  on: boolean
  /** What the person chose for each feature, kept while the main switch is off. */
  chosen: AiFeatures
  /** The secret in the standalone relay's MCP address, for the browser version
   * (src-tauri/relay). The app's address has none. */
  token: string
  /** Serve MCP after quit and at login so agents can open Writan. Off until turned on. */
  background: boolean
}

function newToken() {
  const b = crypto.getRandomValues(new Uint8Array(18))
  return bytesToBase64Url(b)
}

function load(): { state: AiSettings; hadStored: boolean } {
  try {
    const raw = localStorage.getItem(KEY)
    const v = JSON.parse(raw || '{}') as Partial<AiFeatures & Omit<AiSettings, 'chosen'>>
    const hasToken = typeof v.token === 'string' && /^[\w-]{16,}$/.test(v.token)
    const token = hasToken ? v.token! : newToken()
    return {
      state: {
        on: v.on !== false,
        chosen: { agents: typeof v.agents === 'boolean' ? v.agents : isTauri, ask: v.ask !== false, naming: v.naming === true },
        token,
        background: v.background === true,
      },
      hadStored: raw !== null && hasToken && typeof v.agents === 'boolean',
    }
  } catch {
    return { state: { on: true, chosen: { agents: isTauri, ask: true, naming: false }, token: newToken(), background: false }, hadStored: false }
  }
}

/** `agents`, `ask` and `naming` are whether each may run now: chosen, with the main switch on. */
interface AiState extends AiSettings, AiFeatures {
  setOn(on: boolean): void
  /** Turning one on turns the main switch on too, as the welcome screen's Connect needs. */
  setFeature(feature: keyof AiFeatures, on: boolean): void
  setAgents(on: boolean): void
  setBackground(on: boolean): void
}

function save(s: AiSettings) {
  try {
    localStorage.setItem(KEY, JSON.stringify({ on: s.on, ...s.chosen, token: s.token, background: s.background }))
  } catch {
    // Not kept; agents are off again next time.
  }
}

const running = (on: boolean, chosen: AiFeatures): AiFeatures => ({ agents: on && chosen.agents, ask: on && chosen.ask, naming: on && chosen.naming })

const initial = load()

export const useAi = create<AiState>((set, get) => ({
  ...initial.state,
  ...running(initial.state.on, initial.state.chosen),
  setOn: (on) => {
    set({ on, ...running(on, get().chosen) })
    save(get())
  },
  setFeature: (feature, value) => {
    const on = get().on || value
    const chosen = { ...get().chosen, [feature]: value }
    set({ on, chosen, ...running(on, chosen) })
    save(get())
  },
  setAgents: (agents) => get().setFeature('agents', agents),
  setBackground: (background) => {
    set({ background })
    save(get())
  },
}))

// The secret is made once and kept from then on.
if (!initial.hadStored) save(useAi.getState())
