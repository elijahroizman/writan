// Opening a PDF as an editable Word document (the PDF inspector's button, the menu, the palette,
// and Open as Word document in the file manager or `writan --as docx`): one conversion per PDF tab
// at a time, with its progress for the inspector to show.

import { create } from 'zustand'
import * as platform from '../lib/platform'
import { useWorkspace } from './workspace'
import { track } from './analytics'

interface Job {
  status: string
  abort: AbortController
}

interface PdfToWordState {
  jobs: Record<string, Job>
  /** Converts the PDF in `tabId` and opens the Word copy in a new tab. True once it's open. */
  start(tabId: string): Promise<boolean>
  /** Opens the Word copies of the PDFs at `paths`, one after another. Each PDF shows the progress
   * in its tab, which closes once the copy is open, unless it was open before. */
  openFiles(paths: string[]): Promise<void>
  cancel(tabId: string): void
}

export const usePdfToWord = create<PdfToWordState>((set, get) => ({
  jobs: {},
  async start(tabId) {
    const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
    if (!tab || tab.kind !== 'pdf' || get().jobs[tabId]) return false
    track('feature_used', { feature: 'pdf_to_word', kind: 'pdf' })
    const abort = new AbortController()
    const update = (status: string) => {
      if (get().jobs[tabId]?.abort === abort) set((s) => ({ jobs: { ...s.jobs, [tabId]: { status, abort } } }))
    }
    set((s) => ({ jobs: { ...s.jobs, [tabId]: { status: 'Converting…', abort } } }))
    try {
      const { convertAndDeliver } = await import('../lib/convert')
      return await convertAndDeliver(tabId, 'docx', 'open', { signal: abort.signal, onProgress: update })
    } catch (err) {
      if (!abort.signal.aborted) await platform.showError(err instanceof Error ? err.message : String(err), 'Couldn’t open the PDF in Word')
      return false
    } finally {
      set((s) => {
        const { [tabId]: _, ...jobs } = s.jobs
        return { jobs }
      })
    }
  },
  async openFiles(paths) {
    for (const path of paths) {
      const ws = useWorkspace.getState()
      const wasOpen = ws.tabs.some((t) => t.path === path)
      await ws.openPaths([path])
      const tab = useWorkspace.getState().tabs.find((t) => t.path === path && t.kind === 'pdf')
      if (!tab) continue
      if ((await get().start(tab.id)) && !wasOpen && !useWorkspace.getState().tabs.find((t) => t.id === tab.id)?.dirty) {
        await useWorkspace.getState().closeTab(tab.id)
      }
    }
  },
  cancel(tabId) {
    get().jobs[tabId]?.abort.abort()
  },
}))
