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
