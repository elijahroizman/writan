import {ChevronLeft,ChevronRight,Pause,Play,X} from 'lucide-react'
import { resolveTransitionDurationMs } from './transitions'
import type { ReactNode } from 'react'
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import * as platform from '../../lib/platform'
import { track } from '../../state/analytics'
import { SlideImage } from '../../engine/slides/SlideImage'
import { useEngineSelector } from '../../engine/selector'
import { SlideSwap } from './SlideSwap'
import type { Element, SlideInfo, SlidesEngine } from '../../engine/slides/engine'
import { parseVideoLink } from './video'
import { VideoFrame } from './VideoFrame'
import type { AnimationStep } from '../../engine/slides/engine'
import { NO_STEPS, hiddenAfter, showSteps, stepBack, stepDuration } from './animations'

const resolveDuration = (slide: SlideInfo | undefined) => resolveTransitionDurationMs(slide?.transition)

/**
 * Full-screen slideshow. Arrow keys, space or a click advance; esc ends. Clicking an object
 * with a link opens it, and video links play right on the slide. Moving forward plays the
 * slide's animations a click at a time, clicking a trigger shape plays its own animation,
 * then the next slide's transition, and a slide set to advance after a time does so.
 */
export function PresentMode({
  engine,
  startIndex,
  onExit,
}: {
  engine: SlidesEngine
  startIndex: number
  onExit: (lastIndex: number) => void
}) {
  // Follow slide list / drawing changes while presenting (e.g. remote edits or hidden toggles).
  useEngineSelector(engine, (e) => ({ slidesVersion: e.slidesVersion, paintVersion: e.paintVersion }), null)
  const slides = engine.slides
  // Hidden slides are skipped, but we report positions in the full deck.
  const order = useMemo(() => slides.map((s, i) => ({ s, i })).filter(({ s }) => !s.hidden), [slides])
  // Track the shown slide by ID so reorders keep us on it, with a clamped fallback if it disappears.
  const [target, setTarget] = useState<{ id: string | null; fallbackPos: number }>(() => {
    const initial = Math.max(0, order.findIndex(({ i }) => i >= startIndex))
    return { id: order[initial]?.s.id ?? null, fallbackPos: initial }
  })
  const pos = useMemo(() => {
    if (!order.length) return -1
    if (target.id !== null) {
      const byId = order.findIndex(({ s }) => s.id === target.id)
      if (byId >= 0) return byId
    }
    return Math.min(order.length - 1, Math.max(0, target.fallbackPos))
  }, [order, target])
  // The slide being left, while the next one's transition plays over it.
  const [swap, setSwap] = useState<{ fromId: string | null; run: number }>({ fromId: null, run: 0 })
  const [video, setVideo] = useState<{ embed: string; rect: { left: number; top: number; width: number; height: number } } | null>(null)
  const [box, setBox] = useState({ width: window.innerWidth, height: window.innerHeight })
  // How many of the slide's animation steps have played, and whether the last one plays now.
  const [build, setBuild] = useState({ done: 0, play: false })
  // The interactive sequences already played on this slide, with the main-build position their click happened at.
  const [playedTriggers, setPlayedTriggers] = useState<{ at: number; afterDone: number }[]>([])
  const stageRef = useRef<HTMLDivElement>(null)
  const exitRef = useRef(onExit)
  exitRef.current = onExit
  const elementsCacheRef = useRef(new Map<string, Element[]>())
  const triggerCacheRef = useRef(new Map<string, { at: number; afterDone: number }[]>())

  useEffect(() => track('feature_used', { feature: 'present_slides', kind: 'pptx' }), [])

  // Pre-warm the next slide in idle time so advancing is instant.
  useEffect(() => {
    const next = pos >= 0 ? order[pos + 1] : undefined
    if (!next) return
    const warm = () => {
      engine.html(next.i)
    }
    if (typeof requestIdleCallback === 'function') {
      const id = requestIdleCallback(warm, { timeout: 200 })
      return () => cancelIdleCallback(id)
    }
    const id = window.setTimeout(warm, 50)
    return () => window.clearTimeout(id)
  }, [engine, order, pos])

  const current = pos >= 0 ? order[pos] : undefined
  // Keep fallbackPos current across reorders; if the shown slide disappeared, adopt the visible fallback cleanly.
  useEffect(() => {
    const liveId = current?.s.id ?? null
    const nextFallback = Math.max(0, pos)
    if (liveId === target.id) {
      if (nextFallback !== target.fallbackPos) setTarget({ id: liveId, fallbackPos: nextFallback })
      return
    }
    setTarget({ id: liveId, fallbackPos: nextFallback })
    setVideo(null)
    setSwap((s) => ({ fromId: null, run: s.run }))
    setBuild({ done: 0, play: false })
    setPlayedTriggers(liveId ? (triggerCacheRef.current.get(liveId) ?? []).filter(({ afterDone }) => afterDone <= 0) : [])
  }, [current?.s.id, target.id, target.fallbackPos, pos])
  // Stabilize animation arrays across order-only slide list updates so Steps does not replay.
  const stepsJson = current?.s.animations?.length ? JSON.stringify(current.s.animations) : ''
  const steps = useMemo<readonly AnimationStep[]>(() => (stepsJson ? (JSON.parse(stepsJson) as AnimationStep[]) : NO_STEPS), [stepsJson])
  const triggerStepsJson = current?.s.triggeredAnimations?.length ? JSON.stringify(current.s.triggeredAnimations) : ''
  const triggerSteps = useMemo<readonly AnimationStep[]>(
    () => (triggerStepsJson ? (JSON.parse(triggerStepsJson) as AnimationStep[]) : NO_STEPS),
    [triggerStepsJson],
  )
  const playedTriggerSteps = playedTriggers.map(({ at }) => triggerSteps[at]).filter((step): step is AnimationStep => !!step)
  // Played triggers stay where their click happened in the main build; pending ones still hide
  // their entrance targets without taking clicks of their own.
  const playbackSteps = useMemo(() => {
    const pendingTriggerSteps = triggerSteps.filter((_, at) => !playedTriggers.some((played) => played.at === at))
    const out: AnimationStep[] = []
    let cursor = 0
    playedTriggers.forEach(({ at, afterDone }) => {
      out.push(...steps.slice(cursor, afterDone))
      const step = triggerSteps[at]
      if (step) out.push(step)
      cursor = afterDone
    })
    out.push(...steps.slice(cursor), ...pendingTriggerSteps)
    return out
  }, [steps, triggerSteps, playedTriggers])
  const playbackDone = build.done + playedTriggerSteps.length
  const rememberTriggers = (slide: SlideInfo | undefined, played: { at: number; afterDone: number }[]) => {
    if (slide) triggerCacheRef.current.set(slide.id, played)
  }
  const finish = useCallback(() => exitRef.current(current?.i ?? Math.min(Math.max(0, slides.length - 1), startIndex)), [current?.i, slides.length, startIndex])
  const go = useCallback(
    (delta: number) => {
      setVideo(null)
      if (!order.length || pos < 0) return
      if (delta > 0 && build.done < steps.length) return setBuild({ done: build.done + 1, play: true })
      const back = delta < 0 ? stepBack(steps, build.done) : null
      if (back != null) {
        setPlayedTriggers(playedTriggers.filter(({ afterDone }) => afterDone <= back))
        return setBuild({ done: back, play: false })
      }
      const next = Math.min(order.length - 1, Math.max(0, pos + delta))
      if (next === pos) return
      rememberTriggers(current?.s, playedTriggers)
      setPlayedTriggers(triggerCacheRef.current.get(order[next].s.id) ?? [])
      setSwap((s) => ({ fromId: delta > 0 ? (current?.s.id ?? null) : null, run: s.run + 1 }))
      setTarget({ id: order[next].s.id, fallbackPos: next })
      // Going back shows the slide before as it was left.
      setBuild({ done: delta > 0 ? 0 : (order[next].s.animations?.length ?? 0), play: false })
    },
    [order, pos, build.done, steps, current?.s, playedTriggers],
  )
  const jump = useCallback(
    (next: number) => {
      if (!order.length) return
      const clamped = Math.min(order.length - 1, Math.max(0, next))
      rememberTriggers(current?.s, playedTriggers)
      setPlayedTriggers((triggerCacheRef.current.get(order[clamped].s.id) ?? []).filter(({ afterDone }) => afterDone <= 0))
      setSwap((s) => ({ fromId: null, run: s.run + 1 }))
      setTarget({ id: order[clamped].s.id, fallbackPos: clamped })
      setBuild({ done: 0, play: false })
    },
    [order, current?.s, playedTriggers],
  )

  const outgoing = swap.fromId && swap.fromId !== current?.s.id ? order.find(({ s }) => s.id === swap.fromId) : undefined
  // The time until what's playing has finished: the step that just played, or the transition.
  const settling = build.play ? stepDuration(playbackSteps[playbackDone - 1]) : build.done === 0 && outgoing ? resolveDuration(current?.s) : 0

  // Steps set to start with or after the previous one play by themselves.
  useEffect(() => {
    if (!steps[build.done]?.auto) return
    const timer = window.setTimeout(() => setBuild({ done: build.done + 1, play: true }), settling)
    return () => window.clearTimeout(timer)
  }, [steps, build.done, settling])

    // Advance on its own after the slide's timing, as PowerPoint does.
  const [paused,pause]=useState(false)
  const advanceAfter = paused ? undefined : current?.s.transition?.afterMs
  useEffect(() => {
    if (advanceAfter == null || video || pos < 0 || pos >= order.length - 1 || build.done < steps.length) return
    const timer = window.setTimeout(() => go(1), advanceAfter + settling)
    return () => window.clearTimeout(timer)
  }, [advanceAfter, video, pos, order.length, go, build.done, steps.length, settling])

  useEffect(() => {
    // The native window already occupies the screen. WKWebView cannot present a second fullscreen view here.
    if (import.meta.env.VITE_MOBILE === '1') {
      const setPresenting = (detail: boolean) => window.dispatchEvent(new CustomEvent('writanPresent', { detail }))
      setPresenting(true)
      return () => { setPresenting(false) }
    }
    void platform.setFullscreen(true)
    return () => {
      void platform.setFullscreen(false)
    }
  }, [])

  // Measure the stage itself. Full screen changes its box after
  // window.innerHeight, and a stale size scales the slide past the screen.
  useEffect(() => {
    const el = stageRef.current
    if (!el) return
    const measure = () => {
      const rect = el.getBoundingClientRect()
      if (rect.width > 0 && rect.height > 0) setBox({ width: rect.width, height: rect.height })
    }
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(el)
    return () => observer.disconnect()
  }, [])

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (['ArrowRight', 'ArrowDown', ' ', 'PageDown', 'Enter', 'n'].includes(e.key)) go(1)
      else if (['ArrowLeft', 'ArrowUp', 'PageUp', 'Backspace', 'p'].includes(e.key)) go(-1)
      else if (e.key === 'Home') jump(0)
      else if (e.key === 'End') jump(order.length - 1)
      else if (e.key === 'Escape') (video ? setVideo(null) : finish())
      else return
      e.preventDefault()
      e.stopImmediatePropagation()
    }
    // Capture phase so the editor underneath never sees these keys.
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [go, jump, finish, order.length, video])

  const stageWidth = import.meta.env.VITE_MOBILE === '1' ? Math.max(1, box.width - 24) : box.width
  const scale = Math.min(stageWidth / engine.width, box.height / engine.height)
  const width = engine.width * scale
  const height = engine.height * scale
  const left = (box.width - width) / 2
  const top = (box.height - height) / 2

  const onClick = (e: React.MouseEvent) => {
    if (!current) return
    // Hit-test linked objects, topmost first.
    const stage = stageRef.current!.getBoundingClientRect()
    const x = (e.clientX - stage.left - left) / scale
    const y = (e.clientY - stage.top - top) / scale
    const cacheKey = `${current.s.id}:${current.s.revision}`
    let elements = elementsCacheRef.current.get(cacheKey)
    if (!elements) {
      elements = JSON.parse(engine.doc.elements(current.i)) as Element[]
      if (elementsCacheRef.current.size > 32) elementsCacheRef.current.clear()
      elementsCacheRef.current.set(cacheKey, elements)
    }
    const hidden = hiddenAfter(playbackSteps, playbackDone)
    const hit = linkedAt(elements, x, y, hidden)
    const url = hit?.link?.url
    if (hit && url) {
      const videoLink = parseVideoLink(url)
      if (videoLink && videoLink.provider !== 'other') {
        setVideo({ embed: videoLink.embedUrl, rect: { left: left + hit.x * scale, top: top + hit.y * scale, width: hit.width * scale, height: hit.height * scale } })
      } else {
        void platform.openExternal(url)
      }
      return
    }
    const triggers = new Map(triggerSteps.flatMap((step, at) => (step.trigger == null ? [] : [[String(step.trigger), at]])))
    const triggerHit = triggerAt(elements, x, y, hidden, new Set(triggers.keys()))
    if (triggerHit) {
      const at = triggers.get(triggerHit.id)
      if (at == null || playedTriggers.some((played) => played.at === at)) return
      setPlayedTriggers([...playedTriggers, { at, afterDone: build.done }])
      setBuild({ done: build.done, play: true })
      return
    }
    if (video) setVideo(null)
    else if (build.done < steps.length) go(1)
    else if (current.s.transition?.onClick === false) return
    else if (pos >= order.length - 1) finish()
    else go(1)
  }

  return (
    <div className="present" onClick={onClick} ref={stageRef}>
      {current && (
        <div style={{ position: 'absolute', left, top, width, height }}>
          <SlideSwap
            run={swap.run}
            transition={current.s.transition}
            outgoing={
              outgoing && (
                <Steps engine={engine} steps={outgoing.s.animations ?? NO_STEPS} done={outgoing.s.animations?.length ?? 0} play={false}>
                  <SlideImage engine={engine} index={outgoing.i} revision={outgoing.s.revision} width={width} lazy={false} real />
                </Steps>
              )
            }
            incoming={
              <Steps key={current.s.id} engine={engine} steps={playbackSteps} done={playbackDone} play={build.play}>
                <SlideImage engine={engine} index={current.i} revision={current.s.revision} width={width} lazy={false} real />
              </Steps>
            }
          />
        </div>
      )}
      {video && <VideoFrame embed={video.embed} style={video.rect} onClose={() => setVideo(null)} />}
      {import.meta.env.VITE_MOBILE==='1'?<>
        <div className="m-top m-present-top" onClick={e=>e.stopPropagation()}>
          <button className="m-circle" aria-label="Exit presentation" onClick={finish}><X/></button>
          <strong>{order.length?pos+1:0} / {order.length}</strong>
          <button className="m-circle" aria-label={paused?'Resume':'Pause'} onClick={()=>pause(!paused)}>{paused?<Play/>:<Pause/>}</button>
        </div>
        <div className="m-top m-present-nav" onClick={e=>e.stopPropagation()}>
          <button className="m-circle" aria-label="Previous slide" onClick={()=>go(-1)}><ChevronLeft/></button>
          <button className="m-circle" aria-label="Next slide" onClick={()=>go(1)}><ChevronRight/></button>
        </div>
      </>:<div className="present-hud">
        {order.length ? `${pos + 1} / ${order.length}` : '0 / 0'} · Esc to exit
      </div>}
    </div>
  )
}

