// The provider Writan uses for what it does with AI by itself and has no model of its own for (Settings ›
// AI agents › Provider). Each such feature has its own switch (state/ai.ts). Now that's Ask at the caret (collab/agents/ask.ts) and naming new documents
// (lib/autoTitle.ts). Nothing is asked until the person chooses one. Which model that is, and how it
// runs, is in src-tauri/src/agent_launch.rs.

import { create } from 'zustand'
import { isTauri } from '../lib/platform'

/** The providers Writan can use. */
export const PROVIDERS = ['claude', 'codex', 'antigravity', 'grok'] as const
export type Provider = (typeof PROVIDERS)[number]

const KEY = 'workspace.provider'

function load(): Provider | null {
  try {
    const id = localStorage.getItem(KEY)
    return PROVIDERS.find((p) => p === id) ?? null
  } catch {
    return null
  }
}

export const useProvider = create<{ provider: Provider | null }>(() => ({ provider: load() }))

export function setProvider(provider: Provider | null) {
  useProvider.setState({ provider })
  try {
    if (provider) localStorage.setItem(KEY, provider)
    else localStorage.removeItem(KEY)
  } catch {
    // Not kept: it's asked for again next time.
  }
}

/** The app's side (src-tauri/src/agent_launch.rs, agents.rs). */
interface Native {
  invoke<T>(cmd: string, args: Record<string, unknown>): Promise<T>
  listen<T>(event: string, f: (e: { payload: T }) => void): Promise<unknown>
}

/** A browser test's stand-in for the app's side, in development builds. */
const stand = (): Native | undefined => (import.meta.env.DEV || import.meta.env.VITE_TEST_HOOKS ? (window as { __askNative?: Native }).__askNative : undefined)

/** Whether there's an app to run a provider's command. */
export const canUseProviders = () => isTauri || !!stand()

export async function native(): Promise<Native> {
  const fake = stand()
  if (fake) return fake
  const [{ invoke }, { listen }] = await Promise.all([import('@tauri-apps/api/core'), import('@tauri-apps/api/event')])
  return { invoke, listen }
}

/** The providers whose command is on this computer. */
export async function installedProviders(): Promise<Provider[]> {
  const { invoke } = await native()
  const found = await Promise.all(PROVIDERS.map((agent) => invoke<{ present: boolean }>('agents_installed', { agent }).then((i) => i.present).catch(() => false)))
  return PROVIDERS.filter((_, i) => found[i])
}

/** The chosen provider, for something that's about to run it. */
export function chosen(): Provider {
  const { provider } = useProvider.getState()
  if (!provider) throw new Error('Choose a provider in Settings › AI agents.')
  return provider
}

/**
 * Asks the chosen provider's model a question and gives its answer. It gets only this, and can't reach
 * anything else on the computer: `system` says what to do, and `prompt` what with, which may be text
 * from a document. `signal` stops it, also while its command is still being found.
 */
export async function askModel(system: string, prompt: string, signal: AbortSignal): Promise<string> {
  const agent = chosen()
  const { invoke } = await native()
  signal.throwIfAborted()
  const run = crypto.randomUUID()
  const stop = () => void invoke('agents_stop', { run }).catch(() => {})
  signal.addEventListener('abort', stop)
  try {
    return await invoke<string>('agents_ask', { run, agent, system, prompt })
  } finally {
    signal.removeEventListener('abort', stop)
  }
}
