// Where on the window dropped pictures go into a document instead of opening (components/FileDrops.tsx).

import { useEffect, useRef } from 'react'
import { formatFromHint } from './images/formats'

/** Puts pictures dropped at a point on screen into the document. `read` gets them. */
export type TakePictures = (read: () => Promise<File[]>, clientX: number, clientY: number) => void

const takers = new Map<Element, TakePictures>()

/** Has pictures dropped on the element go to `take`, while `on`. */
export function usePictureDrops(element: () => Element | null, take: TakePictures, on = true) {
  const latest = useRef(take)
  latest.current = take
  useEffect(() => {
    const el = on ? element() : null
    if (!el) return
    takers.set(el, (...drop) => latest.current(...drop))
    return () => void takers.delete(el)
  }, [on])
}

/** What takes files with these names, when they're dropped at a point on screen: only pictures, and only where nothing is over it. */
export function takerAt(names: readonly string[], clientX: number, clientY: number): { el: Element; take: TakePictures } | null {
  if (!names.length || !names.every(formatFromHint)) return null
  for (let el = document.elementFromPoint(clientX, clientY); el; el = el.parentElement) {
    const take = takers.get(el)
    if (take) return { el, take }
  }
  return null
}
