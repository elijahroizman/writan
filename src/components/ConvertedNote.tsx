// In the footer of a document from an older format: where it came from, and where its changes go.

import { useEffect, useState } from 'react'
import { convertedFrom, LEFT_OUT, newName } from '../lib/oldFormats'
import { basename } from '../lib/platform'
import type { DocTab } from '../state/workspace'

/** How long it says where the document went, once it's saved. */
const SAVED_SHOWS = 10_000

export function ConvertedNote({ tab }: { tab: DocTab }) {
  const format = convertedFrom(tab)
  const [over, setOver] = useState(false)
  const saved = !format && tab.savedFrom
  useEffect(() => {
    if (!saved) return
    setOver(false)
    const timer = window.setTimeout(() => setOver(true), SAVED_SHOWS)
    return () => window.clearTimeout(timer)
  }, [saved])
  if (!tab.path || (!format && (!saved || over))) return null
  const name = basename(tab.path)
  return (
    <span className="converted-note" role="status" title={format ? LEFT_OUT[format] : undefined}>
      {format ? `Opened from ${name}. Edits save to a new ${basename(newName(tab.path, format))}` : `Saved as ${name}. ${saved} hasn’t changed`}
    </span>
  )
}
