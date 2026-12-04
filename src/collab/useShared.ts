import { useEffect } from 'react'
import { collabRuntime, type CollabEngine } from './state'

/** Connects an editor's engine to its tab's sharing, while both last. */
export function useShared(tabId: string, engine: CollabEngine | null) {
  useEffect(() => (engine ? collabRuntime.attach(tabId, engine) : undefined), [tabId, engine])
}
