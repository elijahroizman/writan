// Which of a Word document's versions have some text in them, for version history's search box.

import { useEffect, useRef, useState } from 'react'
import type { FileVersion } from '../lib/platform'
import { readVersion } from '../lib/protection'

/** After the last key, so a word being typed isn't searched for letter by letter. */
const TYPING_MS = 200
/** Between drawings of what's been found so far. */
const DRAW_MS = 100

/** By version id, whether it has the text, or null for one that couldn't be read. */
type Found = Map<string, boolean | null>

/**
 * Looks for `query` in `versions`, newest first, one file in memory at a time. It stops when the
 * text changes or the panel closes. A version added or renamed meanwhile doesn't start it over.
 * `onNewest` gets the newest version that has the text, as soon as it's known.
 */
export function useVersionSearch(path: string | null, versions: FileVersion[] | null, query: string, onNewest: (id: string) => void) {
  const [shown, setShown] = useState<{ query: string; found: Found }>({ query: '', found: new Map() })
  const known = useRef(shown)

  useEffect(() => {
    if (!path || !versions || !query) return
    const again = known.current.query === query
    if (!again) known.current = { query, found: new Map() }
    const { found } = known.current
    const draw = () => setShown({ query, found: new Map(found) })
    const left = versions.filter((v) => !found.has(v.id))
    if (!left.length) return draw()
    const stop = new AbortController()
    const search = async () => {
      const { versionHas } = await import('../engine/word/versions')
      let any = [...found.values()].includes(true)
      let drawn = 0
      for (const v of left) {
        const has = await readVersion(path, v.id)
          .then((bytes) => versionHas(bytes, query, stop.signal))
          .catch((err) => {
            if (!stop.signal.aborted) console.warn('version search', err)
            return null
          })
        if (stop.signal.aborted) return
        found.set(v.id, has)
        if (has && !any) onNewest(v.id)
        if (v === left[left.length - 1] || (has && (!any || performance.now() - drawn > DRAW_MS))) {
          drawn = performance.now()
          draw()
        }
        any ||= !!has
      }
    }
    const timer = setTimeout(() => void search(), again ? 0 : TYPING_MS)
    return () => {
      clearTimeout(timer)
      stop.abort()
    }
  }, [path, versions, query, onNewest])

  if (!query || !versions) return null
  const found = shown.query === query ? shown.found : new Map<string, boolean | null>()
  return {
    has: new Set(versions.filter((v) => found.get(v.id)).map((v) => v.id)),
    unread: versions.filter((v) => found.get(v.id) === null).length,
    searching: versions.some((v) => !found.has(v.id)),
  }
}
