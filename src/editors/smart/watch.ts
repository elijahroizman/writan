// What the smart sidebar notices in a document, from its keys and pointer: that somebody typed, never what.

import type { TabbedSidebarKind } from '../../state/settings'
import { known, type Happened } from './choose'

const MOVES = /^(Arrow|Home$|End$|Page|Tab$)/
const COMMANDS: Record<string, Happened> = { z: 'undo', y: 'undo', v: 'paste', c: 'copy', x: 'copy', a: 'go', s: 'file', f: 'file', p: 'file' }
/** The block that has what a shortcut does. */
const BLOCKS: Record<TabbedSidebarKind, Record<string, string>> = {
  docx: { b: 'text', i: 'text', u: 'text', e: 'paragraph', l: 'paragraph', r: 'paragraph', j: 'paragraph', k: 'insert' },
  pptx: { b: 'text', i: 'text', u: 'text', e: 'text', l: 'text', r: 'text', j: 'text', k: 'link', m: 'insert' },
  xlsx: { b: 'cells', i: 'cells', u: 'cells', '1': 'cells', k: 'chart' },
}

/** What a key press in the document was, or null for one that says nothing. */
export function keyed(kind: TabbedSidebarKind, e: Pick<KeyboardEvent, 'key' | 'ctrlKey' | 'metaKey' | 'altKey'>): Happened | null {
  if (e.ctrlKey !== e.metaKey && !e.altKey) {
    const key = e.key.toLowerCase()
    const block = BLOCKS[kind][key]
    if (block) return { block: known(kind, block), here: false }
    if (COMMANDS[key]) return COMMANDS[key]
  }
  if (MOVES.test(e.key)) return 'go'
  if (e.key === 'Backspace' || e.key === 'Delete') return 'delete'
  return e.key === 'Enter' || (e.key.length === 1 && e.ctrlKey === e.altKey && !e.metaKey) ? 'type' : null
}

/** Says what happens in the document around `el`, but not in the inspector. */
export function watchDocument(kind: TabbedSidebarKind, el: HTMLElement, said: (what: Happened) => void): () => void {
  const view = el.closest<HTMLElement>('.view')
  const pane = el.closest<HTMLElement>('.pane')
  if (!view) return () => {}
  // Keys land on the page itself while nothing has the keyboard.
  const inDocument = ({ target: t }: Event) => view.dataset.active === 'true' && !pane?.contains(t as Node) && (t === document.body || view.contains(t as Node))
  const key = (e: KeyboardEvent) => {
    const what = inDocument(e) ? keyed(kind, e) : null
    if (what) said(what)
  }
  const down = (e: Event) => void (inDocument(e) && said('go'))
  const wheel = (e: Event) => void (inDocument(e) && said('scroll'))
  window.addEventListener('keydown', key, true)
  window.addEventListener('pointerdown', down, true)
  window.addEventListener('wheel', wheel, { capture: true, passive: true })
  return () => {
    window.removeEventListener('keydown', key, true)
    window.removeEventListener('pointerdown', down, true)
    window.removeEventListener('wheel', wheel, true)
  }
}