/** A drawn slide shown as it is after `done` animation steps, with step `done` playing if `play`. */
function Steps({ engine, steps, done, play, children }: { engine: SlidesEngine; steps: readonly AnimationStep[]; done: number; play: boolean; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null)
  // Media finishing inside the slide redraws its HTML, dropping the visibility styles. Counting
  // those redraws applies the animation state to the fresh frames without restarting other renders.
  const [drawing, setDrawing] = useState(0)
  useEffect(() => {
    const surface = ref.current?.querySelector('.slide-surface')
    if (!surface) return
    const observer = new MutationObserver(() => setDrawing((n) => n + 1))
    observer.observe(surface, { childList: true })
    return () => observer.disconnect()
  }, [])
  useLayoutEffect(() => {
    if (!ref.current || !steps.length) return
    return showSteps(ref.current, steps, done, play, engine)
  }, [engine, steps, done, play, drawing])
  return (
    <div ref={ref} style={{ display: 'contents' }}>
      {children}
    </div>
  )
}

/** Whether `x,y` is inside a frame, accounting for its rotation. */
function inside(el: Element, x: number, y: number): boolean {
  const angle = -el.rotation * Math.PI / 180
  const dx = x - el.x - el.width / 2
  const dy = y - el.y - el.height / 2
  const lx = dx * Math.cos(angle) - dy * Math.sin(angle)
  const ly = dx * Math.sin(angle) + dy * Math.cos(angle)
  return Math.abs(lx) <= el.width / 2 && Math.abs(ly) <= el.height / 2
}

/** Frames are hit in paint order; frames an animation hides aren't. */
function hitAt(elements: readonly Element[], x: number, y: number, hidden: ReadonlySet<string>, pick: (el: Element) => boolean): Element | undefined {
  for (const el of [...elements].reverse()) {
    if (hidden.has(el.id)) continue
    const child = el.children && hitAt(el.children, x, y, hidden, pick)
    if (child) return child
    if (pick(el) && inside(el, x, y)) return el
  }
}

/** Linked frames are hit in paint order, using their rotated bounds. */
function linkedAt(elements: readonly Element[], x: number, y: number, hidden: ReadonlySet<string>): Element | undefined {
  return hitAt(elements, x, y, hidden, (el) => !!el.link?.url)
}

/** Trigger frames are hit in paint order, using their rotated bounds. */
function triggerAt(elements: readonly Element[], x: number, y: number, hidden: ReadonlySet<string>, ids: ReadonlySet<string>): Element | undefined {
  return hitAt(elements, x, y, hidden, (el) => ids.has(el.id))
}
