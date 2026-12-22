import { useEffect } from 'react'
import { forgetAgentEdits, offerAgentUndo } from './agentEdits'
import { collabRuntime, tabEngines, type CollabEngine } from './state'

/** Connects an editor's engine to its tab's sharing, while both last. */
export function useShared(tabId: string, engine: CollabEngine | null) {
  useEffect(() => {
    if (!engine) return undefined
    tabEngines.set(tabId, engine)
    engine.nothingToUndo = () => offerAgentUndo(tabId)
    const detach = collabRuntime.attach(tabId, engine)
    return () => {
      if (tabEngines.get(tabId) === engine) tabEngines.delete(tabId)
      engine.nothingToUndo = null
      forgetAgentEdits(tabId)
      detach()
    }
  }, [tabId, engine])
}
