// The system's TeX, for LaTeX documents: whether it's installed, and whether the install offer or
// the "turn off LaTeX" question is showing. Checking, installing, removing and compiling are in
// src/lib/tex.ts, which loads when a LaTeX document or the settings need them.

import { create } from 'zustand'
import type { TexService, TexStatus } from '../editors/latex/types'

export type InstallVariant = 'mactex' | 'basictex' | 'miktex' | 'texlive' | 'texlive-basic'

export interface InstallProgress {
  stage: 'download' | 'verify' | 'install'
  received: number
  total: number
}

export interface TexState {
  status: TexStatus | null
  /** The install offer is showing. */
  offer: boolean
  /**
   * The "turn off LaTeX" question is showing: how TeX would be removed (null while that's being
   * worked out, or when Writan can't remove it), and where that has got to.
   */
  removal: { method: string | null; checking: boolean; busy: boolean; error: string | null } | null
  installing: InstallProgress | null
  error: string | null
}

export const useTex = create<TexState>(() => ({
  status: null,
  offer: false,
  removal: null,
  installing: null,
  error: null,
}))

/**
 * Test builds can stand in for the app's TeX (window.__texFake), so the editor can be driven in
 * a browser.
 */
export type TexFake = Pick<TexService, 'status' | 'compile'> & { uninstallMethod?(): string | null; uninstall?(): Promise<TexStatus> }

export function texTestHook(): TexFake | undefined {
  if (!import.meta.env.DEV && !import.meta.env.VITE_TEST_HOOKS) return undefined
  return (window as { __texFake?: TexFake }).__texFake
}
