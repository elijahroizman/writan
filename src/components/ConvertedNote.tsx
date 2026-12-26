// The line above a document from an older format: what it is, and where its changes go.

import { FileCheck, FileInput } from 'lucide-react'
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
  if (format && tab.path) {
    return (
      <div className="converted-note" role="note">
        <FileInput size={15} />
        <span>
          Opened from {basename(tab.path)}. If you edit it, Writan saves a new {basename(newName(tab.path, format))} beside it. {LEFT_OUT[format]}
        </span>
      </div>
    )
  }
  if (!saved || over || !tab.path) return null
  return (
    <div className="converted-note" role="status">
      <FileCheck size={15} />
      <span>
        Saved as {basename(tab.path)}. {saved} hasn’t changed.
      </span>
    </div>
  )
}
