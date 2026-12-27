import { AArrowDown, AArrowUp, ChevronLeft, ChevronRight, Maximize, Pause, Play, RotateCcw, X } from 'lucide-react'
import type { MouseEvent, ReactNode } from 'react'
import { memo, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { IconButton } from '../../components/ui'
import type { SlidesEngine } from '../../engine/slides/engine'
import type { AnimationStep } from './animations/steps'
import { SlideImage } from '../../engine/slides/SlideImage'
import { isMac, isTauri } from '../../lib/platform'
import { Steps } from './Steps'

interface Shown {
  id: string
  index: number
  revision: number
}

/** What presenter view shows about the slide the audience sees. */
export interface PresenterSlide {
  at: number
  count: number
  current: Shown | undefined
  next: Shown | undefined
  notes: string
  /** Clicks until the next slide's, for a slide that builds. */
  clicksLeft: number
  steps: readonly AnimationStep[]
  done: number
}

/** The timer: `since` is when it last started running, null while paused; `before` is what it had counted by then. */
export interface TimerRun {
  since: number | null
  before: number
}

const NOTES_KEY = 'writan.presenterNotesSize'
const NOTES_SIZES = [14, 16, 18, 21, 24, 28, 34, 42]

/** Buttons leave the keyboard with the slideshow, so Space still turns the slide after a click. */
const keepKeys = (e: MouseEvent) => e.preventDefault()

/** Presenter view: the slide, the next one, the speaker notes and a timer. */
export function Presenter({
  engine,
  slide,
  timer,
  onTimer,
  stage,
  onStep,
  onSlideClick,
  onToggle,
  onEnd,
}: {
  engine: SlidesEngine
  slide: PresenterSlide
  timer: TimerRun
  onTimer: (run: TimerRun) => void
  /** The slideshow itself, when there's no second screen for it. */
  stage: ReactNode | null
  onStep: (delta: number) => void
  onSlideClick: () => void
  onToggle: () => void
  onEnd: () => void
}) {
  const ref = useRef<HTMLDivElement>(null)
  // Screen readers land here, and the editor gets the keyboard back afterwards.
  useEffect(() => {
    const before = document.activeElement
    ref.current?.focus({ preventScroll: true })
    return () => {
      if (before instanceof HTMLElement && before.isConnected) before.focus({ preventScroll: true })
    }
  }, [])
  return (
    <div className={`presenter ${isTauri && isMac ? 'mac' : ''}`} role="dialog" aria-label="Presenter view" tabIndex={-1} ref={ref}>
      <header className="presenter-head" {...(isTauri && !stage ? { 'data-tauri-drag-region': '' } : {})}>
        <Timer run={timer} setRun={onTimer} />
        <Clock />
        <IconButton label="Show only the slide (S)" onMouseDown={keepKeys} onClick={onToggle}>
          <Maximize size={15} />
        </IconButton>
        <button type="button" className="btn" onMouseDown={keepKeys} onClick={onEnd}>
          <X size={14} /> End show
        </button>
      </header>
      <div className="presenter-current">
        {stage ?? (
          <div className="presenter-turn" onClick={onSlideClick}>
            <Current engine={engine} slide={slide} />
          </div>
        )}
      </div>
      <footer className="presenter-steps">
        <IconButton label="Previous" onMouseDown={keepKeys} onClick={() => onStep(-1)}>
          <ChevronLeft size={18} />
        </IconButton>
        <span className="presenter-count">{slide.count ? `${slide.at + 1} / ${slide.count}` : '0 / 0'}</span>
        <IconButton label="Next" onMouseDown={keepKeys} onClick={() => onStep(1)}>
          <ChevronRight size={18} />
        </IconButton>
      </footer>
      <Side engine={engine} slide={slide} />
    </div>
  )
}

const Current = memo(function Current({ engine, slide }: { engine: SlidesEngine; slide: PresenterSlide }) {
  const { current } = slide
  if (!current) return null
  return (
    <Fit engine={engine}>
      {(width) => (
        <Steps key={current.id} engine={engine} steps={slide.steps} done={slide.done} play={false}>
          <SlideImage engine={engine} index={current.index} revision={current.revision} width={width} lazy={false} real />
        </Steps>
      )}
    </Fit>
  )
})

const Side = memo(function Side({ engine, slide }: { engine: SlidesEngine; slide: PresenterSlide }) {
  const { next } = slide
  const [size, setSize] = useState(() => {
    const saved = Number(localStorage.getItem(NOTES_KEY))
    return NOTES_SIZES.includes(saved) ? saved : 18
  })
  const resize = (by: number) => {
    const to = NOTES_SIZES[NOTES_SIZES.indexOf(size) + by]
    if (!to) return
    setSize(to)
    localStorage.setItem(NOTES_KEY, String(to))
  }
  // Each slide's notes start at the top.
  const notes = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    if (notes.current) notes.current.scrollTop = 0
  }, [slide.current?.id])
  return (
    <aside className="presenter-side">
      <h2>{slide.clicksLeft ? `Next slide, after ${slide.clicksLeft} more ${slide.clicksLeft === 1 ? 'click' : 'clicks'}` : 'Next slide'}</h2>
      <div className="presenter-next">
        {next ? (
          <Fit engine={engine}>{(width) => <SlideImage engine={engine} index={next.index} revision={next.revision} width={width} lazy={false} real />}</Fit>
        ) : (
          <p className="presenter-end">This is the last slide</p>
        )}
      </div>
      <div className="presenter-notes-head">
        <h2>Notes</h2>
        <IconButton label="Smaller notes" size="sm" disabled={size === NOTES_SIZES[0]} onMouseDown={keepKeys} onClick={() => resize(-1)}>
          <AArrowDown size={15} />
        </IconButton>
        <IconButton label="Larger notes" size="sm" disabled={size === NOTES_SIZES.at(-1)} onMouseDown={keepKeys} onClick={() => resize(1)}>
          <AArrowUp size={15} />
        </IconButton>
      </div>
      <div className="presenter-notes" ref={notes} style={{ fontSize: size }}>
        {slide.notes.trim() ? slide.notes : <span className="faint">No notes on this slide</span>}
      </div>
    </aside>
  )
})

