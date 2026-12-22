// One slide, drawn from the engine's display list at slide size and scaled to `width`: the
// thumbnails, the slideshow and transition previews use it. Lazy ones are drawn only when near the
// screen. With a dark page (engine/pageColors.ts), a light slide shows in its colors, except in the
// slideshow (`real`), which shows the slides as the audience sees them. The others show big pictures
// as smaller copies (thumbs.ts), and the slideshow big photos on canvases (photos.ts).

import { memo, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react'
import type { SlidesEngine } from './engine'
import { useDarkPage } from '../pageColors'
import { usePhotos } from './photos'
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
  const drawn = shown?.html
  const html = drawn === undefined ? drawn : real ? engine.photos.html(drawn) : engine.small.html(drawn, scale)
  useLayoutEffect(() => {
    if (html !== undefined && !real) engine.small.fill(ref.current!)
  }, [engine, html, real])
  usePhotos(engine.photos, ref, html, scale, real)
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
          // Not `zoom`: WebKitGTK and Safari draw zoomed text at 9 px or more, whatever the zoom,
          // while its place shrinks, so a thumbnail's lines pile up. A transformed layer is cut a
          // hair tighter than its rounded clip there, so the white is the surface's, not the
          // preview's, where it would show at the corners.
          style={{ width: engine.width, height: engine.height, transform: `scale(${scale})` }}
          // Drawn per revision, so this changes only when the slide does.
          dangerouslySetInnerHTML={{ __html: html! }}
          data-revision={revision}
        />
      )}
    </div>
  )
})
