// One slide, drawn from the engine's display list at slide size and scaled to `width`: the
// thumbnails, the slideshow and transition previews use it. Lazy ones are drawn only when near the
// screen. With a dark page (engine/pageColors.ts), a light slide shows in its colors, except in the
// slideshow (`real`), which shows the slides as the audience sees them.

import { memo, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import type { SlidesEngine } from './engine'
import { useDarkPage } from '../pageColors'
import './slides.css'

const mobile = import.meta.env.VITE_MOBILE === '1'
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

export const SlideImage = memo(function SlideImage({ engine, index, revision, width, lazy = true, real = false }: { engine: SlidesEngine; index: number; revision: number; width: number; lazy?: boolean; real?: boolean }) {
  const ref = useRef<HTMLDivElement>(null)
  const [visible, setVisible] = useState(!lazy)
  useDarkPage()
  // Memoized by revision, so it listens only to late media/equation arrivals instead of every edit.
  useSyncExternalStore(engine.subscribeMedia, engine.getMediaVersion)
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
  const shown = visible ? (real ? { html: engine.html(index), paper: null } : engine.screenHtml(index)) : null
  return (
    <div
      ref={ref}
      className="slide-preview"
      data-page-colors={shown?.paper ? '' : undefined}
      style={{ width, height: engine.height * scale, ...(shown?.paper ? { ['--slide-paper' as string]: shown.paper } : {}) }}
    >
      {shown && (
        <div
          className="slide-surface"
          // zoom scales like a transform without making a layer of its own. Inside a rounded
          // overflow clip, WebKitGTK cuts a transformed layer a hair tighter and the preview's
          // white background shows as a bright crescent at the corners. On a phone or tablet a
          // transform instead: iPad text autosizing draws zoomed text at its unzoomed size.
          style={{ width: engine.width, height: engine.height, ...(mobile ? { transform: `scale(${scale})` } : { zoom: scale }) }}
          // Drawn per revision, so this changes only when the slide does.
          dangerouslySetInnerHTML={{ __html: shown.html }}
          data-revision={revision}
        />
      )}
    </div>
  )
})
