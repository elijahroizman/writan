// Whether Writan opens LaTeX documents (Settings › General). Off until it's turned on, since it
// needs TeX on the computer: turning it on offers to install that if there's none.

import { create } from 'zustand'
import { ALL_KINDS } from '../lib/kinds'
import { isTauri } from '../lib/platform'
import { track } from './analytics'
import { texTestHook } from './tex'

/** Up to 1.1 LaTeX was a plugin. Its switch is still kept where the plugins' were, so it stays as people left it. */
const KEY = 'workspace.plugins'

function load(): boolean {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(KEY) || '{}')
    return typeof saved === 'object' && saved !== null && (saved as { latex?: unknown }).latex === true
  } catch {
    return false
  }
}

export const useLatex = create<{ on: boolean }>(() => ({ on: load() }))

function set(on: boolean) {
  useLatex.setState({ on })
  localStorage.setItem(KEY, JSON.stringify({ latex: on }))
}

export function turnOnLatex() {
  if (useLatex.getState().on) return
  track('plugin_enabled', { plugin: 'latex' })
  set(true)
  if (isTauri || texTestHook()) void offerTex().catch((err) => console.error(err))
}

/** Turns LaTeX off, once `turnOffLatex` (lib/tex.ts) has asked about open tabs and TeX. */
export function setLatexOff() {
  if (!useLatex.getState().on) return
  track('plugin_disabled', { plugin: 'latex' })
  set(false)
}

/** LaTeX compiles with the system's TeX: offer to install it if there's none. */
async function offerTex() {
  const { offerTexInstall, refreshTex } = await import('../lib/tex')
  const status = await refreshTex()
  if (useLatex.getState().on && !status.installed) await offerTexInstall()
}

/** Whether Writan opens files of this kind now. */
export const kindEnabled = (kind: string) => kind !== 'latex' || useLatex.getState().on

const WITHOUT_LATEX = ALL_KINDS.filter((k) => k.id !== 'latex')
export const enabledKinds = (latex = useLatex.getState().on) => (latex ? ALL_KINDS : WITHOUT_LATEX)
/** The kinds Writan opens now, for a component that lists them. */
export const useEnabledKinds = () => enabledKinds(useLatex((s) => s.on))
