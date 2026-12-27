// The format painter in Word, Excel and PowerPoint: what formatting was copied, and whether the next
// selection takes it. Each engine copies and paints its own kind of formatting (its painter.rs). The
// views call `paintSelection` when the pointer lets go of a selection.

import { useEffect } from 'react'
import { create } from 'zustand'
import { showError } from '../lib/platform'
import type { EngineKind } from './kind'
import './painter.css'

/** What an engine does for the painter. */
export interface Painted {
  readonly kind: EngineKind
  readonly styles: { prefix: string }
  readonly disposed: boolean
  /** Whether the painter's code is here. Word's and Excel's loads the first time it's used. */
  readonly commandsHere: boolean
  /** What's selected, to tell whether it still is. */
  readonly selectionKey: string
  loadCommands(): Promise<void>
  /** How the selection looks, for `paintFormat`; null when there's nothing there to copy. */
  copyFormat(): string | null
  /** Makes the selection look so. `elsewhere`: it was copied in another document. */
  paintFormat(look: string, elsewhere: boolean): boolean
}

interface Copied {
  look: string
  /** The document it's from, by what no other open one has. Not the engine, which would stay in memory. */
  from: string
}

interface PainterState {
  /** The formatting last copied in each kind of document. */
  copied: Partial<Record<EngineKind, Copied>>
  /** The kind of document being painted in: the next selection there, or every one until it's turned off. */
  painting: { kind: EngineKind; until: 'once' | 'off' } | null
}

export const usePainter = create<PainterState>(() => ({ copied: {}, painting: null }))

let asked = 0

/** Does something with the painter, at once or as soon as its code is here. By then something else may be
 * selected, or something else asked for; then it does nothing. */
function withCode(engine: Painted, act: () => boolean): boolean {
  const mine = ++asked
  if (engine.commandsHere) return act()
  const at = engine.selectionKey
  void engine.loadCommands().then(
    () => void (!engine.disposed && mine === asked && engine.selectionKey === at && act()),
    () => showError('Check your internet connection and try again.', 'Writan couldn’t load the format painter'),
  )
  return true
}

/** Keeps how the selection looks. False when there's nothing to copy. */
export const copyFormat = (engine: Painted) => withCode(engine, () => copy(engine))

function copy(engine: Painted): boolean {
  const look = engine.copyFormat()
  if (!look) return false
  usePainter.setState((s) => ({ copied: { ...s.copied, [engine.kind]: { look, from: engine.styles.prefix } } }))
  return true
}

/** Gives the selection the copied formatting. False when there's none. */
export function pasteFormat(engine: Painted): boolean {
  const copied = usePainter.getState().copied[engine.kind]
  return !!copied && withCode(engine, () => engine.paintFormat(copied.look, copied.from !== engine.styles.prefix))
}

/** Copies the selection's formatting for the next one, or for every one until `stopPainting`. */
export function startPainting(engine: Painted, until: 'once' | 'off'): boolean {
  return withCode(engine, () => {
    if (!copy(engine)) return false
    usePainter.setState({ painting: { kind: engine.kind, until } })
    return true
  })
}

export function stopPainting() {
  asked++
  usePainter.setState({ painting: null })
}

export const isPainting = (engine: Painted) => usePainter.getState().painting?.kind === engine.kind

/** Paints what was just selected with the pointer, if the painter is on. */
export function paintSelection(engine: Painted) {
  if (!isPainting(engine)) return
  pasteFormat(engine)
  if (usePainter.getState().painting?.until === 'once') stopPainting()
}

/** The class that gives a view the painter's pointer. While it's on, Escape turns it off. */
export function usePainting(engine: Painted, active = true): string {
  const on = usePainter((s) => s.painting?.kind === engine.kind) && active
  useEffect(() => {
    if (!on) return
    const stop = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return
      e.preventDefault()
      e.stopPropagation()
      stopPainting()
    }
    window.addEventListener('keydown', stop, true)
    return () => window.removeEventListener('keydown', stop, true)
  }, [on])
  return on ? 'painting' : ''
}
