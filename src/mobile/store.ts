// State the phone shell shares with the desktop components it hosts (Workbench's inspector tabs),
// kept apart from MobileShell.tsx so those components don't load the shell.
import { useEffect, useState } from 'react'
import { create } from 'zustand'

export const useMobile = create<{
  /** The side tabs are out. */
  side: boolean
  /** The camera is up. */
  camera: boolean
  /** The inspector tab to show when the sheet next opens (Insert, from the pill's +). */
  inspectorTab: string | null
}>(() => ({ side: false, camera: false, inspectorTab: null }))

/**
 * Inspector sections that are sheets of their own, not tabs: each has its own button in the pill
 * (Word's Comment, Word's and PowerPoint's +), so the sheet opens on it alone, titled with its name, and the
 * Format sheet keeps three tabs that fit. Keyed by kind; a section title can carry a count
 * ("Comments · 2").
 */
const SOLO: Record<string, string[]> = { docx: ['Comments', 'Insert'], pptx: ['Insert'] }

export function isSoloSection(kind: string | undefined, title: string | null | undefined): boolean {
  if (!kind || !title) return false
  return (SOLO[kind] ?? []).some((name) => title === name || title.startsWith(`${name} ·`))
}

/**
 * Whether each open document has an edit to undo and an undone one to redo, by tab id, for the
 * phone's pill: Undo and Redo show muted while there's nothing to do. An editor publishes its own
 * with `setHistory(tabId, { canUndo, canRedo })` whenever they change, and `setHistory(tabId, null)`
 * when it closes. A document that publishes nothing keeps both buttons on.
 */
export interface HistoryState {
  canUndo: boolean
  canRedo: boolean
}

export const useHistory = create<Record<string, HistoryState>>(() => ({}))

export function setHistory(tabId: string, state: HistoryState | null) {
  const now = useHistory.getState()[tabId]
  if (state ? now?.canUndo === state.canUndo && now?.canRedo === state.canRedo : !now) return
  useHistory.setState((all) => {
    const next = { ...all }
    if (state) next[tabId] = { canUndo: state.canUndo, canRedo: state.canRedo }
    else delete next[tabId]
    return next
  })
}

/** Whether the light theme shows: the app icon's light tile goes with it, as the brand board has it. */
export function useLightTheme() {
  const read = () => document.documentElement.dataset.theme === 'light'
  const [light, setLight] = useState(read)
  useEffect(() => {
    const seen = new MutationObserver(() => setLight(read()))
    seen.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] })
    setLight(read())
    return () => seen.disconnect()
  }, [])
  return light
}
