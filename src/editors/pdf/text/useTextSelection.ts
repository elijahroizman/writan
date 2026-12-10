import type { RefObject } from 'react'
import { useEffect, useRef, useState } from 'react'
import type { DocStore } from '../engine/store'
import type { ViewerHandle } from '../viewer/Viewer'
import { TextSelection } from './selection'

/**
 * A text selection for the pages in `viewer`, listening to the pointer and keyboard there once the
 * viewer is on screen. It's dropped when the pages change (moved, turned, deleted).
 */
export function useTextSelection(store: DocStore | null, viewer: RefObject<ViewerHandle | null>): TextSelection | null {
  const [selection, setSelection] = useState<TextSelection | null>(null)
  useEffect(() => {
    if (!store) return
    const s = new TextSelection({
      store,
      locate: (x, y) => viewer.current?.locate(x, y) ?? null,
      reveal: (index, box) => viewer.current?.reveal(index, box),
    })
    let pages = store.pages
    const unsubscribe = store.subscribe(() => {
      if (store.pages === pages) return
      pages = store.pages
      s.clear()
    })
    setSelection(s)
    return () => {
      unsubscribe()
      s.destroy()
      setSelection(null)
    }
  }, [store, viewer])

  // The viewer's element comes once it renders; attach to it then, and again if it's replaced.
  const attached = useRef<{ el: HTMLElement; selection: TextSelection; off(): void } | null>(null)
  useEffect(() => {
    const el = viewer.current?.scroller() ?? null
    const was = attached.current
    if (was && was.el === el && was.selection === selection) return
    was?.off()
    attached.current = null
    if (!el || !selection) return
    selection.attach(el)
    const onKey = (e: KeyboardEvent) => {
      if ((e.target as Element).closest?.('input, textarea, select, [contenteditable]')) return
      if (selection.keyDown(e)) {
        e.preventDefault()
        e.stopPropagation()
      }
    }
    el.addEventListener('keydown', onKey)
    attached.current = { el, selection, off: () => el.removeEventListener('keydown', onKey) }
  })
  useEffect(() => () => attached.current?.off(), [])
  return selection
}
