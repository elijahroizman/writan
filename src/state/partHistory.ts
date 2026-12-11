// Which part of which document has its history open in the right-hand panel
// (components/PartHistory.tsx): a Word paragraph, a slide or a range of cells.

import { create } from 'zustand'
import type { Part } from '../lib/partHistory'
import * as platform from '../lib/platform'
import { useSettings } from './settings'
import { useWorkspace } from './workspace'

export const usePartHistory = create<{ tabId: string | null; part: Part | null }>(() => ({ tabId: null, part: null }))

/** Whether tab `tabId` shows a part's history in place of its inspector. */
export const usePartHistoryShown = (tabId: string) => usePartHistory((s) => s.tabId === tabId && !!s.part)

export function closePartHistory() {
  usePartHistory.setState({ tabId: null, part: null })
}

/** Opens the history of one part of a tab's document, in its right-hand panel. */
export function showPartHistory(tabId: string, part: Part) {
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  if (!tab) return
  if (!tab.path) {
    void platform.showError('Save this document first. Writan keeps a version each time you save a file.', 'No versions yet')
    return
  }
  if (!useSettings.getState().history) {
    void platform
      .confirmDialog('Version history is off, so Writan isn’t keeping copies when you save. Turn it on?', { okLabel: 'Turn On', kind: 'info' })
      .then((ok) => {
        if (!ok) return
        useSettings.getState().setHistory(true)
        usePartHistory.setState({ tabId, part })
      })
    return
  }
  usePartHistory.setState({ tabId, part })
}
