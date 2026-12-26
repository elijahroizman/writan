// The read / split / write switch that Markdown and LaTeX
// share, with the view-* shortcuts (⌘E cycles).

import { BookOpen, Columns2, SquarePen } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useWorkspace, type DocTab } from '../state/workspace'
import { withKeys } from '../state/shortcuts'
import { Segmented } from './ui'

/** Source-and-preview editors: the preview, both side by side, or the source. */
export type ViewMode = 'read' | 'split' | 'write'

const ORDER: ViewMode[] = ['read', 'split', 'write']

export const DEFAULT_VIEW_LABELS: Record<ViewMode, string> = { read: 'Read', split: 'Edit with preview', write: 'Edit source' }

/** The view a view-* command asks for, from the current one. */
export function nextView(current: ViewMode, command: ViewMode | 'cycle'): ViewMode {
  return command === 'cycle' ? ORDER[(ORDER.indexOf(current) + 1) % ORDER.length] : command
}

/** What each open tab shows, for the editor that takes over when its file is loaded again. */
const views = new Map<string, ViewMode>()

/** A document opens to read, and a new one with its source showing. One loaded again stays as it was. */
export function useView(tab: DocTab) {
  const { id } = tab
  const [view, setView] = useState<ViewMode>(() => views.get(id) ?? (tab.bytes ? 'read' : 'split'))
  useEffect(() => {
    views.set(id, view)
    return () => {
      if (!useWorkspace.getState().tabs.some((t) => t.id === id)) views.delete(id)
    }
  }, [id, view])
  return [view, setView] as const
}

export function ViewSwitch({ mode, setMode, labels = DEFAULT_VIEW_LABELS }: { mode: ViewMode; setMode: (mode: ViewMode) => void; labels?: Record<ViewMode, string> }) {
  return (
    <Segmented
      value={mode}
      onChange={setMode}
      options={[
        { value: 'read', icon: <BookOpen size={13} />, label: labels.read, title: withKeys(labels.read, 'view-read') },
        { value: 'split', icon: <Columns2 size={13} />, label: labels.split, title: withKeys(labels.split, 'view-split') },
        { value: 'write', icon: <SquarePen size={13} />, label: labels.write, title: withKeys(labels.write, 'view-write') },
      ]}
    />
  )
}
