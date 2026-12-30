// What the inspector's Paragraph section opens for the selected paragraphs: borders and shading, tab stops,
// and what keeps them together on a page. The engine's code and panels load on demand.

import { ArrowRightToLine, FoldVertical, Square } from 'lucide-react'
import { lazy, Suspense, useState, type ReactNode } from 'react'
import { IconButton } from '../../components/ui'
import { useDocxEditor } from '../../engine/word/react'
import { showError } from '../../lib/platform'
import { Tools } from '../blocks'
import type { Panel } from './ParagraphFormatPanel'

const ParagraphFormatPanel = lazy(() => import('./ParagraphFormatPanel').then((m) => ({ default: m.ParagraphFormatPanel })))

const PANELS: [Panel, string, ReactNode][] = [
  ['borders', 'Borders and shading', <Square size={15} key="b" />],
  ['tabs', 'Tab stops', <ArrowRightToLine size={15} key="t" />],
  ['keep', 'Keep together', <FoldVertical size={15} key="k" />],
]

/** `children` are more buttons for the row. */
export function ParagraphFormat({ children }: { children?: ReactNode }) {
  const editor = useDocxEditor()
  const [open, setOpen] = useState<Panel | null>(null)
  const show = async (panel: Panel) => {
    if (open === panel) return setOpen(null)
    try {
      await editor?.loadCommands()
    } catch {
      return showError('Check your internet connection and try again.', 'Writan couldn’t load these settings')
    }
    setOpen(panel)
  }
  return (
    <>
      <Tools>
        {PANELS.map(([panel, label, icon]) => (
          <IconButton key={panel} label={label} active={open === panel} aria-expanded={open === panel} disabled={!editor} onMouseDown={(e) => e.preventDefault()} onClick={() => void show(panel)}>
            {icon}
          </IconButton>
        ))}
        {children}
      </Tools>
      {open && (
        <Suspense fallback={null}>
          <ParagraphFormatPanel panel={open} />
        </Suspense>
      )}
    </>
  )
}