/** As much of the box as a slide fills, at the slide's shape. */
function Fit({ engine, children }: { engine: SlidesEngine; children: (width: number) => ReactNode }) {
  const ref = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(0)
  useLayoutEffect(() => {
    const el = ref.current!
    const measure = () => setWidth(Math.floor(Math.min(el.clientWidth, (el.clientHeight * engine.width) / engine.height)))
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(el)
    return () => observer.disconnect()
  }, [engine])
  return (
    <div className="presenter-fit" ref={ref}>
      {width > 0 && children(width)}
    </div>
  )
}

/** The time since the show started; clicking pauses it, and it can start over. */
function Timer({ run, setRun }: { run: TimerRun; setRun: (run: TimerRun) => void }) {
  const now = useNow(run.since !== null)
  const elapsed = run.before + (run.since === null ? 0 : Math.max(0, now - run.since))
  const paused = run.since === null
  return (
    <div className="presenter-timer">
      <span role="timer" aria-label="Time since the start" className={paused ? 'paused' : ''}>
        {duration(elapsed)}
      </span>
      <IconButton
        label={paused ? 'Resume the timer' : 'Pause the timer'}
        size="sm"
        onMouseDown={keepKeys}
        onClick={() => setRun(paused ? { since: Date.now(), before: run.before } : { since: null, before: run.before + Date.now() - run.since! })}
      >
        {paused ? <Play size={14} /> : <Pause size={14} />}
      </IconButton>
      <IconButton label="Start the timer over" size="sm" onMouseDown={keepKeys} onClick={() => setRun({ since: paused ? null : Date.now(), before: 0 })}>
        <RotateCcw size={14} />
      </IconButton>
    </div>
  )
}

function Clock() {
  const now = useNow(true)
  return <span className="presenter-clock">{new Date(now).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })}</span>
}

function useNow(running: boolean) {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    if (!running) return
    setNow(Date.now())
    const timer = window.setInterval(() => setNow(Date.now()), 500)
    return () => window.clearInterval(timer)
  }, [running])
  return now
}

function duration(ms: number) {
  const s = Math.floor(ms / 1000)
  const two = (n: number) => String(n).padStart(2, '0')
  const h = Math.floor(s / 3600)
  return `${h ? `${h}:` : ''}${two(Math.floor(s / 60) % 60)}:${two(s % 60)}`
}
