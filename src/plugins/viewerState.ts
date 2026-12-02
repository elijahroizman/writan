// What a picture viewer on a phone shows (plugins/api.ts ViewerState), by tab, for the shell's
// pill: Markup or the markup tools in its place, Fit or Actual Size, and Writan's bars put away.
import { create } from 'zustand'
import type { ViewerState } from './api'

export const useViewerState = create<Record<string, ViewerState>>(() => ({}))

export function setViewerState(tabId: string, state: ViewerState | null) {
  useViewerState.setState((all) => {
    const next = { ...all }
    if (state) next[tabId] = state
    else delete next[tabId]
    return next
  })
}
