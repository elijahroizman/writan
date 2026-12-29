import { resolveTransitionDurationMs } from './transitions'
import { useCallback, useDeferredValue, useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import * as platform from '../../lib/platform'
import { track } from '../../state/analytics'
import { SlideImage } from '../../engine/slides/SlideImage'
import { useEngineSelector } from '../../engine/selector'
import { SlideSwap } from './SlideSwap'
import type { Element, SlideInfo, SlidesEngine } from '../../engine/slides/engine'
import { parseVideoLink } from './video'
import { VideoFrame } from './VideoFrame'
import { clipsIn, SlideClips, type ClipsPlaying } from './SlideClips'
import { Steps } from './Steps'
import type { Audience } from './audience'
import { openAudience } from './audience'
import { Presenter, type PresenterSlide, type TimerRun } from './Presenter'
import { pressedShortcut } from '../../state/shortcuts'
import { quiet } from './animations/sounds'
import { NOTHING, hiddenAfter, slideSteps, stepBack, stepDuration, type AnimationStep, type SlideSteps } from './animations/steps'

const resolveDuration = (slide: SlideInfo | undefined) => resolveTransitionDurationMs(slide?.transition)

const NO_CLIPS: { slide?: string; clips: ClipsPlaying } = { clips: {} }

/**
 * Full-screen slideshow. Arrow keys, space or a click advance; esc ends. Clicking an object
 * or words with a link opens it, and video links play right on the slide. Moving forward plays the
 * slide's animations a click at a time, clicking a trigger shape plays its own animation,
 * then the next slide's transition, and a slide set to advance after a time does so.
 *
 * In presenter view the notes, a timer and the next slide show here. The slideshow plays in
 * `audience`, a window on a second screen, or beside the notes when there's only one screen.
 */
export function PresentMode({
  engine,
  startIndex,
  presenter = false,
  audience: opened = null,
  onExit,
}: {
  engine: SlidesEngine
  startIndex: number
  /** Start in presenter view, with the second screen's window if there is one. */
  presenter?: boolean
  audience?: Audience | null
  onExit: (lastIndex: number) => void
}) {
  // Follow slide list / drawing changes while presenting (e.g. remote edits or hidden toggles).
  useEngineSelector(engine, (e) => ({ slidesVersion: e.slidesVersion, paintVersion: e.paintVersion }), null)
  const slides = engine.slides
  // Hidden slides are skipped, but we report positions in the full deck.
  const order = useMemo(() => slides.map((s, i) => ({ s, i })).filter(({ s }) => !s.hidden), [slides])
  // Track the shown slide by ID so reorders keep us on it, with a clamped fallback if it disappears.
  const [target, setTarget] = useState<{ id: string | null; fallbackPos: number }>(() => {
    // From a hidden slide, the visible one after it, or else the last one before it.
    const from = order.findIndex(({ i }) => i >= startIndex)
    const initial = Math.max(0, from < 0 ? order.length - 1 : from)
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
  // What plays of the slide's videos and sounds. Another slide's have nothing to do with it, even with the same ids.
  const [started, setStarted] = useState<{ slide?: string; clips: ClipsPlaying }>(NO_CLIPS)
  const [box, setBox] = useState({ width: window.innerWidth, height: window.innerHeight })
  // How many of the slide's animation steps have played, and whether the last one plays now.
  const [build, setBuild] = useState({ done: 0, play: false })
  // The interactive sequences already played on this slide, with the main-build position their click happened at.
  const [playedTriggers, setPlayedTriggers] = useState<{ at: number; afterDone: number }[]>([])
  const stageRef = useRef<HTMLDivElement>(null)
  const [presenterView, setPresenterView] = useState(presenter)
  const [audience, setAudience] = useState<Audience | null>(opened)
  const [reloads, setReloads] = useState(0)
  // Here, not in presenter view, so it keeps counting while only the slide shows.
  const [timer, setTimer] = useState<TimerRun>(() => ({ since: Date.now(), before: 0 }))
  const exitRef = useRef(onExit)
  exitRef.current = onExit
  const elementsCacheRef = useRef(new Map<string, Element[]>())
  const triggerCacheRef = useRef(new Map<string, { at: number; afterDone: number }[]>())

  useEffect(() => track('feature_used', { feature: 'present_slides', kind: 'pptx' }), [])
  useEffect(() => quiet, [])

  // The show's photos are another size than the editor's.
  useEffect(() => () => engine.photos.trim(0), [engine])

  const scaleRef = useRef(1)
  // Pre-warm the next slide in idle time so advancing is instant.
  useEffect(() => {
    const next = pos >= 0 ? order[pos + 1] : undefined
    if (!next) return
    const warm = () => {
      engine.html(next.i)
      // The slides can be on a screen of another density.
      engine.preparePhotos(next.i, scaleRef.current * (stageRef.current?.ownerDocument.defaultView ?? window).devicePixelRatio)
    }
    if (typeof requestIdleCallback === 'function') {
      const id = requestIdleCallback(warm, { timeout: 200 })
      return () => cancelIdleCallback(id)
    }
    const id = window.setTimeout(warm, 50)
    return () => window.clearTimeout(id)
  }, [engine, order, pos])

  const current = pos >= 0 ? order[pos] : undefined
  const elements = useMemo(() => {
    if (!current) return []
    const key = `${current.s.id}:${current.s.revision}`
    let found = elementsCacheRef.current.get(key)
    if (!found) {
      found = JSON.parse(engine.doc.elements(current.i)) as Element[]
      if (elementsCacheRef.current.size > 32) elementsCacheRef.current.clear()
      elementsCacheRef.current.set(key, found)
    }
    return found
  }, [engine, current?.s.id, current?.s.revision, current?.i])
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
  const shownId = current?.s.id
  const clips = started.slide === shownId ? started.clips : NO_CLIPS.clips
  const setClips = useCallback((change: (now: ClipsPlaying) => ClipsPlaying) => setStarted((was) => ({ slide: shownId, clips: change(was.slide === shownId ? was.clips : {}) })), [shownId])
  // The engine keeps a slide's animations the same objects while they are, so Steps doesn't replay.
  const { main: steps, triggered: triggerSteps } = useSteps(engine, current?.i)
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
        setStarted(NO_CLIPS)
        setPlayedTriggers(playedTriggers.filter(({ afterDone }) => afterDone <= back))
        return setBuild({ done: back, play: false })
      }
      const next = Math.min(order.length - 1, Math.max(0, pos + delta))
      if (next === pos) return
      setStarted(NO_CLIPS)
      rememberTriggers(current?.s, playedTriggers)
      setPlayedTriggers(triggerCacheRef.current.get(order[next].s.id) ?? [])
      setSwap((s) => ({ fromId: delta > 0 ? (current?.s.id ?? null) : null, run: s.run + 1 }))
      setTarget({ id: order[next].s.id, fallbackPos: next })
      // Going back shows the slide before as it was left.
      setBuild({ done: delta > 0 ? 0 : slideSteps(engine.animations(order[next].i)).main.length, play: false })
    },
    [engine, order, pos, build.done, steps, current?.s, playedTriggers],
  )
  const jump = useCallback(
    (next: number) => {
      if (!order.length) return
      const clamped = Math.min(order.length - 1, Math.max(0, next))
      setStarted(NO_CLIPS)
      rememberTriggers(current?.s, playedTriggers)
      setPlayedTriggers((triggerCacheRef.current.get(order[clamped].s.id) ?? []).filter(({ afterDone }) => afterDone <= 0))
      setSwap((s) => ({ fromId: null, run: s.run + 1 }))
      setTarget({ id: order[clamped].s.id, fallbackPos: clamped })
      setBuild({ done: 0, play: false })
    },
    [order, current?.s, playedTriggers],
  )

  // S switches presenter view on and off. The slide moves to another place, so nothing on it replays.
  const togglePresenter = useCallback(() => {
    setVideo(null)
    setStarted(NO_CLIPS)
    setSwap((s) => ({ fromId: null, run: s.run }))
    setBuild((b) => ({ ...b, play: false }))
    audience?.close()
    setAudience(presenterView ? null : openAudience(engine))
    setPresenterView(!presenterView)
  }, [audience, presenterView, engine])

  // The second screen's window went away (closed, or its screen unplugged): the show goes on here.
  useEffect(() => {
    if (!audience) return
    audience.onReload = () => setReloads((n) => n + 1)
    const timer = window.setInterval(() => {
      if (!audience.window.closed) return
      audience.close()
      setVideo(null)
      setStarted(NO_CLIPS)
      setSwap((s) => ({ fromId: null, run: s.run }))
      setBuild((b) => ({ ...b, play: false }))
      setAudience(null)
    }, 500)
    return () => window.clearInterval(timer)
  }, [audience])
  const audienceRef = useRef(audience)
  audienceRef.current = audience
  // The show can go without ending, such as when its tab closes. Checked a moment later, as React's
  // development mode takes effects down and puts them back.
  const alive = useRef(false)
  useEffect(() => {
    alive.current = true
    return () => {
      alive.current = false
      window.setTimeout(() => alive.current || audienceRef.current?.close())
    }
  }, [])

  const outgoing = swap.fromId && swap.fromId !== current?.s.id ? order.find(({ s }) => s.id === swap.fromId) : undefined
  const outgoingSteps = useSteps(engine, outgoing?.i).main
  // The time until what's playing has finished: the step that just played, or the transition.
  const settling = build.play ? stepDuration(playbackSteps[playbackDone - 1]) : build.done === 0 && outgoing ? resolveDuration(current?.s) : 0

  // Steps set to start with or after the previous one play by themselves.
  useEffect(() => {
    if (!steps[build.done]?.auto) return
    const timer = window.setTimeout(() => setBuild({ done: build.done + 1, play: true }), settling)
    return () => window.clearTimeout(timer)
  }, [steps, build.done, settling])

  // The videos and sounds the step that just played starts, pauses or stops.
  const commands = build.play ? playbackSteps[playbackDone - 1]?.clips : undefined
  useEffect(() => {
    const timers = (commands ?? []).map(({ frame, does, at }) => window.setTimeout(() => setClips((now) => ({ ...now, [frame]: does === 'play' || (does === 'toggle' && !now[frame]) })), at))
    return () => timers.forEach((t) => window.clearTimeout(t))
  }, [commands, setClips])

    // Advance on its own after the slide's timing, as PowerPoint does.
  const advanceAfter = current?.s.transition?.afterMs
  // Not before what plays has ended, unless it never does.
  const due = (id: string) => !(id in clips) && !!commands?.some((c) => c.frame === id && c.does !== 'stop')
  const waiting = advanceAfter != null && clipsIn(elements).some((el) => (clips[el.id] || due(el.id)) && !el.clip!.loops)
  useEffect(() => {
    if (advanceAfter == null || video || waiting || pos < 0 || pos >= order.length - 1 || build.done < steps.length) return
    const timer = window.setTimeout(() => go(1), advanceAfter + settling)
    return () => window.clearTimeout(timer)
  }, [advanceAfter, video, waiting, pos, order.length, go, build.done, steps.length, settling])

  const escape = () => (video ? setVideo(null) : finish())
  const escapeRef = useRef(escape)
  escapeRef.current = escape

  // With the slides on another screen, Writan's window stays the size it is.
  const fills = !audience
  useEffect(() => {
    if (!fills) return
    // A browser keeps the Escape that leaves its full screen to itself, so leaving counts as that key.
    // A link opened in another tab leaves it too, but then the show stays.
    const isFull = () => document.fullscreenElement === document.documentElement
    let full = false
    const onChange = () => {
      const left = full && !document.fullscreenElement
      full = isFull()
      if (left && document.hasFocus()) escapeRef.current()
    }
    document.addEventListener('fullscreenchange', onChange)
    void platform.setFullscreen(true).then(() => (full = isFull()))
    return () => {
      document.removeEventListener('fullscreenchange', onChange)
      void platform.setFullscreen(false)
    }
  }, [fills])

  // The show has the keyboard, not a field that was being typed in.
  useEffect(() => {
    if (typingIn(document.activeElement)) (document.activeElement as HTMLElement).blur()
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
    const observer = new (el.ownerDocument.defaultView ?? window).ResizeObserver(measure)
    observer.observe(el)
    return () => observer.disconnect()
  }, [presenterView, audience, reloads])

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // Typing in a field over the show, such as the command palette's.
      if (typingIn(e.target)) return
      // A key with ⌘, Ctrl or Alt is a command, never a letter of the slideshow's. Caps Lock makes letters capitals.
      const letter = e.metaKey || e.ctrlKey || e.altKey ? '' : e.key.toLowerCase()
      if (letter === 's' || pressedShortcut(e, 'pptx.presenter')) {
        if (!e.repeat) togglePresenter()
      }
      // A presenter's button reached with Tab answers its own keys.
      else if ((e.key === 'Enter' || e.key === ' ') && (e.target as Partial<HTMLElement> | null)?.closest?.('.presenter button')) return
      else if (['ArrowRight', 'ArrowDown', ' ', 'PageDown', 'Enter'].includes(e.key) || letter === 'n') go(1)
      else if (['ArrowLeft', 'ArrowUp', 'PageUp', 'Backspace'].includes(e.key) || letter === 'p') go(-1)
      else if (e.key === 'Home') jump(0)
      else if (e.key === 'End') jump(order.length - 1)
      else if (e.key === 'Escape') escapeRef.current()
      else return
      e.preventDefault()
      e.stopImmediatePropagation()
    }
    // Capture phase so the editor underneath never sees these keys. Both windows answer them.
    const windows = audience ? [window, audience.window] : [window]
    for (const w of windows) w.addEventListener('keydown', onKey, true)
    return () => {
      for (const w of windows) w.removeEventListener('keydown', onKey, true)
    }
  }, [go, jump, order.length, togglePresenter, audience, reloads])

  const scale = Math.min(box.width / engine.width, box.height / engine.height)
  scaleRef.current = scale
  const width = engine.width * scale
  const height = engine.height * scale
  const left = (box.width - width) / 2
  const top = (box.height - height) / 2

  /** A click on nothing in particular, on the audience's slide or the presenter's. */
  const clickOn = () => {
    if (!current) return
    if (video) setVideo(null)
    else if (build.done < steps.length) go(1)
    else if (current.s.transition?.onClick === false) return
    else if (pos >= order.length - 1) finish()
    else go(1)
  }

  // The slide shown before this one, for a button that goes back to it.
  const visited = useRef<{ now?: string; before?: string }>({})
  if (current && visited.current.now !== current.s.id) visited.current = { now: current.s.id, before: visited.current.now }

  /** Goes where an action button does. */
  const follow = (to: string) => {
    if (to === 'endshow') return finish()
    const before = order.findIndex(({ s }) => s.id === visited.current.before)
    const next = { nextslide: pos + 1, previousslide: pos - 1, firstslide: 0, lastslide: order.length - 1, lastslideviewed: before < 0 ? pos : before }[to] ?? order.findIndex(({ s }) => to === `slide:${s.id}`)
    if (next === undefined || next < 0 || next === pos) return
    setVideo(null)
    if (next >= order.length) finish()
    else jump(next)
  }

  const onClick = (e: React.MouseEvent) => {
    if (!current) return
    // Linked words are the only thing drawn on a slide that a pointer finds (pptx.css).
    const words = (e.target as HTMLElement).closest<HTMLElement>('[data-link]')?.dataset.link
    if (words) return words.startsWith('jump:') ? follow(words.slice(5)) : void platform.openExternal(words)
    // Hit-test linked objects, topmost first.
    const stage = stageRef.current!.getBoundingClientRect()
    const x = (e.clientX - stage.left - left) / scale
    const y = (e.clientY - stage.top - top) / scale
    const hidden = hiddenAfter(playbackSteps, playbackDone)
    const hit = linkedAt(elements, x, y, hidden)
    if (hit?.jump) return follow(hit.jump)
    const url = hit?.link?.url
    if (hit && url) {
      const videoLink = parseVideoLink(url)
      if (videoLink) {
        setVideo({ embed: videoLink.embedUrl, rect: { left: left + hit.x * scale, top: top + hit.y * scale, width: hit.width * scale, height: hit.height * scale } })
      } else {
        void platform.openExternal(url)
      }
      return
    }
    const clip = hitAt(elements, x, y, hidden, (el) => !!el.clip?.media)
    if (clip) return setClips((now) => ({ ...now, [clip.id]: !now[clip.id] }))
    // Each click on a shape plays the next thing it starts.
    const triggers = new Map<string, number>()
    triggerSteps.forEach((step, at) => {
      if (step.trigger != null && !triggers.has(step.trigger) && !playedTriggers.some((played) => played.at === at)) triggers.set(step.trigger, at)
    })
    const triggerHit = triggerAt(elements, x, y, hidden, new Set(triggers.keys()))
    if (triggerHit) {
      const at = triggers.get(triggerHit.id)
      if (at == null) return
      setPlayedTriggers([...playedTriggers, { at, afterDone: build.done }])
      setBuild({ done: build.done, play: true })
      return
    }
    clickOn()
  }

  // The presenter's own panes wait until the slide the audience sees is on its way.
  const upcoming = pos >= 0 ? order[pos + 1] : undefined
  const shown = useDeferredValue(
    useMemo<PresenterSlide>(
      () => ({
        at: pos,
        count: order.length,
        current: current && { id: current.s.id, index: current.i, revision: current.s.revision },
        next: upcoming && { id: upcoming.s.id, index: upcoming.i, revision: upcoming.s.revision },
        notes: current?.s.notes ?? '',
        clicksLeft: steps.slice(build.done).filter((s) => !s.auto).length,
        steps: playbackSteps,
        done: playbackDone,
      }),
      [pos, order.length, current, upcoming, steps, build.done, playbackSteps, playbackDone],
    ),
  )

  const stage = (
    <div className="present" onClick={onClick} ref={stageRef}>
      {current && (
        <div style={{ position: 'absolute', left, top, width, height }}>
          <SlideSwap
            run={swap.run}
            transition={current.s.transition}
            outgoing={
              outgoing && (
                <Steps engine={engine} steps={outgoingSteps} done={outgoingSteps.length} play={false}>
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
          <SlideClips key={current.s.id} engine={engine} elements={elements} playing={clips} scale={scale} onPlaying={(id, now) => setClips((all) => (all[id] === now ? all : { ...all, [id]: now }))} />
        </div>
      )}
      {video && <VideoFrame embed={video.embed} style={video.rect} onClose={() => setVideo(null)} />}
      {!presenterView && (
        <div className="present-hud">
          {order.length ? `${pos + 1} / ${order.length}` : '0 / 0'} · S for presenter view · Esc to exit
        </div>
      )}
    </div>
  )
  if (!presenterView) return stage
  return (
    <>
      <Presenter
        engine={engine}
        slide={shown}
        timer={timer}
        onTimer={setTimer}
        stage={audience ? null : stage}
        onStep={go}
        onSlideClick={clickOn}
        onToggle={togglePresenter}
        onEnd={finish}
      />
      {audience && createPortal(stage, audience.root)}
    </>
  )
}

/** A slide's steps, the same ones while its animations are. */
function useSteps(engine: SlidesEngine, index: number | undefined): SlideSteps {
  const animations = index === undefined ? null : engine.animations(index)
  return useMemo(() => (animations ? slideSteps(animations) : NOTHING), [animations])
}

/** Whether a key press goes to a text field. The editor's own hidden input isn't one. */
function typingIn(target: EventTarget | null): boolean {
  const el = target as Partial<HTMLElement> | null
  return !!el?.closest?.('input, textarea, select, [contenteditable=""], [contenteditable="true"]') && !el.closest('[data-engine-input]')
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
  return hitAt(elements, x, y, hidden, (el) => !!el.link?.url || !!el.jump)
}

/** Trigger frames are hit in paint order, using their rotated bounds. */
function triggerAt(elements: readonly Element[], x: number, y: number, hidden: ReadonlySet<string>, ids: ReadonlySet<string>): Element | undefined {
  return hitAt(elements, x, y, hidden, (el) => ids.has(el.id))
}
