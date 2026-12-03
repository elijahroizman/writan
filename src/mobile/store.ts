// State the phone shell shares with the desktop components it hosts (Workbench's inspector tabs),
// kept apart from MobileShell.tsx so those components don't load the shell.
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
 * (Word's Comment, PowerPoint's +), so the sheet opens on it alone, titled with its name, and the
 * Format sheet keeps three tabs that fit. Keyed by kind; a section title can carry a count
 * ("Comments · 2").
 */
const SOLO: Record<string, string[]> = { docx: ['Comments'], pptx: ['Insert'] }

export function isSoloSection(kind: string | undefined, title: string | null | undefined): boolean {
  if (!kind || !title) return false
  return (SOLO[kind] ?? []).some((name) => title === name || title.startsWith(`${name} ·`))
}
