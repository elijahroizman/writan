// The model Writan uses for what it does with AI by itself and has no model of its own for (Settings ›
// AI agents › Model). Now that's Ask at the caret (collab/agents/ask.ts) and naming new documents
// (lib/autoTitle.ts). Nothing is used until the person picks one. It runs through the provider's own
// command line: src-tauri/src/agent_launch.rs has all of that.

import { create } from 'zustand'
import { isTauri } from '../lib/platform'

/** The providers Writan can use. */
export const PROVIDERS = ['claude', 'codex', 'antigravity', 'grok'] as const
export type Provider = (typeof PROVIDERS)[number]

/** A model, as src-tauri/src/agent_models.rs lists it. */
export interface Model {
  id: string
  name: string
  /** The same for the next version of this model, which takes its place once it's out. */
  family: string
  /** How hard it can think, least first. Empty when that can't be chosen. */
  efforts: string[]
  effort: string | null
}

export interface Choice {
  provider: Provider
  /** Null until its models are known. Nothing is asked before then. */
  model: Pick<Model, 'id' | 'name' | 'family'> | null
  effort: string | null
}

const KEY = 'workspace.model'

function load(): Choice | null {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? 'null') as Choice | null
    return v && PROVIDERS.includes(v.provider) ? { provider: v.provider, model: v.model?.id ? v.model : null, effort: v.effort ?? null } : null
  } catch {
    return null
  }
}

export const useModel = create<{ choice: Choice | null }>(() => ({ choice: load() }))

export function setChoice(choice: Choice | null) {
  useModel.setState({ choice })
  try {
    localStorage.setItem(KEY, JSON.stringify(choice))
  } catch {
    // Not kept: it's asked for again next time.
  }
}

/** The app's side (src-tauri/src/agent_launch.rs, agent_models.rs, agents.rs). */
interface Native {
  invoke<T>(cmd: string, args: Record<string, unknown>): Promise<T>
  listen<T>(event: string, f: (e: { payload: T }) => void): Promise<unknown>
}

/** A browser test's stand-in for the app's side, in development builds. */
const stand = (): Native | undefined => (import.meta.env.DEV || import.meta.env.VITE_TEST_HOOKS ? (window as { __askNative?: Native }).__askNative : undefined)

/** Whether there's an app to run a provider's command. */
export const canUseModels = () => isTauri || !!stand()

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

/** The models of its current generation the person's plan has. */
export async function modelsOf(provider: Provider): Promise<Model[]> {
  const { invoke } = await native()
  return invoke<Model[]>('agents_models', { run: crypto.randomUUID(), agent: provider })
}

/** `m` as the choice, thinking as hard as before if it can. */
export function choiceOf(provider: Provider, m: Model, was: Choice | null): Choice {
  const effort = [was?.effort, m.effort, 'medium'].find((e) => e && m.efforts.includes(e)) ?? m.efforts[0] ?? null
  return { provider, model: { id: m.id, name: m.name, family: m.family }, effort }
}

/** The choice among the `models` there are now: the same one, the version that took its place, or for
 * someone who only picked a provider the first. Null when it's gone with nothing after it: that's for
 * the person to choose. */
export function chosenFrom(models: Model[], was: Choice): Choice | null {
  const { model } = was
  const m = model ? (models.find((m) => m.id === model.id) ?? models.find((m) => m.family === model.family)) : models[0]
  return m ? choiceOf(was.provider, m, was) : null
}

const DAY = 24 * 60 * 60 * 1000
const CHECKED = 'workspace.modelChecked'

/** Once a day, after it was used: moves on to a newer version of the chosen model. */
async function keepCurrent() {
  const { choice } = useModel.getState()
  try {
    if (!choice || Date.now() - Number(localStorage.getItem(CHECKED) ?? 0) < DAY) return
    localStorage.setItem(CHECKED, String(Date.now()))
    const models = await modelsOf(choice.provider)
    const now = chosenFrom(models, choice)
    // Not when the person chose another meanwhile. One that's gone stays, and says so when it's used.
    if (now && useModel.getState().choice === choice) setChoice(now)
  } catch {
    // Tomorrow, then.
  }
}

/** What the commands in src-tauri take: `Pick` in agent_launch.rs. */
export const pickOf = (choice: Choice) => ({ model: choice.model?.id ?? null, effort: choice.effort })

/** The chosen model, for something that's about to run it. */
export function chosen(): Choice {
  const { choice } = useModel.getState()
  if (!choice?.model) throw new Error('Choose a model in Settings › AI agents.')
  void keepCurrent()
  return choice
}

/**
 * Asks the chosen model a question and gives its answer. It gets only this, and can't reach anything
 * else on the computer: `system` says what to do, and `prompt` what with, which may be text from a document.
 */
export async function askModel(system: string, prompt: string): Promise<string> {
  const choice = chosen()
  const { invoke } = await native()
  return invoke<string>('agents_ask', { run: crypto.randomUUID(), agent: choice.provider, pick: pickOf(choice), system, prompt })
}
