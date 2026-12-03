// One slide, drawn from the engine's display list at slide size and scaled to `width`: the
// thumbnails, the slideshow, transition previews and printing all use it. Lazy ones are drawn
// only when near the screen.

import { memo, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { isMobile } from '../../lib/platform'
import type { SlidesEngine } from './engine'
import './slides.css'

const visibleCallbacks = new WeakMap<Element, (v: boolean) => void>()
let sharedObserver: IntersectionObserver | null = null

function getObserver(): IntersectionObserver {
  return (sharedObserver ??= new IntersectionObserver(
    (entries) => {
      for (const entry of entries) visibleCallbacks.get(entry.target)?.(entry.isIntersecting)
    },
    { rootMargin: '600px 0px' },
  ))
}

export const SlideImage = memo(function SlideImage({ engine, index, revision, width, lazy = true }: { engine: SlidesEngine; index: number; revision: number; width: number; lazy?: boolean }) {
  const ref = useRef<HTMLDivElement>(null)
  const [visible, setVisible] = useState(!lazy)
  // Memoized by revision, so it hears separately that equations became drawable.
  useSyncExternalStore(engine.subscribe, () => engine.mediaVersion)
  useEffect(() => {
    if (!lazy) return
    const el = ref.current!
    visibleCallbacks.set(el, setVisible)
    const observer = getObserver()
    observer.observe(el)
    return () => {
      observer.unobserve(el)
      visibleCallbacks.delete(el)
    }
  }, [lazy])
  const scale = width / engine.width
  // zoom lays the slide out in 1/64 px steps, rounding down: a phone's thumbnail then ends a hair
  // short of its frame and the frame's white shows as a sliver down the right edge. Half a pixel
  // over, clipped by the frame, covers it.
  const zoom = isMobile ? (width + 0.5) / engine.width : scale
  return (
    <div ref={ref} className="slide-preview" style={{ width, height: engine.height * scale }}>
      {visible && (
        <div
          className="slide-surface"
          // zoom scales like a transform without making a layer of its own. Inside a rounded
          // overflow clip, WebKitGTK cuts a transformed layer a hair tighter and the preview's
          // white background shows as a bright crescent at the corners.
          style={{ width: engine.width, height: engine.height, zoom }}
          // Drawn per revision, so this changes only when the slide does.
          dangerouslySetInnerHTML={{ __html: engine.html(index) }}
          data-revision={revision}
        />
      )}
    </div>
  )
})
