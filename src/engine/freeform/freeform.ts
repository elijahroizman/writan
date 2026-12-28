// Drawing freeforms and editing shapes' points: what's being drawn or edited, in which document. A view
// that can do it shows DrawPath.tsx and EditPoints.tsx over its page while this says so.

import { create } from 'zustand'
import type { Path } from './path'

export type DrawTool = 'curve' | 'freeform' | 'scribble'

/** Paths that are filled together, as the engine has a shape's (`geometry::freeform` in Rust). */
export interface Freeform {
  lines: Path[]
  /** How they're filled, by DrawingML's name for it, `norm` if not given, and whether they're drawn along. */
  fill?: string
  stroke?: boolean
}

interface Doc {
  readonly styles: { prefix: string }
}

interface FreeformState {
  /** The document is by what no other open one has, not the engine, which would stay in memory. */
  drawing: { in: string; tool: DrawTool } | null
  points: { in: string; id: string } | null
}

export const useFreeform = create<FreeformState>(() => ({ drawing: null, points: null }))

export const startDrawing = (engine: Doc, tool: DrawTool) => useFreeform.setState({ drawing: { in: engine.styles.prefix, tool }, points: null })
export const editPoints = (engine: Doc, id: string) => useFreeform.setState({ drawing: null, points: { in: engine.styles.prefix, id } })
export const stopFreeform = () => useFreeform.setState({ drawing: null, points: null })

/** Whether a key is for a field, and not for the page. */
export const typingElsewhere = (e: KeyboardEvent) => !!(e.target as HTMLElement).closest?.('input, select, textarea:not([data-engine-input]), [contenteditable]')

/** What's being drawn in a document, and the shape in it whose points are being edited. */
export function useFreeformIn(engine: Doc) {
  const tool = useFreeform((s) => (s.drawing?.in === engine.styles.prefix ? s.drawing.tool : null))
  const pointsOf = useFreeform((s) => (s.points?.in === engine.styles.prefix ? s.points.id : null))
  return { tool, pointsOf }
}
