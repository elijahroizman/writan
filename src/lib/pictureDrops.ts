// Where on the window dropped pictures go into a document instead of opening (components/FileDrops.tsx).

import { useEffect, useRef } from 'react'
import { formatFromHint } from './images/formats'

/** Puts pictures dropped at a point on screen into the document. `read` gets them. */
export type TakePictures = (read: () => Promise<File[]>, clientX: number, clientY: number) => void

const takers = new Map<Element, { take: TakePictures; pages?: string }>()

/** Has pictures dropped on the element go to `take`, while `on`. `pages` finds the pages in it, if it has them. */
export function usePictureDrops(element: () => Element | null, take: TakePictures, on = true, pages?: string) {
  const latest = useRef(take)
  latest.current = take
  useEffect(() => {
    const el = on ? element() : null
    if (!el) return
    takers.set(el, { take: (...drop) => latest.current(...drop), pages })
    return () => void takers.delete(el)
  }, [on, pages])
}

/**
 * What takes files with these names, when they're dropped at a point on screen: only pictures, and
 * only where nothing is over it. `into` is the page nearest the point, or all of what takes them.
 */
export function takerAt(names: readonly string[], clientX: number, clientY: number): { into: Element; take: TakePictures } | null {
  if (!names.length || !names.every(formatFromHint)) return null
  for (let el = document.elementFromPoint(clientX, clientY); el; el = el.parentElement) {
    const taker = takers.get(el)
    if (!taker) continue
    const away = (page: Element) => {
      const { top, bottom } = page.getBoundingClientRect()
      return Math.max(top - clientY, clientY - bottom, 0)
    }
    const pages = taker.pages ? [...el.querySelectorAll(taker.pages)] : []
    return { into: pages.length ? pages.reduce((a, b) => (away(b) < away(a) ? b : a)) : el, take: taker.take }
  }
  return null
}
