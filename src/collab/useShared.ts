import { useEffect } from 'react'
import { forgetAgentEdits, offerAgentUndo } from './agentEdits'
import { collabRuntime, forgetKept, forgetUndoLeft, noteUndoLeft, tabEngines, type CollabEngine } from './state'

/** Connects an editor's engine to its tab's sharing, while both last. */
export function useShared(tabId: string, engine: CollabEngine | null) {
  useEffect(() => {
    if (!engine) return undefined
    tabEngines.set(tabId, engine)
    engine.nothingToUndo = () => void offerAgentUndo(tabId)
    engine.undoLeft = (cmd, all, done, gone) => noteUndoLeft(tabId, cmd, all, done, gone)
    const detach = collabRuntime.attach(tabId, engine)
    return () => {
      if (tabEngines.get(tabId) === engine) tabEngines.delete(tabId)
      engine.nothingToUndo = null
      engine.undoLeft = null
      forgetUndoLeft(tabId)
      forgetKept(tabId)
      forgetAgentEdits(tabId)
      detach()
    }
  }, [tabId, engine])
}
