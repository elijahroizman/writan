// Puts back the edits a crash left unsaved, in the Office editors (lib/recovery.ts keeps them).

import type { DocTab } from '../state/workspace'
import { useWorkspace } from '../state/workspace'
import { showError } from './platform'

/**
 * Only some of a tab's recovered edits are in its editor. Until the person has looked and saved it
 * themselves, it isn't autosaved, and what's stored of it stays.
 */
export const markPart = (tabId: string) => useWorkspace.setState((s) => ({ tabs: s.tabs.map((t) => (t.id === tabId ? { ...t, recovered: 'part' as const } : t)) }))

/** Replays a tab's recovered op-log, up to the first entry this engine can't apply. */
export function replayLog(engine: { doc: { recoveryApply(op: string): boolean }; refresh(): void }, tab: DocTab) {
  if (!tab.recoveryOps?.length) return
  if (!tab.recoveryOps.every((op) => engine.doc.recoveryApply(op))) {
    // Before the editor says it changed, which starts autosave.
    markPart(tab.id)
    void showError(`Writan put back some of your unsaved edits to “${tab.title}”, but not all of them. Check it before you save. Until then, all of them stay on this computer.`, 'Some edits couldn’t be put back', true)
  }
  engine.refresh()
}
